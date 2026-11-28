//! Respuestas mDNS por unicast.
//!
//! Muchos routers (o puntos de acceso) no reenvían el tráfico multicast desde
//! la red cableada hacia el Wi-Fi. En ese caso el teléfono pregunta
//! «¿quién ofrece _FC9F5ED42C8A._tcp?», la PC (por cable) contesta por
//! multicast… y la respuesta nunca llega al teléfono, así que la PC no aparece
//! en Quick Share.
//!
//! Este módulo escucha esas preguntas y, además de la respuesta multicast que
//! da `mdns-sd`, manda la misma información **directo a la IP del que
//! pregunta**. RFC 6762 §6.7 permite responder por unicast al puerto de origen,
//! y Android lo acepta.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;

use crate::endpoint::SERVICE_TYPE;

const MDNS_ADDR: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const MDNS_PORT: u16 = 5353;
/// Etiqueta del tipo de servicio tal como aparece en el paquete DNS.
const SERVICE_LABEL: &[u8] = b"\x0d_FC9F5ED42C8A";

/// Lo que anunciamos; `None` cuando no estamos visibles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Advert {
    pub instance: String,
    /// Nombre de host sin `.local.` (el mismo que usa el anuncio multicast).
    pub host: String,
    pub port: u16,
    /// Valor del TXT `n` (endpoint info en base64).
    pub txt_n: String,
}

pub type SharedAdvert = Arc<Mutex<Option<Advert>>>;

#[derive(Clone, Copy)]
struct LocalNet {
    ip: Ipv4Addr,
    mask: Ipv4Addr,
}

impl LocalNet {
    fn contains(&self, other: Ipv4Addr) -> bool {
        let m = u32::from(self.mask);
        u32::from(self.ip) & m == u32::from(other) & m
    }
}

fn local_networks() -> Vec<LocalNet> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !crate::mdns::is_virtual(&i.name) && !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => Some(LocalNet {
                ip: v4.ip,
                mask: v4.netmask,
            }),
            _ => None,
        })
        .collect()
}

fn bind_socket(nets: &[LocalNet]) -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.set_reuse_port(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, MDNS_PORT)).into())?;
    for net in nets {
        if let Err(e) = socket.join_multicast_v4(&MDNS_ADDR, &net.ip) {
            tracing::debug!(ip = %net.ip, "no se pudo unir al grupo mDNS: {e}");
        }
    }
    UdpSocket::from_std(socket.into())
}

/// Arranca la tarea que contesta por unicast. Corre hasta que se aborte.
pub fn spawn(advert: SharedAdvert) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut nets = local_networks();
        let socket = match bind_socket(&nets) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("respondedor mDNS unicast deshabilitado: {e}");
                return;
            }
        };
        let mut last_reply: HashMap<SocketAddr, Instant> = HashMap::new();
        let mut nets_refreshed = Instant::now();
        let mut buf = vec![0u8; 9000];
        loop {
            let Ok((n, from)) = socket.recv_from(&mut buf).await else {
                continue;
            };
            let SocketAddr::V4(from_v4) = from else { continue };
            if !is_query_for_us(&buf[..n]) {
                continue;
            }
            // Las IPs pueden cambiar (DHCP, cambio de red): refrescar de vez en cuando.
            if nets_refreshed.elapsed() > Duration::from_secs(30) {
                nets = local_networks();
                nets_refreshed = Instant::now();
            }
            if nets.iter().any(|n| n.ip == *from_v4.ip()) {
                continue; // somos nosotros mismos
            }
            let Some(local) = nets.iter().find(|n| n.contains(*from_v4.ip())) else {
                continue;
            };
            let Some(ad) = advert.lock().unwrap().clone() else {
                continue;
            };
            // No más de una respuesta por segundo al mismo origen.
            let now = Instant::now();
            if last_reply
                .get(&from)
                .is_some_and(|t| now.duration_since(*t) < Duration::from_secs(1))
            {
                continue;
            }
            last_reply.insert(from, now);
            last_reply.retain(|_, t| now.duration_since(*t) < Duration::from_secs(60));

            let packet = build_response(&ad, local.ip);
            match socket.send_to(&packet, from).await {
                Ok(_) => tracing::debug!(%from, "respuesta mDNS unicast enviada"),
                Err(e) => tracing::debug!(%from, "no se pudo responder por unicast: {e}"),
            }
        }
    })
}

/// ¿Es una pregunta (no respuesta) que menciona nuestro tipo de servicio?
fn is_query_for_us(pkt: &[u8]) -> bool {
    pkt.len() > 12
        && pkt[2] & 0x80 == 0
        && u16::from_be_bytes([pkt[4], pkt[5]]) > 0
        && pkt
            .windows(SERVICE_LABEL.len())
            .any(|w| w.eq_ignore_ascii_case(SERVICE_LABEL))
}

fn push_name(out: &mut Vec<u8>, name: &str) {
    for label in name.trim_end_matches('.').split('.') {
        let bytes = label.as_bytes();
        out.push(bytes.len().min(63) as u8);
        out.extend_from_slice(&bytes[..bytes.len().min(63)]);
    }
    out.push(0);
}

fn push_record(out: &mut Vec<u8>, name: &str, rtype: u16, cache_flush: bool, ttl: u32, rdata: &[u8]) {
    push_name(out, name);
    out.extend_from_slice(&rtype.to_be_bytes());
    let class: u16 = if cache_flush { 0x8001 } else { 0x0001 };
    out.extend_from_slice(&class.to_be_bytes());
    out.extend_from_slice(&ttl.to_be_bytes());
    out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
    out.extend_from_slice(rdata);
}

/// Respuesta completa: PTR + SRV + TXT + A, para que el teléfono no tenga que
/// hacer más preguntas (que también podrían perderse).
pub fn build_response(ad: &Advert, ip: Ipv4Addr) -> Vec<u8> {
    let service = SERVICE_TYPE.trim_end_matches('.');
    let full = format!("{}.{}", ad.instance, service);
    let host = format!("{}.local", ad.host);

    let mut out = Vec::with_capacity(256);
    // ID 0, QR=1 AA=1, 0 preguntas, 4 respuestas.
    out.extend_from_slice(&[0, 0, 0x84, 0x00, 0, 0, 0, 4, 0, 0, 0, 0]);

    let mut ptr = Vec::new();
    push_name(&mut ptr, &full);
    push_record(&mut out, service, 12, false, 4500, &ptr);

    let mut srv = Vec::new();
    srv.extend_from_slice(&[0, 0, 0, 0]); // prioridad, peso
    srv.extend_from_slice(&ad.port.to_be_bytes());
    push_name(&mut srv, &host);
    push_record(&mut out, &full, 33, true, 120, &srv);

    let entry = format!("n={}", ad.txt_n);
    let mut txt = vec![entry.len().min(255) as u8];
    txt.extend_from_slice(&entry.as_bytes()[..entry.len().min(255)]);
    push_record(&mut out, &full, 16, true, 4500, &txt);

    push_record(&mut out, &host, 1, true, 120, &ip.octets());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advert() -> Advert {
        Advert {
            instance: "IzNEVnP8n14AAA".into(),
            host: "Epic-Desktop".into(),
            port: 9310,
            txt_n: "BgjM4cK".into(),
        }
    }

    #[test]
    fn detects_android_query() {
        // Pregunta real capturada del teléfono (PTR _FC9F5ED42C8A._tcp.local).
        let mut q = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        push_name(&mut q, "_FC9F5ED42C8A._tcp.local");
        q.extend_from_slice(&[0, 12, 0, 1]);
        assert!(is_query_for_us(&q));

        let resp = build_response(&advert(), Ipv4Addr::new(192, 168, 1, 23));
        assert!(!is_query_for_us(&resp), "una respuesta no es pregunta");
    }

    #[test]
    fn response_has_all_records() {
        let pkt = build_response(&advert(), Ipv4Addr::new(192, 168, 1, 23));
        assert_eq!(&pkt[6..8], &[0, 4]);
        let contains = |needle: &[u8]| pkt.windows(needle.len()).any(|w| w == needle);
        assert!(contains(b"\x0eIzNEVnP8n14AAA"));
        assert!(contains(b"\x0cEpic-Desktop\x05local\x00"));
        assert!(contains(&9310u16.to_be_bytes()));
        assert!(contains(b"n=BgjM4cK"));
        assert!(contains(&[0, 4, 192, 168, 1, 23]));
    }

    #[test]
    fn subnet_match() {
        let net = LocalNet {
            ip: Ipv4Addr::new(192, 168, 1, 23),
            mask: Ipv4Addr::new(255, 255, 255, 0),
        };
        assert!(net.contains(Ipv4Addr::new(192, 168, 1, 46)));
        assert!(!net.contains(Ipv4Addr::new(172, 17, 0, 1)));
    }
}

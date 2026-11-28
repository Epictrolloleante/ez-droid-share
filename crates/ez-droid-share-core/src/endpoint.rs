//! Identidad de un dispositivo en Quick Share: endpoint ID, nombre de
//! instancia mDNS y el bloque "endpoint info" (tipo de equipo + nombre).

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::distributions::Alphanumeric;
use rand::{Rng, RngCore};

/// Tipo de servicio mDNS. `FC9F5ED42C8A` son los primeros 6 bytes de
/// SHA256("NearbySharing").
pub const SERVICE_TYPE: &str = "_FC9F5ED42C8A._tcp.local.";

/// Service ID de Nearby Sharing (3 primeros bytes de SHA256("NearbySharing")).
const SERVICE_ID: [u8; 3] = [0xFC, 0x9F, 0x5E];
/// Byte "PCP" con el que empieza el nombre de instancia.
const PCP: u8 = 0x23;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceType {
    Unknown = 0,
    Phone = 1,
    Tablet = 2,
    Laptop = 3,
    Car = 4,
    Foldable = 5,
    Xr = 6,
}

impl DeviceType {
    pub fn from_bits(v: u8) -> Self {
        match v & 0b111 {
            1 => Self::Phone,
            2 => Self::Tablet,
            3 => Self::Laptop,
            4 => Self::Car,
            5 => Self::Foldable,
            6 => Self::Xr,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Dispositivo",
            Self::Phone => "Teléfono",
            Self::Tablet => "Tablet",
            Self::Laptop => "Computadora",
            Self::Car => "Auto",
            Self::Foldable => "Teléfono plegable",
            Self::Xr => "Visor XR",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Phone | Self::Foldable => "📱",
            Self::Tablet => "📲",
            Self::Laptop => "💻",
            Self::Car => "🚗",
            Self::Xr => "🥽",
            Self::Unknown => "❔",
        }
    }
}

/// Genera un endpoint ID: 4 caracteres alfanuméricos aleatorios.
pub fn random_endpoint_id() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(4)
        .map(char::from)
        .collect()
}

/// Nombre de la instancia mDNS: base64url de
/// `0x23 | endpoint_id(4) | FC 9F 5E | 00 00`.
pub fn mdns_instance_name(endpoint_id: &str) -> String {
    let mut b = Vec::with_capacity(10);
    b.push(PCP);
    b.extend_from_slice(&endpoint_id.as_bytes()[..4]);
    b.extend_from_slice(&SERVICE_ID);
    b.extend_from_slice(&[0, 0]);
    URL_SAFE_NO_PAD.encode(b)
}

/// Extrae el endpoint ID de un nombre de instancia mDNS, si es de Quick Share.
pub fn endpoint_id_from_instance(instance: &str) -> Option<String> {
    let b = b64_decode(instance)?;
    if b.len() < 10 || b[0] != PCP || b[5..8] != SERVICE_ID {
        return None;
    }
    String::from_utf8(b[1..5].to_vec()).ok()
}

/// Decodifica base64 URL-safe aceptando con o sin relleno `=`.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).ok()
}

pub fn b64_encode(b: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(b)
}

/// Bloque "endpoint info": va en el TXT `n` del anuncio mDNS y en el
/// `ConnectionRequest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointInfo {
    pub device_type: DeviceType,
    /// `None` cuando el dispositivo está en modo oculto.
    pub name: Option<String>,
}

impl EndpointInfo {
    pub fn new(device_type: DeviceType, name: impl Into<String>) -> Self {
        Self {
            device_type,
            name: Some(name.into()),
        }
    }

    /// Formato: 1 byte de bits (versión 3b | oculto 1b | tipo 3b | reservado 1b),
    /// 16 bytes aleatorios (sal + llave de metadatos cifrados, sin uso fuera
    /// de los servidores de Google), y el nombre con prefijo de longitud.
    pub fn encode(&self) -> Vec<u8> {
        let hidden = self.name.is_none();
        let mut out = Vec::with_capacity(18 + 64);
        out.push(((hidden as u8) << 4) | ((self.device_type as u8 & 0b111) << 1));
        let mut rnd = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut rnd);
        out.extend_from_slice(&rnd);
        if let Some(name) = &self.name {
            let name = truncate_utf8(name, 255);
            out.push(name.len() as u8);
            out.extend_from_slice(name.as_bytes());
        }
        out
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() < 17 {
            return None;
        }
        let device_type = DeviceType::from_bits(b[0] >> 1);
        let hidden = (b[0] >> 4) & 1 == 1;
        let name = if !hidden && b.len() >= 18 {
            let len = b[17] as usize;
            b.get(18..18 + len).map(|n| String::from_utf8_lossy(n).into_owned())
        } else {
            None
        };
        Some(Self { device_type, name })
    }
}

fn truncate_utf8(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_name_roundtrip() {
        let name = mdns_instance_name("AbC1");
        assert_eq!(name.len(), 14);
        assert_eq!(endpoint_id_from_instance(&name).as_deref(), Some("AbC1"));
    }

    #[test]
    fn decodes_packet_advertisement() {
        // TXT `n` real capturado de Packet en la red ("Epic-Desktop", laptop).
        let raw = b64_decode("BvUDFo6_RQ5YWNbdMY45N6cMRXBpYy1EZXNrdG9w").unwrap();
        let info = EndpointInfo::decode(&raw).unwrap();
        assert_eq!(info.device_type, DeviceType::Laptop);
        assert_eq!(info.name.as_deref(), Some("Epic-Desktop"));
        // Nombre de instancia real de ese mismo anuncio.
        assert!(endpoint_id_from_instance("I1hubUj8n14AAA").is_some());
    }

    #[test]
    fn endpoint_info_roundtrip() {
        let info = EndpointInfo::new(DeviceType::Laptop, "Mi PC ñ");
        assert_eq!(EndpointInfo::decode(&info.encode()).unwrap(), info);
        let hidden = EndpointInfo {
            device_type: DeviceType::Phone,
            name: None,
        };
        assert_eq!(EndpointInfo::decode(&hidden.encode()).unwrap(), hidden);
    }
}

//! Advertising and discovery of Quick Share devices via mDNS.

use std::net::{IpAddr, SocketAddr};

use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::endpoint::{self, EndpointInfo, SERVICE_TYPE};
use crate::error::{Error, Result};
use crate::service::RemoteDevice;

pub struct Mdns {
    daemon: ServiceDaemon,
    registered: Option<String>,
}

/// Virtual interfaces where advertising makes no sense (Docker, VPNs, VMs).
/// Advertising there only adds IPs the phone can't reach.
pub(crate) fn is_virtual(name: &str) -> bool {
    const PREFIXES: [&str; 11] = [
        "docker",
        "veth",
        "br-",
        "virbr",
        "vmnet",
        "vboxnet",
        "tun",
        "tap",
        "wg",
        "zt",
        "tailscale",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

fn mdns_err(e: mdns_sd::Error) -> Error {
    Error::Mdns(e.to_string())
}

impl Mdns {
    pub fn new() -> Result<Self> {
        let daemon = ServiceDaemon::new().map_err(mdns_err)?;
        for iface in if_addrs::get_if_addrs().unwrap_or_default() {
            if is_virtual(&iface.name) {
                let _ = daemon.disable_interface(IfKind::Name(iface.name.clone()));
            }
        }
        Ok(Self {
            daemon,
            registered: None,
        })
    }

    /// Advertises the service and returns what was advertised (used by the unicast responder).
    pub fn advertise(&mut self, endpoint_id: &str, info: &EndpointInfo, port: u16) -> Result<crate::unicast::Advert> {
        self.unadvertise();
        let instance = endpoint::mdns_instance_name(endpoint_id);
        let host = hostname::get()
            .ok()
            .and_then(|h| h.into_string().ok())
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| "ez-droid-share".into());
        let txt = endpoint::b64_encode(&info.encode());
        let props = [("n", txt.as_str())];
        let service = ServiceInfo::new(SERVICE_TYPE, &instance, &format!("{host}.local."), "", port, &props[..])
            .map_err(mdns_err)?
            .enable_addr_auto();
        let fullname = service.get_fullname().to_string();
        self.daemon.register(service).map_err(mdns_err)?;
        tracing::info!(%fullname, port, "advertising via mDNS");
        self.registered = Some(fullname);
        Ok(crate::unicast::Advert {
            instance,
            host,
            port,
            txt_n: txt,
        })
    }

    pub fn unadvertise(&mut self) {
        if let Some(fullname) = self.registered.take() {
            let _ = self.daemon.unregister(&fullname);
        }
    }

    pub fn browse(&self) -> Result<mdns_sd::Receiver<ServiceEvent>> {
        self.daemon.browse(SERVICE_TYPE).map_err(mdns_err)
    }

    pub fn stop_browse(&self) {
        let _ = self.daemon.stop_browse(SERVICE_TYPE);
    }
}

impl Drop for Mdns {
    fn drop(&mut self) {
        self.unadvertise();
        let _ = self.daemon.shutdown();
    }
}

/// Converts a resolved service into a device, ignoring our own and those in
/// hidden mode (they carry no name).
pub fn to_remote_device(svc: &mdns_sd::ResolvedService, own_endpoint_id: &str) -> Option<RemoteDevice> {
    let instance = svc.fullname.split('.').next()?;
    let endpoint_id = endpoint::endpoint_id_from_instance(instance)?;
    if endpoint_id == own_endpoint_id {
        return None;
    }
    let raw = endpoint::b64_decode(svc.txt_properties.get_property_val_str("n")?)?;
    let info = EndpointInfo::decode(&raw)?;
    let name = info.name?;

    let ips: Vec<IpAddr> = svc.addresses.iter().map(|a| a.to_ip_addr()).collect();
    let ip = ips.iter().find(|ip| ip.is_ipv4() && !ip.is_loopback()).or_else(|| {
        ips.iter()
            .find(|ip| matches!(ip, IpAddr::V6(v6) if !v6.is_loopback() && (v6.segments()[0] & 0xffc0) != 0xfe80))
    })?;

    Some(RemoteDevice {
        id: svc.fullname.clone(),
        name,
        device_type: info.device_type,
        addr: SocketAddr::new(*ip, svc.port),
    })
}

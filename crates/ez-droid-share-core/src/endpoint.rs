//! Device identity in Quick Share: endpoint ID, mDNS instance name and the
//! "endpoint info" block (device type + name).

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::distributions::Alphanumeric;
use rand::{Rng, RngCore};

/// mDNS service type. `FC9F5ED42C8A` is the first 6 bytes of
/// SHA256("NearbySharing").
pub const SERVICE_TYPE: &str = "_FC9F5ED42C8A._tcp.local.";

/// Nearby Sharing service ID (first 3 bytes of SHA256("NearbySharing")).
const SERVICE_ID: [u8; 3] = [0xFC, 0x9F, 0x5E];
/// "PCP" byte the instance name starts with.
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
            Self::Unknown => "Device",
            Self::Phone => "Phone",
            Self::Tablet => "Tablet",
            Self::Laptop => "Computer",
            Self::Car => "Car",
            Self::Foldable => "Foldable phone",
            Self::Xr => "XR headset",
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

/// Generates an endpoint ID: 4 random alphanumeric characters.
pub fn random_endpoint_id() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(4)
        .map(char::from)
        .collect()
}

/// mDNS instance name: base64url of
/// `0x23 | endpoint_id(4) | FC 9F 5E | 00 00`.
pub fn mdns_instance_name(endpoint_id: &str) -> String {
    let mut b = Vec::with_capacity(10);
    b.push(PCP);
    b.extend_from_slice(&endpoint_id.as_bytes()[..4]);
    b.extend_from_slice(&SERVICE_ID);
    b.extend_from_slice(&[0, 0]);
    URL_SAFE_NO_PAD.encode(b)
}

/// Extracts the endpoint ID from an mDNS instance name, if it's a Quick Share one.
pub fn endpoint_id_from_instance(instance: &str) -> Option<String> {
    let b = b64_decode(instance)?;
    if b.len() < 10 || b[0] != PCP || b[5..8] != SERVICE_ID {
        return None;
    }
    String::from_utf8(b[1..5].to_vec()).ok()
}

/// Decodes URL-safe base64, with or without `=` padding.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).ok()
}

pub fn b64_encode(b: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(b)
}

/// "Endpoint info" block: sent in the `n` TXT record of the mDNS advertisement
/// and in the `ConnectionRequest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointInfo {
    pub device_type: DeviceType,
    /// `None` when the device is in hidden mode.
    pub name: Option<String>,
}

impl EndpointInfo {
    pub fn new(device_type: DeviceType, name: impl Into<String>) -> Self {
        Self {
            device_type,
            name: Some(name.into()),
        }
    }

    /// Format: 1 bit-field byte (version 3b | hidden 1b | type 3b | reserved 1b),
    /// 16 random bytes (salt + encrypted metadata key, unused outside Google's
    /// servers), and the length-prefixed name.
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
        // Real `n` TXT record captured from Packet on the network ("Epic-Desktop", laptop).
        let raw = b64_decode("BvUDFo6_RQ5YWNbdMY45N6cMRXBpYy1EZXNrdG9w").unwrap();
        let info = EndpointInfo::decode(&raw).unwrap();
        assert_eq!(info.device_type, DeviceType::Laptop);
        assert_eq!(info.name.as_deref(), Some("Epic-Desktop"));
        // Real instance name from that same advertisement.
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

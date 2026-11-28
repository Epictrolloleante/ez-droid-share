//! BLE beacon that "wakes up" nearby Android devices.
//!
//! Android doesn't advertise its Quick Share mDNS service all the time: it does
//! so when it sees a BLE advertisement with service UUID 0xFE2C and data starting
//! with `FC 12 8E 01 42 00…`. It's the same advertisement a phone emits while
//! looking for someone to share with (the one that triggers the "a nearby device
//! is sharing" notification). We emit it while searching for targets.

use crate::error::Result;

/// Fixed service data prefix, followed by 10 random bytes.
pub const SERVICE_DATA_PREFIX: [u8; 14] = [0xfc, 0x12, 0x8e, 0x01, 0x42, 0, 0, 0, 0, 0, 0, 0, 0, 0];

pub fn service_data() -> Vec<u8> {
    let mut data = SERVICE_DATA_PREFIX.to_vec();
    data.extend(crate::crypto::random_bytes(10));
    data
}

#[cfg(feature = "ble")]
mod imp {
    use super::*;
    use crate::error::Error;

    /// BlueZ keeps the advertisement active while this exists.
    pub struct Beacon {
        _handle: bluer::adv::AdvertisementHandle,
        _session: bluer::Session,
    }

    fn ble_err(e: bluer::Error) -> Error {
        Error::Ble(e.to_string())
    }

    pub async fn start_beacon() -> Result<Beacon> {
        let session = bluer::Session::new().await.map_err(ble_err)?;
        let adapter = session.default_adapter().await.map_err(ble_err)?;
        if !adapter.is_powered().await.map_err(ble_err)? {
            return Err(Error::Ble("Bluetooth is turned off".into()));
        }
        let uuid = bluer::Uuid::from_u128(0x0000fe2c_0000_1000_8000_00805f9b34fb);
        // No UUID list, only the service data, to fit in the 31 bytes of a
        // legacy BLE advertisement (same as Android does).
        let adv = bluer::adv::Advertisement {
            advertisement_type: bluer::adv::Type::Broadcast,
            service_data: [(uuid, service_data())].into_iter().collect(),
            ..Default::default()
        };
        let handle = adapter.advertise(adv).await.map_err(ble_err)?;
        tracing::info!("Quick Share BLE advertisement active");
        Ok(Beacon {
            _handle: handle,
            _session: session,
        })
    }
}

#[cfg(not(feature = "ble"))]
mod imp {
    use super::*;
    use crate::error::Error;

    pub struct Beacon;

    pub async fn start_beacon() -> Result<Beacon> {
        Err(Error::Ble("built without BLE support".into()))
    }
}

pub use imp::{start_beacon, Beacon};

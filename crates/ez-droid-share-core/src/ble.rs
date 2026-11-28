//! Señal BLE que "despierta" a los Android cercanos.
//!
//! Android no anuncia su servicio mDNS de Quick Share todo el tiempo: lo hace
//! cuando ve un anuncio BLE con UUID de servicio 0xFE2C y datos que empiezan
//! con `FC 12 8E 01 42 00…`. Es el mismo anuncio que emite el teléfono cuando
//! busca a quién compartir (y que provoca el aviso "un dispositivo cercano
//! está compartiendo"). Lo emitimos mientras buscamos destinos.

use crate::error::Result;

/// Prefijo fijo de los datos de servicio; luego van 10 bytes aleatorios.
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

    /// Mientras exista, BlueZ mantiene el anuncio activo.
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
            return Err(Error::Ble("el Bluetooth está apagado".into()));
        }
        let uuid = bluer::Uuid::from_u128(0x0000fe2c_0000_1000_8000_00805f9b34fb);
        // Sin lista de UUIDs: solo los datos de servicio, para caber en los
        // 31 bytes de un anuncio BLE clásico (igual que hace Android).
        let adv = bluer::adv::Advertisement {
            advertisement_type: bluer::adv::Type::Broadcast,
            service_data: [(uuid, service_data())].into_iter().collect(),
            ..Default::default()
        };
        let handle = adapter.advertise(adv).await.map_err(ble_err)?;
        tracing::info!("anuncio BLE de Quick Share activo");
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
        Err(Error::Ble("compilado sin soporte BLE".into()))
    }
}

pub use imp::{start_beacon, Beacon};

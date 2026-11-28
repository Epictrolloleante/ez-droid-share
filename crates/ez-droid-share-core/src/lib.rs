//! Implementación del protocolo Quick Share (antes Nearby Share) de Google
//! para Linux: recibir y enviar archivos a teléfonos Android por Wi-Fi.
//!
//! ```no_run
//! use ez_droid_share_core::{start, Command, Config, DeviceType, Event};
//!
//! let handle = start(
//!     Config {
//!         device_name: "Mi PC".into(),
//!         device_type: DeviceType::Laptop,
//!         download_dir: "/tmp".into(),
//!         port: 0,
//!         visible: true,
//!     },
//!     |event: Event| println!("{event:?}"),
//! )
//! .unwrap();
//! handle.send(Command::StartDiscovery);
//! ```

pub mod ble;
pub mod crypto;
pub mod endpoint;
mod error;
pub mod frames;
mod inbound;
pub mod mdns;
mod outbound;
pub mod proto;
mod service;
pub mod session;
mod transfer;
pub mod unicast;

pub use endpoint::{DeviceType, EndpointInfo};
pub use error::{Error, Result};
pub use inbound::sanitize_file_name;
pub use service::{start, Command, Config, Event, Handle, RemoteDevice};
pub use transfer::{Direction, ReceivedText, Transfer, TransferItem, TransferState};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("error de red: {0}")]
    Io(#[from] std::io::Error),
    #[error("mensaje mal formado: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("error de protocolo: {0}")]
    Protocol(String),
    #[error("mDNS: {0}")]
    Mdns(String),
    #[error("Bluetooth: {0}")]
    Ble(String),
    #[error("el otro dispositivo rechazó la transferencia")]
    Rejected,
    #[error("transferencia cancelada")]
    Cancelled,
    #[error("se agotó el tiempo de espera")]
    Timeout,
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<tokio::time::error::Elapsed> for Error {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        Error::Timeout
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network error: {0}")]
    Io(#[from] std::io::Error),
    #[error("malformed message: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("mDNS: {0}")]
    Mdns(String),
    #[error("Bluetooth: {0}")]
    Ble(String),
    #[error("the other device declined the transfer")]
    Rejected,
    #[error("transfer cancelled")]
    Cancelled,
    #[error("timed out")]
    Timeout,
    #[error("the other device doesn't have enough space")]
    NotEnoughSpace,
    #[error("the other device doesn't accept this type of content")]
    Unsupported,
    #[error("the other device closed the connection")]
    PeerClosed,
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<tokio::time::error::Elapsed> for Error {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        Error::Timeout
    }
}

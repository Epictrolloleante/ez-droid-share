//! Marco TCP (prefijo de longitud) y constructores de los mensajes protobuf.

use prost::Message;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::crypto::random_bytes;
use crate::endpoint::EndpointInfo;
use crate::error::{Error, Result};
use crate::proto::{conn, share};

/// Tope por mensaje. Los trozos de archivo son de 512 KiB, así que sobra.
pub const MAX_FRAME: usize = 8 * 1024 * 1024;

/// Cada mensaje viaja como `u32` big-endian con la longitud + el protobuf.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>> {
    let len = r.read_u32().await? as usize;
    if len > MAX_FRAME {
        return Err(Error::Protocol(format!("mensaje demasiado grande ({len} bytes)")));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(buf)
}

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, data: &[u8]) -> Result<()> {
    w.write_u32(data.len() as u32).await?;
    w.write_all(data).await?;
    w.flush().await?;
    Ok(())
}

/// ID positivo aleatorio para payloads y archivos.
pub fn random_id() -> i64 {
    (rand::random::<u64>() >> 1) as i64
}

// ---------------------------------------------------------------------------
// Capa Nearby Connections (OfflineFrame)
// ---------------------------------------------------------------------------

use conn::v1_frame::FrameType as ConnType;

fn offline(kind: ConnType, fill: impl FnOnce(&mut conn::V1Frame)) -> conn::OfflineFrame {
    let mut v1 = conn::V1Frame {
        r#type: Some(kind as i32),
        ..Default::default()
    };
    fill(&mut v1);
    conn::OfflineFrame {
        version: Some(conn::offline_frame::Version::V1 as i32),
        v1: Some(v1),
    }
}

pub fn connection_request(endpoint_id: &str, info: &EndpointInfo) -> conn::OfflineFrame {
    offline(ConnType::ConnectionRequest, |v1| {
        v1.connection_request = Some(conn::ConnectionRequestFrame {
            endpoint_id: Some(endpoint_id.to_string()),
            endpoint_name: info.name.clone(),
            endpoint_info: Some(info.encode()),
            mediums: vec![conn::connection_request_frame::Medium::WifiLan as i32],
            ..Default::default()
        });
    })
}

#[allow(deprecated)] // `status` está obsoleto pero Android aún lo lee.
pub fn connection_response_accept() -> conn::OfflineFrame {
    offline(ConnType::ConnectionResponse, |v1| {
        v1.connection_response = Some(conn::ConnectionResponseFrame {
            status: Some(0),
            response: Some(conn::connection_response_frame::ResponseStatus::Accept as i32),
            os_info: Some(conn::OsInfo {
                r#type: Some(conn::os_info::OsType::Linux as i32),
            }),
            ..Default::default()
        });
    })
}

pub fn keep_alive(ack: bool) -> conn::OfflineFrame {
    offline(ConnType::KeepAlive, |v1| {
        v1.keep_alive = Some(conn::KeepAliveFrame {
            ack: Some(ack),
            seq_num: None,
        });
    })
}

pub fn disconnection() -> conn::OfflineFrame {
    offline(ConnType::Disconnection, |v1| {
        v1.disconnection = Some(conn::DisconnectionFrame::default());
    })
}

pub use conn::payload_transfer_frame::payload_header::PayloadType;

pub struct Chunk<'a> {
    pub payload_id: i64,
    pub kind: PayloadType,
    pub total_size: i64,
    pub offset: i64,
    pub body: &'a [u8],
    pub last: bool,
    pub file_name: Option<&'a str>,
}

pub fn payload_chunk(c: Chunk<'_>) -> conn::OfflineFrame {
    use conn::payload_transfer_frame as ptf;
    offline(ConnType::PayloadTransfer, |v1| {
        v1.payload_transfer = Some(conn::PayloadTransferFrame {
            packet_type: Some(ptf::PacketType::Data as i32),
            payload_header: Some(ptf::PayloadHeader {
                id: Some(c.payload_id),
                r#type: Some(c.kind as i32),
                total_size: Some(c.total_size),
                is_sensitive: Some(false),
                file_name: c.file_name.map(str::to_string),
                ..Default::default()
            }),
            payload_chunk: Some(ptf::PayloadChunk {
                flags: Some(if c.last { 1 } else { 0 }),
                offset: Some(c.offset),
                body: Some(c.body.to_vec()),
                index: None,
            }),
            control_message: None,
        });
    })
}

// ---------------------------------------------------------------------------
// Capa Nearby Sharing (Frame), viaja dentro de payloads BYTES
// ---------------------------------------------------------------------------

use share::v1_frame::FrameType as ShareType;

fn share_frame(kind: ShareType, fill: impl FnOnce(&mut share::V1Frame)) -> Vec<u8> {
    let mut v1 = share::V1Frame {
        r#type: Some(kind as i32),
        ..Default::default()
    };
    fill(&mut v1);
    share::Frame {
        version: Some(share::frame::Version::V1 as i32),
        v1: Some(v1),
    }
    .encode_to_vec()
}

/// Sin cuenta de Google no hay certificados reales que firmar; Android acepta
/// valores aleatorios y luego un `PairedKeyResult` con estado `UNABLE`.
pub fn paired_key_encryption() -> Vec<u8> {
    share_frame(ShareType::PairedKeyEncryption, |v1| {
        v1.paired_key_encryption = Some(share::PairedKeyEncryptionFrame {
            signed_data: Some(random_bytes(72)),
            secret_id_hash: Some(random_bytes(6)),
            ..Default::default()
        });
    })
}

pub fn paired_key_result() -> Vec<u8> {
    share_frame(ShareType::PairedKeyResult, |v1| {
        v1.paired_key_result = Some(share::PairedKeyResultFrame {
            status: Some(share::paired_key_result_frame::Status::Unable as i32),
            os_type: None,
        });
    })
}

pub use share::connection_response_frame::Status as ResponseStatus;

pub fn response(status: ResponseStatus) -> Vec<u8> {
    share_frame(ShareType::Response, |v1| {
        v1.connection_response = Some(share::ConnectionResponseFrame {
            status: Some(status as i32),
            ..Default::default()
        });
    })
}

pub fn introduction(files: Vec<share::FileMetadata>) -> Vec<u8> {
    share_frame(ShareType::Introduction, |v1| {
        v1.introduction = Some(share::IntroductionFrame {
            file_metadata: files,
            ..Default::default()
        });
    })
}

pub fn cancel() -> Vec<u8> {
    share_frame(ShareType::Cancel, |_| {})
}

pub fn decode_share(data: &[u8]) -> Option<share::V1Frame> {
    share::Frame::decode(data).ok()?.v1
}

/// Tipo de archivo que Android usa para el ícono.
pub fn file_kind_for_mime(mime: &str) -> share::file_metadata::Type {
    use share::file_metadata::Type;
    match mime.split('/').next().unwrap_or_default() {
        "image" => Type::Image,
        "video" => Type::Video,
        "audio" => Type::Audio,
        _ if mime == "application/vnd.android.package-archive" => Type::AndroidApp,
        _ => Type::Unknown,
    }
}

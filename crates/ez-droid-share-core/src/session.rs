//! Established connection: handshake (UKEY2) and the encrypted channel with
//! the payload layer on top.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use prost::Message;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

use crate::crypto::{self, CipherKeys, Decryptor, Encryptor, Keypair, Role, NEXT_PROTOCOL};
use crate::endpoint::EndpointInfo;
use crate::error::{Error, Result};
use crate::frames::{self, read_frame, write_frame, Chunk, PayloadType};
use crate::proto::conn;
use crate::proto::securegcm as sg;

/// Limit for BYTES payloads (control messages or shared text).
const MAX_BYTES_PAYLOAD: usize = 16 * 1024 * 1024;

pub struct Established {
    pub reader: SecureReader,
    pub writer: SecureWriter,
    /// 4-digit PIN that the other device also shows.
    pub pin: String,
    /// Info the other device sent in its `ConnectionRequest` (server only).
    pub peer: Option<EndpointInfo>,
}

fn ukey2_message(kind: sg::ukey2_message::Type, data: Vec<u8>) -> Vec<u8> {
    sg::Ukey2Message {
        message_type: Some(kind as i32),
        message_data: Some(data),
    }
    .encode_to_vec()
}

fn expect_ukey2(raw: &[u8], kind: sg::ukey2_message::Type) -> Result<Vec<u8>> {
    let msg = sg::Ukey2Message::decode(raw)?;
    if msg.message_type() == sg::ukey2_message::Type::Alert {
        let alert = sg::Ukey2Alert::decode(msg.message_data()).unwrap_or_default();
        return Err(Error::Protocol(format!(
            "the other device aborted UKEY2: {:?}",
            alert.r#type()
        )));
    }
    if msg.message_type() != kind {
        return Err(Error::Protocol(format!(
            "expected {kind:?}, got {:?}",
            msg.message_type()
        )));
    }
    Ok(msg.message_data.unwrap_or_default())
}

fn split(stream: TcpStream, keys: &CipherKeys) -> (SecureReader, SecureWriter) {
    let (r, w) = stream.into_split();
    (
        SecureReader {
            r,
            dec: Decryptor::new(keys),
            buffers: HashMap::new(),
        },
        SecureWriter {
            w,
            enc: Encryptor::new(keys),
        },
    )
}

/// Receiving side: someone connected to our port.
pub async fn server_handshake(mut stream: TcpStream) -> Result<Established> {
    // 1. ConnectionRequest (plaintext).
    let raw = read_frame(&mut stream).await?;
    let req = conn::OfflineFrame::decode(raw.as_slice())?
        .v1
        .and_then(|v1| v1.connection_request)
        .ok_or_else(|| Error::Protocol("expected ConnectionRequest".into()))?;
    let peer = req.endpoint_info.as_deref().and_then(EndpointInfo::decode).or_else(|| {
        req.endpoint_name
            .clone()
            .map(|n| EndpointInfo::new(crate::DeviceType::Unknown, n))
    });

    // 2. UKEY2 ClientInit.
    let m1 = read_frame(&mut stream).await?;
    let client_init = sg::Ukey2ClientInit::decode(expect_ukey2(&m1, sg::ukey2_message::Type::ClientInit)?.as_slice())?;
    if client_init.next_protocol() != NEXT_PROTOCOL {
        return Err(Error::Protocol(format!(
            "unsupported protocol: {}",
            client_init.next_protocol()
        )));
    }
    let commitment = client_init
        .cipher_commitments
        .iter()
        .find(|c| c.handshake_cipher() == sg::Ukey2HandshakeCipher::P256Sha512)
        .and_then(|c| c.commitment.clone())
        .ok_or_else(|| Error::Protocol("client doesn't offer P256_SHA512".into()))?;

    // 3. UKEY2 ServerInit.
    let keypair = Keypair::generate();
    let m2 = ukey2_message(
        sg::ukey2_message::Type::ServerInit,
        sg::Ukey2ServerInit {
            version: Some(1),
            random: Some(crypto::random_bytes(32)),
            handshake_cipher: Some(sg::Ukey2HandshakeCipher::P256Sha512 as i32),
            public_key: Some(keypair.public_key_proto()),
        }
        .encode_to_vec(),
    );
    write_frame(&mut stream, &m2).await?;

    // 4. UKEY2 ClientFinished: its hash must match the commitment.
    let m3 = read_frame(&mut stream).await?;
    if crypto::sha512(&m3) != commitment {
        return Err(Error::Protocol("UKEY2 commitment mismatch".into()));
    }
    let finished =
        sg::Ukey2ClientFinished::decode(expect_ukey2(&m3, sg::ukey2_message::Type::ClientFinish)?.as_slice())?;
    let peer_key = crypto::parse_public_key(finished.public_key())?;
    let out = crypto::derive_ukey2(&keypair.diffie_hellman(&peer_key), &m1, &m2);
    let keys = crypto::derive_cipher_keys(&out.next_secret, Role::Server);

    // 5. ConnectionResponse exchange (last plaintext message).
    expect_connection_accept(&read_frame(&mut stream).await?)?;
    write_frame(&mut stream, &frames::connection_response_accept().encode_to_vec()).await?;

    let (reader, writer) = split(stream, &keys);
    Ok(Established {
        reader,
        writer,
        pin: crypto::pin_code(&out.auth_string),
        peer,
    })
}

/// Sending side: we connect to a device found via mDNS.
pub async fn client_handshake(mut stream: TcpStream, endpoint_id: &str, me: &EndpointInfo) -> Result<Established> {
    write_frame(
        &mut stream,
        &frames::connection_request(endpoint_id, me).encode_to_vec(),
    )
    .await?;

    let keypair = Keypair::generate();
    let m3 = ukey2_message(
        sg::ukey2_message::Type::ClientFinish,
        sg::Ukey2ClientFinished {
            public_key: Some(keypair.public_key_proto()),
        }
        .encode_to_vec(),
    );
    let m1 = ukey2_message(
        sg::ukey2_message::Type::ClientInit,
        sg::Ukey2ClientInit {
            version: Some(1),
            random: Some(crypto::random_bytes(32)),
            cipher_commitments: vec![sg::ukey2_client_init::CipherCommitment {
                handshake_cipher: Some(sg::Ukey2HandshakeCipher::P256Sha512 as i32),
                commitment: Some(crypto::sha512(&m3)),
            }],
            next_protocol: Some(NEXT_PROTOCOL.to_string()),
        }
        .encode_to_vec(),
    );
    write_frame(&mut stream, &m1).await?;

    let m2 = read_frame(&mut stream).await?;
    let server_init = sg::Ukey2ServerInit::decode(expect_ukey2(&m2, sg::ukey2_message::Type::ServerInit)?.as_slice())?;
    if server_init.handshake_cipher() != sg::Ukey2HandshakeCipher::P256Sha512 {
        return Err(Error::Protocol("server chose an unsupported cipher".into()));
    }
    let peer_key = crypto::parse_public_key(server_init.public_key())?;
    write_frame(&mut stream, &m3).await?;

    let out = crypto::derive_ukey2(&keypair.diffie_hellman(&peer_key), &m1, &m2);
    let keys = crypto::derive_cipher_keys(&out.next_secret, Role::Client);

    write_frame(&mut stream, &frames::connection_response_accept().encode_to_vec()).await?;
    expect_connection_accept(&read_frame(&mut stream).await?)?;

    let (reader, writer) = split(stream, &keys);
    Ok(Established {
        reader,
        writer,
        pin: crypto::pin_code(&out.auth_string),
        peer: None,
    })
}

fn expect_connection_accept(raw: &[u8]) -> Result<()> {
    let resp = conn::OfflineFrame::decode(raw)?
        .v1
        .and_then(|v1| v1.connection_response)
        .ok_or_else(|| Error::Protocol("expected ConnectionResponse".into()))?;
    if resp.response() == conn::connection_response_frame::ResponseStatus::Reject {
        return Err(Error::Rejected);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Encrypted channel
// ---------------------------------------------------------------------------

pub struct SecureWriter {
    w: OwnedWriteHalf,
    enc: Encryptor,
}

impl SecureWriter {
    pub async fn send(&mut self, frame: &conn::OfflineFrame) -> Result<()> {
        if let Some(v1) = &frame.v1 {
            tracing::trace!(kind = ?v1.r#type(), "→ offline frame");
        }
        let sealed = self.enc.seal(&frame.encode_to_vec());
        write_frame(&mut self.w, &sealed).await
    }

    /// Sends a Sharing-layer message as a BYTES payload. Same as Android: one
    /// chunk with the whole content and an empty one with LAST_CHUNK.
    pub async fn send_share(&mut self, bytes: Vec<u8>) -> Result<()> {
        if let Some(f) = frames::decode_share(&bytes) {
            tracing::debug!(kind = ?f.r#type(), "→ sharing frame");
        }
        let payload_id = frames::random_id();
        let total = bytes.len() as i64;
        self.send(&frames::payload_chunk(Chunk {
            payload_id,
            kind: PayloadType::Bytes,
            total_size: total,
            offset: 0,
            body: &bytes,
            last: false,
            file_name: None,
        }))
        .await?;
        self.send(&frames::payload_chunk(Chunk {
            payload_id,
            kind: PayloadType::Bytes,
            total_size: total,
            offset: total,
            body: &[],
            last: true,
            file_name: None,
        }))
        .await
    }
}

pub type SharedWriter = Arc<Mutex<SecureWriter>>;

/// What can arrive over the encrypted channel, already reassembled.
#[derive(Debug)]
pub enum Incoming {
    /// Complete BYTES payload (Sharing message or shared text).
    Bytes {
        payload_id: i64,
        data: Vec<u8>,
    },
    /// A file chunk.
    FileChunk {
        payload_id: i64,
        offset: i64,
        body: Vec<u8>,
        last: bool,
    },
    KeepAlive {
        ack: bool,
    },
    /// The other device cancelled an in-flight payload.
    PayloadCancelled,
    Disconnect,
}

pub struct SecureReader {
    r: OwnedReadHalf,
    dec: Decryptor,
    buffers: HashMap<i64, Vec<u8>>,
}

impl SecureReader {
    pub async fn next(&mut self) -> Result<Incoming> {
        use conn::payload_transfer_frame::{control_message::EventType, PacketType};
        use conn::v1_frame::FrameType;
        loop {
            let raw = read_frame(&mut self.r).await?;
            let plain = self.dec.open(&raw)?;
            let Some(v1) = conn::OfflineFrame::decode(plain.as_slice())?.v1 else {
                continue;
            };
            tracing::debug!(kind = ?v1.r#type(), "← offline frame");
            match v1.r#type() {
                FrameType::KeepAlive => {
                    let ack = v1.keep_alive.map(|k| k.ack()).unwrap_or(false);
                    return Ok(Incoming::KeepAlive { ack });
                }
                FrameType::Disconnection => {
                    tracing::debug!(frame = ?v1.disconnection, "← disconnection");
                    return Ok(Incoming::Disconnect);
                }
                FrameType::PayloadTransfer => {
                    let Some(pt) = v1.payload_transfer else { continue };
                    if pt.packet_type() == PacketType::Control {
                        tracing::debug!(control = ?pt.control_message, header = ?pt.payload_header, "← payload control");
                        let ev = pt.control_message.map(|c| c.event()).unwrap_or_default();
                        if matches!(ev, EventType::PayloadCanceled | EventType::PayloadError) {
                            return Ok(Incoming::PayloadCancelled);
                        }
                        continue;
                    }
                    let (Some(header), Some(chunk)) = (pt.payload_header, pt.payload_chunk) else {
                        continue;
                    };
                    let payload_id = header.id();
                    let last = chunk.flags() & 1 == 1;
                    let offset = chunk.offset();
                    let body = chunk.body.unwrap_or_default();
                    match header.r#type() {
                        PayloadType::Bytes => {
                            let buf = self.buffers.entry(payload_id).or_default();
                            if buf.len() + body.len() > MAX_BYTES_PAYLOAD {
                                return Err(Error::Protocol("BYTES payload too large".into()));
                            }
                            buf.extend_from_slice(&body);
                            if last {
                                let data = self.buffers.remove(&payload_id).unwrap_or_default();
                                return Ok(Incoming::Bytes { payload_id, data });
                            }
                        }
                        PayloadType::File => {
                            return Ok(Incoming::FileChunk {
                                payload_id,
                                offset,
                                body,
                                last,
                            });
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    /// Reads on a separate task and delivers messages over a channel, so the
    /// rest of the code can use `select!` without cutting a read in half.
    pub fn spawn_pump(mut self) -> (mpsc::Receiver<Result<Incoming>>, JoinHandle<()>) {
        let (tx, rx) = mpsc::channel(8);
        let handle = tokio::spawn(async move {
            loop {
                let msg = self.next().await;
                let stop = matches!(msg, Err(_) | Ok(Incoming::Disconnect));
                if tx.send(msg).await.is_err() || stop {
                    break;
                }
            }
        });
        (rx, handle)
    }
}

/// Android drops the connection if it doesn't get a KEEP_ALIVE every ~10 s.
pub fn spawn_keepalive(writer: SharedWriter) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(10));
        tick.tick().await;
        loop {
            tick.tick().await;
            if writer.lock().await.send(&frames::keep_alive(false)).await.is_err() {
                break;
            }
        }
    })
}

/// Aborts a task when dropped (also when the owning task is aborted).
pub struct AbortOnDrop(pub JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

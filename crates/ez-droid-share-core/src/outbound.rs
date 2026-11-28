//! Envío: nos conectamos a un equipo descubierto y le mandamos archivos.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Mutex};

use crate::error::{Error, Result};
use crate::frames::{self, Chunk, PayloadType, ResponseStatus};
use crate::proto::share;
use crate::service::{RemoteDevice, Shared};
use crate::session::{self, AbortOnDrop, Incoming, SharedWriter};
use crate::transfer::{Direction, Tracker, TransferItem, TransferState};

const CHUNK_SIZE: usize = 512 * 1024;
/// Tiempo para que la persona del otro lado acepte.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(120);

struct OutgoingFile {
    path: PathBuf,
    name: String,
    size: u64,
    payload_id: i64,
}

pub(crate) async fn run(shared: Arc<Shared>, id: u64, device: RemoteDevice, paths: Vec<PathBuf>) {
    let mut tracker = Tracker::new(
        shared.clone(),
        id,
        Direction::Outgoing,
        device.name.clone(),
        device.device_type,
    );
    let res = send(&shared, &mut tracker, &device, paths).await;
    tracker.finish(res);
}

async fn send(shared: &Arc<Shared>, tracker: &mut Tracker, device: &RemoteDevice, paths: Vec<PathBuf>) -> Result<()> {
    let mut files = Vec::new();
    let mut metadata = Vec::new();
    for path in paths {
        let meta = tokio::fs::metadata(&path).await?;
        if !meta.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "archivo".into());
        let mime = mime_guess::from_path(&path).first_or_octet_stream().to_string();
        let payload_id = frames::random_id();
        metadata.push(share::FileMetadata {
            name: Some(name.clone()),
            r#type: Some(frames::file_kind_for_mime(&mime) as i32),
            payload_id: Some(payload_id),
            size: Some(meta.len() as i64),
            mime_type: Some(mime),
            id: Some(frames::random_id()),
            ..Default::default()
        });
        tracker.t.items.push(TransferItem {
            name: name.clone(),
            size: meta.len(),
        });
        tracker.t.bytes_total += meta.len();
        files.push(OutgoingFile {
            path,
            name,
            size: meta.len(),
            payload_id,
        });
    }
    if files.is_empty() {
        return Err(Error::Protocol("no hay archivos para enviar".into()));
    }
    tracker.emit();

    let stream = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(device.addr)).await??;
    let _ = stream.set_nodelay(true);
    let me = shared.my_endpoint_info();
    let est = tokio::time::timeout(
        Duration::from_secs(15),
        session::client_handshake(stream, &shared.endpoint_id, &me),
    )
    .await??;
    tracker.t.pin = Some(est.pin.clone());
    tracker.emit();

    let writer: SharedWriter = Arc::new(Mutex::new(est.writer));
    let _keepalive = AbortOnDrop(session::spawn_keepalive(writer.clone()));
    let (mut inbox, pump) = est.reader.spawn_pump();
    let _pump = AbortOnDrop(pump);

    writer.lock().await.send_share(frames::paired_key_encryption()).await?;

    // Negociación hasta que el otro lado acepte o rechace.
    let mut intro_sent = false;
    let deadline = tokio::time::sleep(ACCEPT_TIMEOUT);
    tokio::pin!(deadline);
    loop {
        let msg = tokio::select! {
            m = inbox.recv() => m.ok_or_else(|| Error::Protocol("la conexión se cerró".into()))??,
            _ = &mut deadline => {
                let _ = writer.lock().await.send_share(frames::cancel()).await;
                return Err(Error::Timeout);
            }
        };
        match msg {
            Incoming::KeepAlive { ack: false } => writer.lock().await.send(&frames::keep_alive(true)).await?,
            Incoming::Disconnect => {
                return Err(Error::Protocol(
                    "el otro dispositivo cerró la conexión antes de aceptar".into(),
                ))
            }
            Incoming::PayloadCancelled => return Err(Error::Cancelled),
            Incoming::Bytes { data, .. } => {
                let Some(frame) = frames::decode_share(&data) else {
                    continue;
                };
                tracing::debug!(kind = ?frame.r#type(), "← sharing frame");
                use share::v1_frame::FrameType;
                match frame.r#type() {
                    FrameType::PairedKeyEncryption => {
                        writer.lock().await.send_share(frames::paired_key_result()).await?;
                    }
                    FrameType::PairedKeyResult if !intro_sent => {
                        writer
                            .lock()
                            .await
                            .send_share(frames::introduction(metadata.clone()))
                            .await?;
                        intro_sent = true;
                        tracker.set_state(TransferState::AwaitingPeer);
                    }
                    FrameType::Response => {
                        let status = frame.connection_response.map(|r| r.status()).unwrap_or_default();
                        match status {
                            ResponseStatus::Accept => break,
                            ResponseStatus::Reject => return Err(Error::Rejected),
                            ResponseStatus::NotEnoughSpace => {
                                return Err(Error::Protocol("el otro equipo no tiene espacio suficiente".into()))
                            }
                            ResponseStatus::UnsupportedAttachmentType => {
                                return Err(Error::Protocol("el otro equipo no acepta este tipo de archivo".into()))
                            }
                            ResponseStatus::TimedOut => return Err(Error::Timeout),
                            ResponseStatus::Unknown => {}
                        }
                    }
                    FrameType::Cancel => return Err(Error::Cancelled),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    tracker.set_state(TransferState::InProgress);
    let mut buf = vec![0u8; CHUNK_SIZE];
    for f in &files {
        let mut file = tokio::fs::File::open(&f.path).await?;
        let mut offset: u64 = 0;
        loop {
            check_inbox(&mut inbox, &writer).await?;
            let n = file.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            writer
                .lock()
                .await
                .send(&frames::payload_chunk(Chunk {
                    payload_id: f.payload_id,
                    kind: PayloadType::File,
                    total_size: f.size as i64,
                    offset: offset as i64,
                    body: &buf[..n],
                    last: false,
                    file_name: Some(&f.name),
                }))
                .await?;
            offset += n as u64;
            tracker.add_progress(n as u64);
        }
        writer
            .lock()
            .await
            .send(&frames::payload_chunk(Chunk {
                payload_id: f.payload_id,
                kind: PayloadType::File,
                total_size: f.size as i64,
                offset: offset as i64,
                body: &[],
                last: true,
                file_name: Some(&f.name),
            }))
            .await?;
    }

    writer.lock().await.send(&frames::disconnection()).await?;
    tracker.set_state(TransferState::Done);
    // Deja que el receptor termine de escribir antes de cerrar el socket.
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(Ok(msg)) = inbox.recv().await {
            if matches!(msg, Incoming::Disconnect) {
                break;
            }
        }
    })
    .await;
    Ok(())
}

/// Atiende lo que haya llegado mientras mandamos trozos, sin bloquear.
async fn check_inbox(inbox: &mut mpsc::Receiver<Result<Incoming>>, writer: &SharedWriter) -> Result<()> {
    while let Ok(msg) = inbox.try_recv() {
        match msg? {
            Incoming::KeepAlive { ack: false } => writer.lock().await.send(&frames::keep_alive(true)).await?,
            Incoming::Disconnect | Incoming::PayloadCancelled => return Err(Error::Cancelled),
            Incoming::Bytes { data, .. }
                if frames::decode_share(&data).is_some_and(|f| f.r#type() == share::v1_frame::FrameType::Cancel) =>
            {
                return Err(Error::Cancelled);
            }
            _ => {}
        }
    }
    Ok(())
}

//! Recepción: alguien se conectó a nuestro puerto para mandarnos archivos.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::fs::File;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, Mutex};

use crate::endpoint::DeviceType;
use crate::error::{Error, Result};
use crate::frames::{self, ResponseStatus};
use crate::proto::share;
use crate::service::Shared;
use crate::session::{self, AbortOnDrop, Incoming, SharedWriter};
use crate::transfer::{Direction, ReceivedText, Tracker, TransferItem, TransferState};

/// Tiempo para que el usuario acepte antes de rechazar solo.
const DECISION_TIMEOUT: Duration = Duration::from_secs(90);

pub(crate) async fn run(shared: Arc<Shared>, id: u64, stream: TcpStream, peer: SocketAddr) {
    let mut tracker = Tracker::new(
        shared.clone(),
        id,
        Direction::Incoming,
        peer.ip().to_string(),
        DeviceType::Unknown,
    );
    let mut files = PartialFiles::default();
    let res = receive(&shared, &mut tracker, &mut files, stream).await;
    tracker.finish(res);
}

struct IncomingFile {
    path: PathBuf,
    file: Option<File>,
    written: u64,
    done: bool,
}

/// Archivos que se están escribiendo. Si la transferencia falla o se aborta,
/// `Drop` borra los que quedaron incompletos.
#[derive(Default)]
struct PartialFiles(HashMap<i64, IncomingFile>);

impl Drop for PartialFiles {
    fn drop(&mut self) {
        for f in self.0.values().filter(|f| !f.done) {
            let _ = std::fs::remove_file(&f.path);
        }
    }
}

async fn receive(
    shared: &Arc<Shared>,
    tracker: &mut Tracker,
    files: &mut PartialFiles,
    stream: TcpStream,
) -> Result<()> {
    let _ = stream.set_nodelay(true);
    tracker.emit();

    let est = tokio::time::timeout(Duration::from_secs(15), session::server_handshake(stream)).await??;
    if let Some(peer) = &est.peer {
        tracker.t.peer_type = peer.device_type;
        if let Some(name) = &peer.name {
            tracker.t.peer_name = name.clone();
        }
    }
    tracker.t.pin = Some(est.pin.clone());
    tracker.emit();

    let writer: SharedWriter = Arc::new(Mutex::new(est.writer));
    let _keepalive = AbortOnDrop(session::spawn_keepalive(writer.clone()));
    let (mut inbox, pump) = est.reader.spawn_pump();
    let _pump = AbortOnDrop(pump);

    writer.lock().await.send_share(frames::paired_key_encryption()).await?;

    let mut texts: HashMap<i64, share::TextMetadata> = HashMap::new();
    let mut accepted = false;

    loop {
        let msg = next(&mut inbox).await?;
        match msg {
            Incoming::KeepAlive { ack } => reply_keepalive(&writer, ack).await?,
            Incoming::Disconnect => {
                return if accepted && is_complete(files, &texts) {
                    Ok(())
                } else {
                    Err(Error::Cancelled)
                };
            }
            Incoming::PayloadCancelled => return Err(Error::Cancelled),
            Incoming::Bytes { payload_id, data } => {
                if let Some(meta) = texts.remove(&payload_id) {
                    tracker.add_progress(data.len() as u64);
                    tracker.t.texts.push(ReceivedText {
                        title: meta.text_title().to_string(),
                        text: String::from_utf8_lossy(&data).into_owned(),
                        is_url: meta.r#type() == share::text_metadata::Type::Url,
                    });
                    if is_complete(files, &texts) {
                        return finish_ok(tracker, &mut inbox).await;
                    }
                    tracker.emit();
                    continue;
                }
                let Some(frame) = frames::decode_share(&data) else {
                    continue;
                };
                tracing::debug!(kind = ?frame.r#type(), "← sharing frame");
                use share::v1_frame::FrameType;
                match frame.r#type() {
                    FrameType::PairedKeyEncryption => {
                        writer.lock().await.send_share(frames::paired_key_result()).await?;
                    }
                    FrameType::Cancel => return Err(Error::Cancelled),
                    FrameType::Introduction if !accepted => {
                        let intro = frame.introduction.unwrap_or_default();
                        if intro.file_metadata.is_empty() && intro.text_metadata.is_empty() {
                            writer
                                .lock()
                                .await
                                .send_share(frames::response(ResponseStatus::UnsupportedAttachmentType))
                                .await?;
                            return Err(Error::Protocol(
                                "el otro equipo envió un tipo de contenido no soportado (apps o Wi-Fi)".into(),
                            ));
                        }
                        describe_intro(tracker, &intro);
                        tracker.set_state(TransferState::AwaitingUser);

                        if !wait_for_decision(shared, tracker.t.id, &mut inbox, &writer).await? {
                            writer
                                .lock()
                                .await
                                .send_share(frames::response(ResponseStatus::Reject))
                                .await?;
                            tracker.set_state(TransferState::Rejected);
                            return Ok(());
                        }

                        prepare_files(shared, files, &intro).await?;
                        for t in intro.text_metadata {
                            texts.insert(t.payload_id(), t);
                        }
                        writer
                            .lock()
                            .await
                            .send_share(frames::response(ResponseStatus::Accept))
                            .await?;
                        accepted = true;
                        tracker.set_state(TransferState::InProgress);
                    }
                    _ => {}
                }
            }
            Incoming::FileChunk {
                payload_id,
                offset,
                body,
                last,
            } => {
                let Some(f) = files.0.get_mut(&payload_id) else {
                    continue;
                };
                let Some(file) = f.file.as_mut() else { continue };
                if offset as u64 != f.written {
                    file.seek(std::io::SeekFrom::Start(offset as u64)).await?;
                }
                file.write_all(&body).await?;
                f.written = offset as u64 + body.len() as u64;
                tracker.add_progress(body.len() as u64);
                if last {
                    file.flush().await?;
                    f.file = None;
                    f.done = true;
                    tracker.t.saved_paths.push(f.path.clone());
                    if is_complete(files, &texts) {
                        return finish_ok(tracker, &mut inbox).await;
                    }
                    tracker.emit();
                }
            }
        }
    }
}

async fn next(inbox: &mut mpsc::Receiver<Result<Incoming>>) -> Result<Incoming> {
    match inbox.recv().await {
        Some(msg) => msg,
        None => Err(Error::Protocol("la conexión se cerró".into())),
    }
}

async fn reply_keepalive(writer: &SharedWriter, ack: bool) -> Result<()> {
    if !ack {
        writer.lock().await.send(&frames::keep_alive(true)).await?;
    }
    Ok(())
}

fn is_complete(files: &PartialFiles, texts: &HashMap<i64, share::TextMetadata>) -> bool {
    texts.is_empty() && files.0.values().all(|f| f.done)
}

/// Marca como terminada y espera un momento la desconexión ordenada del emisor.
async fn finish_ok(tracker: &mut Tracker, inbox: &mut mpsc::Receiver<Result<Incoming>>) -> Result<()> {
    tracker.set_state(TransferState::Done);
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(Ok(msg)) = inbox.recv().await {
            if matches!(msg, Incoming::Disconnect) {
                break;
            }
        }
    })
    .await;
    Ok(())
}

fn describe_intro(tracker: &mut Tracker, intro: &share::IntroductionFrame) {
    for f in &intro.file_metadata {
        let size = f.size().max(0) as u64;
        tracker.t.items.push(TransferItem {
            name: f.name().to_string(),
            size,
        });
        tracker.t.bytes_total += size;
    }
    for t in &intro.text_metadata {
        let size = t.size().max(0) as u64;
        let name = match t.r#type() {
            share::text_metadata::Type::Url => "Enlace",
            share::text_metadata::Type::PhoneNumber => "Número de teléfono",
            share::text_metadata::Type::Address => "Dirección",
            _ => "Texto",
        };
        tracker.t.items.push(TransferItem {
            name: name.to_string(),
            size,
        });
        tracker.t.bytes_total += size;
    }
}

/// Espera la respuesta del usuario sin dejar de atender keep-alives ni una
/// posible cancelación del otro lado.
async fn wait_for_decision(
    shared: &Arc<Shared>,
    id: u64,
    inbox: &mut mpsc::Receiver<Result<Incoming>>,
    writer: &SharedWriter,
) -> Result<bool> {
    let (tx, mut rx) = oneshot::channel();
    shared.pending.lock().unwrap().insert(id, tx);
    let deadline = tokio::time::sleep(DECISION_TIMEOUT);
    tokio::pin!(deadline);

    let result = loop {
        tokio::select! {
            answer = &mut rx => break Ok(answer.unwrap_or(false)),
            _ = &mut deadline => break Ok(false),
            msg = next(inbox) => match msg {
                Ok(Incoming::KeepAlive { ack }) => {
                    if let Err(e) = reply_keepalive(writer, ack).await { break Err(e) }
                }
                Ok(Incoming::Bytes { data, .. }) => {
                    if frames::decode_share(&data)
                        .is_some_and(|f| f.r#type() == share::v1_frame::FrameType::Cancel)
                    {
                        break Err(Error::Cancelled);
                    }
                }
                Ok(Incoming::Disconnect | Incoming::PayloadCancelled) => break Err(Error::Cancelled),
                Ok(_) => {}
                Err(e) => break Err(e),
            },
        }
    };
    shared.pending.lock().unwrap().remove(&id);
    result
}

async fn prepare_files(shared: &Arc<Shared>, files: &mut PartialFiles, intro: &share::IntroductionFrame) -> Result<()> {
    let dir = shared.config().download_dir;
    tokio::fs::create_dir_all(&dir).await?;
    for meta in &intro.file_metadata {
        let (path, file) = create_unique(&dir, meta.name()).await?;
        files.0.insert(
            meta.payload_id(),
            IncomingFile {
                path,
                file: Some(file),
                written: 0,
                done: false,
            },
        );
    }
    Ok(())
}

/// Limpia el nombre que mandó el otro equipo para que no pueda escribir fuera
/// de la carpeta de descargas.
pub fn sanitize_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim().trim_start_matches('.');
    if clean.is_empty() {
        "archivo".to_string()
    } else {
        clean.to_string()
    }
}

/// Crea el archivo sin sobrescribir: `foto.jpg`, `foto (1).jpg`, ...
async fn create_unique(dir: &Path, name: &str) -> Result<(PathBuf, File)> {
    let name = sanitize_file_name(name);
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name.as_str(), ""),
    };
    for n in 0..1000 {
        let candidate = if n == 0 {
            name.clone()
        } else {
            format!("{stem} ({n}){ext}")
        };
        let path = dir.join(candidate);
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .await
        {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Protocol(format!("no se encontró un nombre libre para {name}")))
}

#[cfg(test)]
mod tests {
    use super::sanitize_file_name;

    #[test]
    fn sanitize_blocks_path_traversal() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\x\\foto.jpg"), "foto.jpg");
        assert_eq!(sanitize_file_name(".."), "archivo");
        assert_eq!(sanitize_file_name(".bashrc"), "bashrc");
        assert_eq!(sanitize_file_name("IMG 001.jpg"), "IMG 001.jpg");
    }
}

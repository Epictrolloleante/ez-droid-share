//! Una sola instancia: si la app ya está abierta (p. ej. por el arranque
//! automático) y la vuelves a abrir desde el menú, se muestra la existente.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use crate::tray::TrayMsg;

fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join("ez-droid-share.sock")
}

pub struct Instance {
    ctx: Arc<Mutex<Option<egui::Context>>>,
}

impl Instance {
    /// Le da al hilo del socket el contexto de egui para poder despertar la ventana.
    pub fn attach(&self, ctx: egui::Context) {
        *self.ctx.lock().unwrap() = Some(ctx);
    }
}

/// Devuelve `None` si ya había otra instancia (y le pidió mostrarse).
pub fn acquire(tx: Sender<TrayMsg>, background: bool) -> Option<Instance> {
    let path = socket_path();
    if let Ok(mut stream) = UnixStream::connect(&path) {
        if !background {
            let _ = stream.write_all(b"show");
        }
        tracing::info!("ez-droid-share ya está abierto");
        return None;
    }
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("no se pudo crear {}: {e}", path.display());
            return Some(Instance {
                ctx: Arc::new(Mutex::new(None)),
            });
        }
    };
    let ctx: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    let thread_ctx = ctx.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 16];
            let n = stream.read(&mut buf).unwrap_or(0);
            if &buf[..n] == b"show" {
                let _ = tx.send(TrayMsg::Show);
                if let Some(ctx) = thread_ctx.lock().unwrap().as_ref() {
                    ctx.request_repaint();
                }
            }
        }
    });
    Some(Instance { ctx })
}

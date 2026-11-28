//! Single instance: if the app is already running (e.g. started at login)
//! and you open it again from the menu, the existing window is shown.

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
    /// Gives the socket thread the egui context so it can wake the window up.
    pub fn attach(&self, ctx: egui::Context) {
        *self.ctx.lock().unwrap() = Some(ctx);
    }
}

/// Returns `None` if another instance was already running (and asks it to show up).
pub fn acquire(tx: Sender<TrayMsg>, background: bool) -> Option<Instance> {
    let path = socket_path();
    if let Ok(mut stream) = UnixStream::connect(&path) {
        if !background {
            let _ = stream.write_all(b"show");
        }
        tracing::info!("ez-droid-share is already running");
        return None;
    }
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("couldn't create {}: {e}", path.display());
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

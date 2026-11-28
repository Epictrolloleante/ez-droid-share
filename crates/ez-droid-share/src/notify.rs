//! Notificaciones de escritorio (con botones Aceptar/Rechazar).

use std::path::PathBuf;

use ez_droid_share_core::{Command, Handle, Transfer};
use notify_rust::{Notification, Timeout};

use crate::app::{format_size, pretty_path};

fn summary_of_items(t: &Transfer) -> String {
    match t.items.as_slice() {
        [] => "contenido".into(),
        [one] => format!("«{}» ({})", one.name, format_size(one.size)),
        many => format!("{} archivos ({})", many.len(), format_size(t.bytes_total)),
    }
}

/// Avisa de una transferencia entrante. Si la persona responde desde la
/// notificación, se manda la respuesta al servicio.
pub fn incoming(t: &Transfer, handle: Handle, ctx: egui::Context) {
    let id = t.id;
    let summary = format!("{} quiere enviarte algo", t.peer_name);
    let body = format!("{}\nPIN: {}", summary_of_items(t), t.pin.as_deref().unwrap_or("—"));
    std::thread::spawn(move || {
        let shown = Notification::new()
            .appname("ez-droid-share")
            .summary(&summary)
            .body(&body)
            .icon("ez-droid-share")
            .action("accept", "Aceptar")
            .action("reject", "Rechazar")
            .timeout(Timeout::Never)
            .show();
        match shown {
            Ok(n) => n.wait_for_action(|action| {
                let accept = match action {
                    "accept" => true,
                    "reject" => false,
                    _ => return,
                };
                handle.send(Command::Respond { id, accept });
                ctx.request_repaint();
            }),
            Err(e) => tracing::warn!("no se pudo mostrar la notificación: {e}"),
        }
    });
}

pub fn received(t: &Transfer, folder: PathBuf) {
    let summary = format!("Recibido de {}", t.peer_name);
    let body = if t.saved_paths.is_empty() && !t.texts.is_empty() {
        t.texts.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join("\n")
    } else {
        format!("{} guardado en {}", summary_of_items(t), pretty_path(&folder))
    };
    let has_files = !t.saved_paths.is_empty();
    std::thread::spawn(move || {
        let mut n = Notification::new();
        n.appname("ez-droid-share")
            .summary(&summary)
            .body(&body)
            .icon("ez-droid-share");
        if has_files {
            n.action("open", "Abrir carpeta");
        }
        if let Ok(handle) = n.show() {
            handle.wait_for_action(|action| {
                if action == "open" {
                    let _ = open::that_detached(&folder);
                }
            });
        }
    });
}

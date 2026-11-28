//! Desktop notifications (with Accept/Decline buttons).

use std::path::PathBuf;

use ez_droid_share_core::{Command, Handle, Transfer};
use notify_rust::{Notification, Timeout};

use crate::app::{format_size, item_label, pretty_path};
use crate::i18n::{fill, Strings};

fn summary_of_items(t: &Transfer, s: &Strings) -> String {
    match t.items.as_slice() {
        [] => s.notif_content.into(),
        [one] => fill(
            s.notif_one,
            &[("name", &item_label(one, s)), ("size", &format_size(one.size))],
        ),
        many => fill(
            s.notif_many,
            &[("n", &many.len().to_string()), ("size", &format_size(t.bytes_total))],
        ),
    }
}

/// Removes the leading emoji/symbol of a button label ("✔ Accept" → "Accept").
fn plain(label: &str) -> &str {
    label
        .split_once(' ')
        .filter(|(head, _)| !head.chars().any(char::is_alphanumeric))
        .map(|(_, rest)| rest)
        .unwrap_or(label)
}

/// Announces an incoming transfer. If the user answers from the
/// notification, the answer is sent to the service.
pub fn incoming(t: &Transfer, s: &'static Strings, handle: Handle, ctx: egui::Context) {
    let id = t.id;
    let summary = fill(s.notif_wants, &[("name", &t.peer_name)]);
    let body = format!(
        "{}\n{} {}",
        summary_of_items(t, s),
        s.pin_label,
        t.pin.as_deref().unwrap_or("—")
    );
    std::thread::spawn(move || {
        let shown = Notification::new()
            .appname("ez-droid-share")
            .summary(&summary)
            .body(&body)
            .icon("ez-droid-share")
            .action("accept", plain(s.accept))
            .action("reject", plain(s.decline))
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
            Err(e) => tracing::warn!("couldn't show the notification: {e}"),
        }
    });
}

pub fn received(t: &Transfer, s: &'static Strings, folder: PathBuf) {
    let summary = fill(s.notif_received, &[("name", &t.peer_name)]);
    let body = if t.saved_paths.is_empty() && !t.texts.is_empty() {
        t.texts.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join("\n")
    } else {
        fill(
            s.notif_saved,
            &[("what", &summary_of_items(t, s)), ("folder", &pretty_path(&folder))],
        )
    };
    let has_files = !t.saved_paths.is_empty();
    std::thread::spawn(move || {
        let mut n = Notification::new();
        n.appname("ez-droid-share")
            .summary(&summary)
            .body(&body)
            .icon("ez-droid-share");
        if has_files {
            n.action("open", plain(s.open_folder));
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

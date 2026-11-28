//! ez-droid-share: send and receive files with Quick Share on Linux.
//!
//! Usage: `ez-droid-share [--background]`
//!   --background   start hidden in the tray (used by autostart)

mod app;
mod autostart;
mod i18n;
mod notify;
mod settings;
mod single_instance;
mod tray;

use std::sync::mpsc;

fn main() -> eframe::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,mdns_sd=warn,eframe=warn,egui_glow=warn".into()),
        )
        .init();

    let background = std::env::args().any(|a| a == "--background" || a == "--hidden");

    // If an instance is already running, just ask it to show itself.
    let (tray_tx, tray_rx) = mpsc::channel();
    let Some(instance) = single_instance::acquire(tray_tx.clone(), background) else {
        return Ok(());
    };

    let (settings, first_run) = settings::Settings::load();
    if first_run {
        if let Err(e) = settings.save() {
            tracing::warn!("couldn't save the initial settings: {e}");
        }
    }
    if let Err(e) = autostart::sync(settings.autostart) {
        tracing::warn!("couldn't set up autostart: {e}");
    }

    // On Wayland an app can't hide its own window; on XWayland it can.
    // We need that for "minimize to tray".
    if std::env::var_os("DISPLAY").is_some() && std::env::var_os("EDS_FORCE_WAYLAND").is_none() {
        std::env::remove_var("WAYLAND_DISPLAY");
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ez-droid-share")
        .with_app_id("ez-droid-share")
        .with_inner_size([480.0, 700.0])
        .with_min_inner_size([380.0, 480.0])
        .with_drag_and_drop(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/ez-droid-share.png")) {
        viewport = viewport.with_icon(icon);
    }

    eframe::run_native(
        "ez-droid-share",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| {
            instance.attach(cc.egui_ctx.clone());
            Ok(Box::new(app::App::new(cc, settings, background, tray_tx, tray_rx)))
        }),
    )
}

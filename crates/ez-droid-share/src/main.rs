//! ez-droid-share: enviar y recibir archivos por Quick Share en Linux.
//!
//! Uso: `ez-droid-share [--background]`
//!   --background   arranca oculto en la bandeja (lo usa el arranque automático)

mod app;
mod autostart;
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

    // Si ya hay una instancia corriendo, solo le pedimos que se muestre.
    let (tray_tx, tray_rx) = mpsc::channel();
    let Some(instance) = single_instance::acquire(tray_tx.clone(), background) else {
        return Ok(());
    };

    let (settings, first_run) = settings::Settings::load();
    if first_run {
        if let Err(e) = settings.save() {
            tracing::warn!("no se pudo guardar la configuración inicial: {e}");
        }
    }
    if let Err(e) = autostart::sync(settings.autostart) {
        tracing::warn!("no se pudo configurar el arranque automático: {e}");
    }

    // En Wayland una app no puede ocultar su propia ventana; con XWayland sí.
    // Lo necesitamos para "minimizar a la bandeja".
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

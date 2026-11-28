//! Ventana principal.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use egui::{Align, Color32, Layout, Margin, RichText, Ui};
use ez_droid_share_core::{self as eds, Command, Direction, Event, Handle, RemoteDevice, Transfer, TransferState};

use crate::settings::{Medium, Settings};
use crate::tray::{self, TrayMsg};
use crate::{autostart, notify};

const ACCENT: Color32 = Color32::from_rgb(16, 185, 129);
const ACCENT_DARK: Color32 = Color32::from_rgb(4, 120, 87);
const DANGER: Color32 = Color32::from_rgb(239, 68, 68);
const WARN: Color32 = Color32::from_rgb(245, 158, 11);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Send,
    Activity,
    Settings,
}

/// Acciones que se juntan mientras se dibuja y se aplican después
/// (evita pelear con el borrow checker dentro de los closures de egui).
enum Action {
    Respond(u64, bool),
    Cancel(u64),
    SendTo(RemoteDevice),
    RemoveFile(usize),
    ClearFiles,
    PickFiles,
    PickFolder,
    ClearFinished,
    ToggleVisible,
    SaveSettings,
    DiscardSettings,
}

pub struct App {
    handle: Handle,
    events: Receiver<Event>,
    tray_rx: Receiver<TrayMsg>,
    tray: Option<ksni::blocking::Handle<tray::Tray>>,
    settings: Settings,
    draft: Settings,
    tab: Tab,
    devices: BTreeMap<String, RemoteDevice>,
    /// Más recientes primero.
    transfers: Vec<Transfer>,
    selected_files: Vec<PathBuf>,
    picked_files: Option<Receiver<Vec<PathBuf>>>,
    picked_folder: Option<Receiver<PathBuf>>,
    discovering: bool,
    port: Option<u16>,
    notice: Option<(String, bool, Instant)>,
    notified: HashSet<u64>,
    quitting: bool,
    window_visible: bool,
    hide_on_start: bool,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        settings: Settings,
        start_hidden: bool,
        tray_tx: Sender<TrayMsg>,
        tray_rx: Receiver<TrayMsg>,
    ) -> Self {
        setup_style(&cc.egui_ctx);

        let (ev_tx, ev_rx) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let handle = eds::start(settings.core_config(), move |event| {
            let _ = ev_tx.send(event);
            ctx.request_repaint();
        })
        .expect("no se pudo iniciar el servicio de Quick Share");

        let tray = tray::spawn(tray_tx, cc.egui_ctx.clone(), settings.visible);
        let hide_on_start = start_hidden && tray.is_some();

        Self {
            handle,
            events: ev_rx,
            tray_rx,
            tray,
            draft: settings.clone(),
            settings,
            // Solo para desarrollo/capturas: abrir directo en una pestaña.
            tab: match std::env::var("EDS_START_TAB").as_deref() {
                Ok("activity") => Tab::Activity,
                Ok("settings") => Tab::Settings,
                _ => Tab::Send,
            },
            devices: BTreeMap::new(),
            transfers: Vec::new(),
            selected_files: Vec::new(),
            picked_files: None,
            picked_folder: None,
            discovering: false,
            port: None,
            notice: None,
            notified: HashSet::new(),
            quitting: false,
            window_visible: !hide_on_start,
            hide_on_start,
        }
    }

    fn set_window_visible(&mut self, ctx: &egui::Context, visible: bool) {
        self.window_visible = visible;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(visible));
        if visible {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn show_notice(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some((text.into(), error, Instant::now()));
    }

    fn handle_event(&mut self, ctx: &egui::Context, event: Event) {
        match event {
            Event::Listening { port } => self.port = Some(port),
            Event::DeviceFound(d) => {
                self.devices.insert(d.id.clone(), d);
            }
            Event::DeviceLost(id) => {
                self.devices.remove(&id);
            }
            Event::Transfer(t) => {
                if t.direction == Direction::Incoming {
                    if t.state == TransferState::AwaitingUser && self.notified.insert(t.id) {
                        notify::incoming(&t, self.handle.clone(), ctx.clone());
                    }
                    if t.state == TransferState::Done {
                        notify::received(&t, self.settings.download_dir.clone());
                    }
                }
                // Mientras no se sabe quién es ni hay nada que mostrar, no se lista.
                let hidden = t.direction == Direction::Incoming && t.items.is_empty() && !t.state.is_finished();
                match self.transfers.iter_mut().find(|x| x.id == t.id) {
                    Some(existing) => *existing = t,
                    None if !hidden || t.pin.is_some() => self.transfers.insert(0, t),
                    None => {}
                }
            }
            Event::Notice(text) => self.show_notice(text, false),
            Event::Error(text) => self.show_notice(text, true),
        }
    }

    fn apply_settings(&mut self) {
        let old = std::mem::replace(&mut self.settings, self.draft.clone());
        if let Err(e) = self.settings.save() {
            self.show_notice(format!("No se pudieron guardar los ajustes: {e}"), true);
        }
        if old.autostart != self.settings.autostart {
            if let Err(e) = autostart::sync(self.settings.autostart) {
                self.show_notice(format!("No se pudo configurar el arranque automático: {e}"), true);
            }
        }
        self.handle.send(Command::SetConfig(self.settings.core_config()));
        if let Some(tray) = &self.tray {
            let visible = self.settings.visible;
            tray.update(|t| t.visible = visible);
        }
    }

    fn run_action(&mut self, action: Action) {
        match action {
            Action::Respond(id, accept) => self.handle.send(Command::Respond { id, accept }),
            Action::Cancel(id) => self.handle.send(Command::Cancel(id)),
            Action::SendTo(device) => {
                let files = std::mem::take(&mut self.selected_files);
                self.handle.send(Command::Send { device, files });
                self.tab = Tab::Activity;
            }
            Action::RemoveFile(i) => {
                if i < self.selected_files.len() {
                    self.selected_files.remove(i);
                }
            }
            Action::ClearFiles => self.selected_files.clear(),
            Action::PickFiles => {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    if let Some(files) = rfd::FileDialog::new()
                        .set_title("Elige archivos para enviar")
                        .pick_files()
                    {
                        let _ = tx.send(files);
                    }
                });
                self.picked_files = Some(rx);
            }
            Action::PickFolder => {
                let (tx, rx) = mpsc::channel();
                let start = self.draft.download_dir.clone();
                std::thread::spawn(move || {
                    if let Some(dir) = rfd::FileDialog::new()
                        .set_title("Carpeta donde guardar lo recibido")
                        .set_directory(start)
                        .pick_folder()
                    {
                        let _ = tx.send(dir);
                    }
                });
                self.picked_folder = Some(rx);
            }
            Action::ClearFinished => self.transfers.retain(|t| !t.state.is_finished()),
            Action::ToggleVisible => {
                self.draft.visible = !self.settings.visible;
                let draft_visible = self.draft.visible;
                let mut s = self.settings.clone();
                s.visible = draft_visible;
                // Solo se aplica la visibilidad; otros cambios en Ajustes siguen pendientes.
                let pending = std::mem::replace(&mut self.draft, s);
                self.apply_settings();
                self.draft = Settings {
                    visible: draft_visible,
                    ..pending
                };
            }
            Action::SaveSettings => self.apply_settings(),
            Action::DiscardSettings => self.draft = self.settings.clone(),
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.hide_on_start {
            self.hide_on_start = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        while let Ok(ev) = self.events.try_recv() {
            self.handle_event(ctx, ev);
        }
        while let Ok(msg) = self.tray_rx.try_recv() {
            match msg {
                TrayMsg::Show => self.set_window_visible(ctx, true),
                TrayMsg::ToggleVisible => self.run_action(Action::ToggleVisible),
                TrayMsg::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        if let Some(rx) = &self.picked_files {
            if let Ok(files) = rx.try_recv() {
                self.selected_files.extend(files);
                self.picked_files = None;
            }
        }
        if let Some(rx) = &self.picked_folder {
            if let Ok(dir) = rx.try_recv() {
                self.draft.download_dir = dir;
                self.picked_folder = None;
            }
        }

        // Cerrar la ventana la manda a la bandeja (si está activado).
        if ctx.input(|i| i.viewport().close_requested())
            && !self.quitting
            && self.settings.minimize_to_tray
            && self.tray.is_some()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.set_window_visible(ctx, false);
        }

        // Solo se busca (y se emite la señal BLE) con la pestaña Enviar a la vista.
        let want = self.window_visible && self.tab == Tab::Send;
        if want != self.discovering {
            self.discovering = want;
            if want {
                self.devices.clear();
                self.handle.send(Command::StartDiscovery);
            } else {
                self.handle.send(Command::StopDiscovery);
            }
        }

        if self
            .notice
            .as_ref()
            .is_some_and(|(_, _, at)| at.elapsed() > Duration::from_secs(10))
        {
            self.notice = None;
        }
        let busy = self.transfers.iter().any(|t| t.state == TransferState::InProgress);
        if busy || self.notice.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let dropped: Vec<PathBuf> = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() {
            self.selected_files.extend(dropped);
            self.tab = Tab::Send;
        }

        let mut actions = Vec::new();

        egui::Panel::top("header")
            .frame(
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(16, 12))
                    .fill(ui.visuals().panel_fill),
            )
            .show(ui, |ui| self.header(ui, &mut actions));

        if let Some((text, error, _)) = self.notice.clone() {
            egui::Panel::bottom("notice")
                .frame(
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(16, 8))
                        .fill(ui.visuals().extreme_bg_color),
                )
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let color = if error { DANGER } else { WARN };
                        ui.label(RichText::new(if error { "⚠" } else { "ℹ" }).color(color));
                        ui.label(text);
                        if ui.small_button("✕").clicked() {
                            self.notice = None;
                        }
                    });
                });
        }

        egui::CentralPanel::default_margins().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(4.0);
                self.incoming_requests(ui, &mut actions);
                match self.tab {
                    Tab::Send => self.send_tab(ui, &mut actions),
                    Tab::Activity => self.activity_tab(ui, &mut actions),
                    Tab::Settings => self.settings_tab(ui, &mut actions),
                }
            });
        });

        for a in actions {
            self.run_action(a);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.handle.send(Command::Shutdown);
        if let Some(tray) = self.tray.take() {
            tray.shutdown().wait();
        }
        // Deja que el servicio despida el anuncio mDNS.
        std::thread::sleep(Duration::from_millis(250));
    }
}

// ---------------------------------------------------------------------------
// Secciones
// ---------------------------------------------------------------------------

impl App {
    fn header(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("⇄").size(26.0).color(ACCENT).strong());
            ui.vertical(|ui| {
                ui.label(RichText::new("ez-droid-share").size(18.0).strong());
                let port = self.port.map(|p| format!(" · puerto {p}")).unwrap_or_default();
                ui.label(
                    RichText::new(format!("Como «{}»{port}", self.settings.device_name))
                        .weak()
                        .small(),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (text, color, tip) = if self.settings.visible {
                    (
                        "● Visible",
                        ACCENT,
                        "Los dispositivos cercanos pueden enviarte archivos. Clic para ocultarte.",
                    )
                } else {
                    (
                        "○ Oculto",
                        ui.visuals().weak_text_color(),
                        "Nadie puede enviarte archivos. Clic para hacerte visible.",
                    )
                };
                let button = egui::Button::new(RichText::new(text).color(color).strong()).corner_radius(14.0);
                if ui.add(button).on_hover_text(tip).clicked() {
                    actions.push(Action::ToggleVisible);
                }
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let active = self.transfers.iter().filter(|t| !t.state.is_finished()).count();
            let activity = if active > 0 {
                format!("📥 Actividad ({active})")
            } else {
                "📥 Actividad".into()
            };
            for (tab, label) in [
                (Tab::Send, "📤 Enviar".to_string()),
                (Tab::Activity, activity),
                (Tab::Settings, "⚙ Ajustes".into()),
            ] {
                let selected = self.tab == tab;
                let text = RichText::new(label).size(15.0);
                let text = if selected { text.color(ACCENT).strong() } else { text };
                if ui
                    .add(egui::Button::selectable(selected, text).corner_radius(8.0))
                    .clicked()
                {
                    self.tab = tab;
                }
            }
        });
    }

    fn incoming_requests(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        for t in self.transfers.iter().filter(|t| t.state == TransferState::AwaitingUser) {
            card(ui, Some(ACCENT), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t.peer_type.icon()).size(28.0));
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!("{} quiere enviarte", t.peer_name))
                                .strong()
                                .size(16.0),
                        );
                        ui.label(
                            RichText::new(format!("{} · {}", items_summary(t), format_size(t.bytes_total))).weak(),
                        );
                    });
                });
                if let Some(pin) = &t.pin {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("PIN:");
                        ui.label(RichText::new(pin).monospace().size(20.0).strong().color(ACCENT));
                        ui.label(
                            RichText::new("(debe coincidir con el del otro dispositivo)")
                                .weak()
                                .small(),
                        );
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(primary_button("✔ Aceptar")).clicked() {
                        actions.push(Action::Respond(t.id, true));
                    }
                    if ui.button("✖ Rechazar").clicked() {
                        actions.push(Action::Respond(t.id, false));
                    }
                });
            });
        }
    }

    fn send_tab(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let hovering = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let stroke = if hovering {
            ACCENT
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        };
        egui::Frame::new()
            .stroke(egui::Stroke::new(if hovering { 2.0 } else { 1.0 }, stroke))
            .corner_radius(12.0)
            .inner_margin(Margin::same(18))
            .fill(if hovering {
                ACCENT.gamma_multiply(0.08)
            } else {
                ui.visuals().faint_bg_color
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("📁").size(30.0));
                    ui.label(RichText::new("Arrastra archivos aquí").size(16.0).strong());
                    ui.label(RichText::new("o").weak());
                    if ui.add(primary_button("Elegir archivos…")).clicked() {
                        actions.push(Action::PickFiles);
                    }
                });
            });

        if !self.selected_files.is_empty() {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let total: u64 = self
                    .selected_files
                    .iter()
                    .filter_map(|p| p.metadata().ok())
                    .map(|m| m.len())
                    .sum();
                ui.label(
                    RichText::new(format!(
                        "{} archivo(s) · {}",
                        self.selected_files.len(),
                        format_size(total)
                    ))
                    .strong(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Quitar todos").clicked() {
                        actions.push(Action::ClearFiles);
                    }
                });
            });
            for (i, path) in self.selected_files.iter().enumerate() {
                ui.horizontal(|ui| {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let size = path.metadata().map(|m| format_size(m.len())).unwrap_or_default();
                    ui.label(file_icon(&name));
                    ui.label(name).on_hover_text(path.display().to_string());
                    ui.label(RichText::new(size).weak());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("✕").on_hover_text("Quitar").clicked() {
                            actions.push(Action::RemoveFile(i));
                        }
                    });
                });
            }
        }

        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Dispositivos cercanos").size(16.0).strong());
            if self.discovering {
                ui.label(RichText::new(searching_dots(ui)).color(ACCENT).strong());
            }
        });
        ui.add_space(4.0);

        if self.devices.is_empty() {
            card(ui, None, |ui| {
                ui.label(RichText::new("Buscando…").strong());
                ui.label(
                    RichText::new(
                        "Los teléfonos Android cercanos aparecen aquí cuando ven la señal Bluetooth de esta PC. \
                         Si el tuyo no aparece, abre Quick Share en el teléfono y elige «Recibir», y revisa que \
                         esté en la misma red Wi-Fi.",
                    )
                    .weak(),
                );
            });
        }
        let can_send = !self.selected_files.is_empty();
        for device in self.devices.values() {
            card(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(device.device_type.icon()).size(26.0));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&device.name).strong().size(15.0));
                        ui.label(RichText::new(device.device_type.label()).weak().small());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let button = ui
                            .add_enabled(can_send, primary_button("Enviar ➜"))
                            .on_disabled_hover_text("Primero elige qué archivos enviar");
                        if button.clicked() {
                            actions.push(Action::SendTo(device.clone()));
                        }
                    });
                });
            });
        }
    }

    fn activity_tab(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if self.transfers.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("📭").size(36.0));
                ui.label(RichText::new("Aún no hay transferencias").weak());
            });
            return;
        }
        if self.transfers.iter().any(|t| t.state.is_finished()) {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if ui.small_button("🗑 Limpiar terminadas").clicked() {
                    actions.push(Action::ClearFinished);
                }
            });
        }
        let download_dir = self.settings.download_dir.clone();
        for t in self.transfers.iter().filter(|t| t.state != TransferState::AwaitingUser) {
            card(ui, None, |ui| transfer_card(ui, t, &download_dir, actions));
        }
    }

    fn settings_tab(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let d = &mut self.draft;

        section(ui, "Dispositivo");
        egui::Grid::new("device")
            .num_columns(2)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                ui.label("Nombre visible");
                ui.add(egui::TextEdit::singleline(&mut d.device_name).desired_width(220.0));
                ui.end_row();

                ui.label("Visible para otros");
                ui.checkbox(&mut d.visible, "Dejar que me envíen archivos");
                ui.end_row();
            });

        section(ui, "Recepción");
        egui::Grid::new("recv")
            .num_columns(2)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                ui.label("Guardar en");
                ui.vertical(|ui| {
                    ui.label(RichText::new(pretty_path(&d.download_dir)).monospace());
                    ui.horizontal(|ui| {
                        if ui.button("Cambiar…").clicked() {
                            actions.push(Action::PickFolder);
                        }
                        let default_dir = crate::settings::default_download_dir();
                        if d.download_dir != default_dir && ui.button("Usar Descargas").clicked() {
                            d.download_dir = default_dir;
                        }
                    });
                });
                ui.end_row();
            });

        section(ui, "Conexión");
        egui::Grid::new("net")
            .num_columns(2)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                ui.label("Compartir por");
                ui.vertical(|ui| {
                    ui.radio_value(&mut d.medium, Medium::Wifi, "Wi-Fi (misma red)");
                    ui.add_enabled(
                        false,
                        egui::RadioButton::new(d.medium == Medium::Bluetooth, "Solo Bluetooth (próximamente)"),
                    )
                    .on_disabled_hover_text(
                        "La transferencia por Bluetooth usa una parte del protocolo de Google que aún no está \
                         documentada. Por ahora el Bluetooth solo se usa para avisar a los teléfonos cercanos.",
                    );
                });
                ui.end_row();

                ui.label("Puerto");
                ui.vertical(|ui| {
                    ui.add(egui::DragValue::new(&mut d.port).range(1024..=65535).speed(1));
                    ui.label(
                        RichText::new(format!("Si usas firewall, ábrelo: sudo ufw allow {}/tcp", d.port))
                            .weak()
                            .small(),
                    );
                });
                ui.end_row();
            });

        section(ui, "Sistema");
        ui.checkbox(&mut d.autostart, "Abrir al iniciar sesión (en segundo plano)");
        ui.checkbox(&mut d.minimize_to_tray, "Al cerrar la ventana, minimizar a la bandeja");
        if self.tray.is_none() {
            ui.label(
                RichText::new("La bandeja del sistema no está disponible en este escritorio.")
                    .color(WARN)
                    .small(),
            );
        }

        ui.add_space(16.0);
        let dirty = self.draft != self.settings;
        ui.horizontal(|ui| {
            if ui.add_enabled(dirty, primary_button("Guardar cambios")).clicked() {
                actions.push(Action::SaveSettings);
            }
            if ui.add_enabled(dirty, egui::Button::new("Descartar")).clicked() {
                actions.push(Action::DiscardSettings);
            }
        });
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!("ez-droid-share {}", env!("CARGO_PKG_VERSION")))
                .weak()
                .small(),
        );
    }
}

fn transfer_card(ui: &mut Ui, t: &Transfer, download_dir: &std::path::Path, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let (arrow, verb) = match t.direction {
            Direction::Incoming => ("⬇", "De"),
            Direction::Outgoing => ("⬆", "Para"),
        };
        ui.label(RichText::new(arrow).size(22.0).color(ACCENT));
        ui.vertical(|ui| {
            ui.label(RichText::new(format!("{verb} {}", t.peer_name)).strong());
            ui.label(
                RichText::new(format!("{} · {}", items_summary(t), format_size(t.bytes_total)))
                    .weak()
                    .small(),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (text, color) = state_label(&t.state);
            ui.label(RichText::new(text).color(color).strong());
        });
    });

    match &t.state {
        TransferState::InProgress => {
            let frac = if t.bytes_total > 0 {
                t.bytes_done as f32 / t.bytes_total as f32
            } else {
                0.0
            };
            ui.add(egui::ProgressBar::new(frac).fill(ACCENT_DARK).show_percentage());
            ui.label(
                RichText::new(format!(
                    "{} de {}",
                    format_size(t.bytes_done),
                    format_size(t.bytes_total)
                ))
                .weak()
                .small(),
            );
        }
        TransferState::AwaitingPeer => {
            ui.label(format!(
                "Esperando a que acepten en el otro dispositivo{}",
                searching_dots(ui)
            ));
        }
        TransferState::Failed(msg) => {
            ui.label(RichText::new(msg).color(DANGER).small());
        }
        _ => {}
    }

    if let Some(pin) = &t.pin {
        if !t.state.is_finished() {
            ui.label(RichText::new(format!("PIN {pin}")).monospace().weak());
        }
    }

    for text in &t.texts {
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(ui.visuals().extreme_bg_color)
            .corner_radius(6.0)
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                if !text.title.is_empty() {
                    ui.label(RichText::new(&text.title).weak().small());
                }
                ui.add(egui::Label::new(&text.text).selectable(true).wrap());
                ui.horizontal(|ui| {
                    if ui.small_button("📋 Copiar").clicked() {
                        ui.ctx().copy_text(text.text.clone());
                    }
                    if text.is_url && ui.small_button("🌐 Abrir").clicked() {
                        let _ = open::that_detached(&text.text);
                    }
                });
            });
    }

    ui.horizontal(|ui| {
        if !t.state.is_finished() && ui.small_button("Cancelar").clicked() {
            actions.push(Action::Cancel(t.id));
        }
        if t.state == TransferState::Done && t.direction == Direction::Incoming && !t.saved_paths.is_empty() {
            if ui.small_button("📂 Abrir carpeta").clicked() {
                let _ = open::that_detached(download_dir);
            }
            if let [only] = t.saved_paths.as_slice() {
                if ui.small_button("Abrir archivo").clicked() {
                    let _ = open::that_detached(only);
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Utilidades de UI
// ---------------------------------------------------------------------------

/// Puntos animados baratos: redibuja 3 veces por segundo en vez de a 60+ FPS
/// como `ui.spinner()`.
fn searching_dots(ui: &Ui) -> &'static str {
    ui.ctx().request_repaint_after(Duration::from_millis(350));
    let t = ui.input(|i| i.time);
    ["·", "··", "···"][((t / 0.35) as usize) % 3]
}

fn setup_style(ctx: &egui::Context) {
    ctx.global_style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.visuals.selection.bg_fill = ACCENT_DARK;
        style.visuals.hyperlink_color = ACCENT;
    });
}

fn card(ui: &mut Ui, highlight: Option<Color32>, add: impl FnOnce(&mut Ui)) {
    let stroke = match highlight {
        Some(c) => egui::Stroke::new(1.5, c),
        None => ui.visuals().widgets.noninteractive.bg_stroke,
    };
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(stroke)
        .corner_radius(12.0)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(8.0);
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).size(15.0).strong().color(ACCENT));
    ui.separator();
}

fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong())
        .fill(ACCENT_DARK)
        .corner_radius(8.0)
}

fn state_label(state: &TransferState) -> (&'static str, Color32) {
    match state {
        TransferState::Connecting => ("Conectando…", WARN),
        TransferState::AwaitingUser => ("Esperando respuesta", WARN),
        TransferState::AwaitingPeer => ("Esperando", WARN),
        TransferState::InProgress => ("Transfiriendo", ACCENT),
        TransferState::Done => ("✔ Completado", ACCENT),
        TransferState::Rejected => ("Rechazado", DANGER),
        TransferState::Cancelled => ("Cancelado", Color32::GRAY),
        TransferState::Failed(_) => ("Error", DANGER),
    }
}

fn items_summary(t: &Transfer) -> String {
    match t.items.as_slice() {
        [] => "…".into(),
        [one] => one.name.clone(),
        [first, rest @ ..] => format!("{} y {} más", first.name, rest.len()),
    }
}

fn file_icon(name: &str) -> &'static str {
    let mime = eds_mime(name);
    match mime.split('/').next().unwrap_or_default() {
        "image" => "🖼",
        "video" => "🎞",
        "audio" => "🎵",
        _ if name.ends_with(".pdf") => "📕",
        _ if name.ends_with(".zip") || name.ends_with(".tar.gz") || name.ends_with(".7z") => "🗜",
        _ => "📄",
    }
}

fn eds_mime(name: &str) -> String {
    let lower = name.to_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or_default();
    match ext {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "bmp" | "svg" => "image/x",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "video/x",
        "mp3" | "ogg" | "flac" | "wav" | "m4a" | "opus" => "audio/x",
        _ => "application/x",
    }
    .into()
}

/// Muestra la carpeta personal como `~`.
pub fn pretty_path(path: &std::path::Path) -> String {
    if let Some(home) = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()) {
        if let Ok(rest) = path.strip_prefix(&home) {
            return if rest.as_os_str().is_empty() {
                "~".into()
            } else {
                format!("~/{}", rest.display())
            };
        }
    }
    path.display().to_string()
}

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

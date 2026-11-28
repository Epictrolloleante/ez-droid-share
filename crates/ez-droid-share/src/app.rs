//! Main window.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use egui::{Align, Color32, Layout, Margin, RichText, Ui};
use ez_droid_share_core::{
    self as eds, Command, DeviceType, Direction, Event, FailReason, Handle, ItemKind, Notice, RemoteDevice, Transfer,
    TransferItem, TransferState,
};

use crate::i18n::{fill, Lang, Strings};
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

/// Actions collected while drawing and applied afterwards
/// (avoids fighting the borrow checker inside egui closures).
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
    lang: Lang,
    tab: Tab,
    devices: BTreeMap<String, RemoteDevice>,
    /// Newest first.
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
    ctx: Option<egui::Context>,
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
        let lang = settings.lang();
        load_cjk_font(&cc.egui_ctx, lang);

        let (ev_tx, ev_rx) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let handle = eds::start(settings.core_config(), move |event| {
            let _ = ev_tx.send(event);
            ctx.request_repaint();
        })
        .expect("couldn't start the Quick Share service");

        let tray = tray::spawn(tray_tx, cc.egui_ctx.clone(), settings.visible, lang.strings());
        let hide_on_start = start_hidden && tray.is_some();

        Self {
            handle,
            events: ev_rx,
            tray_rx,
            tray,
            draft: settings.clone(),
            settings,
            lang,
            // Development/screenshots only: open directly on a tab.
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
            ctx: Some(cc.egui_ctx.clone()),
        }
    }

    fn s(&self) -> &'static Strings {
        self.lang.strings()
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
        let s = self.s();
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
                        notify::incoming(&t, s, self.handle.clone(), ctx.clone());
                    }
                    if t.state == TransferState::Done {
                        notify::received(&t, s, self.settings.download_dir.clone());
                    }
                }
                // Don't list an incoming connection until we know what it is.
                let hidden = t.direction == Direction::Incoming && t.items.is_empty() && !t.state.is_finished();
                match self.transfers.iter_mut().find(|x| x.id == t.id) {
                    Some(existing) => *existing = t,
                    None if !hidden || t.pin.is_some() => self.transfers.insert(0, t),
                    None => {}
                }
            }
            Event::Notice(notice) => {
                let text = match &notice {
                    Notice::PortUnavailable { requested, error } => {
                        fill(s.n_port, &[("port", &requested.to_string()), ("error", error)])
                    }
                    Notice::BluetoothUnavailable(e) => fill(s.n_bluetooth, &[("error", e)]),
                    Notice::AdvertiseFailed(e) => fill(s.n_advertise, &[("error", e)]),
                    Notice::Fatal(e) => fill(s.n_fatal, &[("error", e)]),
                };
                self.show_notice(text, notice.is_error());
            }
        }
    }

    fn apply_settings(&mut self) {
        let old = std::mem::replace(&mut self.settings, self.draft.clone());
        let lang_changed = self.lang != self.settings.lang();
        self.lang = self.settings.lang();
        let s = self.s();
        if let Err(e) = self.settings.save() {
            self.show_notice(fill(s.n_save_failed, &[("error", &e.to_string())]), true);
        }
        if old.autostart != self.settings.autostart {
            if let Err(e) = autostart::sync(self.settings.autostart) {
                self.show_notice(fill(s.n_autostart_failed, &[("error", &e.to_string())]), true);
            }
        }
        self.handle.send(Command::SetConfig(self.settings.core_config()));
        if lang_changed {
            if let Some(ctx) = &self.ctx {
                load_cjk_font(ctx, self.lang);
            }
        }
        if let Some(tray) = &self.tray {
            let visible = self.settings.visible;
            tray.update(|t| {
                t.visible = visible;
                t.strings = s;
            });
        }
    }

    fn run_action(&mut self, action: Action) {
        let s = self.s();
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
                    if let Some(files) = rfd::FileDialog::new().set_title(s.dlg_pick_files).pick_files() {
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
                        .set_title(s.dlg_pick_folder)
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
                let visible = !self.settings.visible;
                // Only the visibility is applied; other pending edits in Settings stay pending.
                let pending = std::mem::replace(
                    &mut self.draft,
                    Settings {
                        visible,
                        ..self.settings.clone()
                    },
                );
                self.apply_settings();
                self.draft = Settings { visible, ..pending };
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

        // Closing the window sends it to the tray (if enabled).
        if ctx.input(|i| i.viewport().close_requested())
            && !self.quitting
            && self.settings.minimize_to_tray
            && self.tray.is_some()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.set_window_visible(ctx, false);
        }

        // Only search (and send the BLE wake-up signal) while the Send tab is visible.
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
        // Give the service time to send the mDNS goodbye.
        std::thread::sleep(Duration::from_millis(250));
    }
}

// ---------------------------------------------------------------------------
// Sections
// ---------------------------------------------------------------------------

impl App {
    fn header(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let s = self.s();
        ui.horizontal(|ui| {
            ui.label(RichText::new("⇄").size(26.0).color(ACCENT).strong());
            ui.vertical(|ui| {
                ui.label(RichText::new("ez-droid-share").size(18.0).strong());
                let port = self
                    .port
                    .map(|p| fill(s.header_port, &[("port", &p.to_string())]))
                    .unwrap_or_default();
                let me = fill(s.header_as, &[("name", &self.settings.device_name)]);
                ui.label(RichText::new(format!("{me}{port}")).weak().small());
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (text, color, tip) = if self.settings.visible {
                    (s.badge_visible, ACCENT, s.tip_visible)
                } else {
                    (s.badge_hidden, ui.visuals().weak_text_color(), s.tip_hidden)
                };
                let button = egui::Button::new(RichText::new(text).color(color).strong()).corner_radius(14.0);
                if ui.add(button).on_hover_text(tip).clicked() {
                    actions.push(Action::ToggleVisible);
                }
            });
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let active = self.transfers.iter().filter(|t| !t.state.is_finished()).count();
            let activity = if active > 0 {
                format!("{} ({active})", s.tab_activity)
            } else {
                s.tab_activity.to_string()
            };
            for (tab, label) in [
                (Tab::Send, s.tab_send.to_string()),
                (Tab::Activity, activity),
                (Tab::Settings, s.tab_settings.to_string()),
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
        let s = self.s();
        for t in self.transfers.iter().filter(|t| t.state == TransferState::AwaitingUser) {
            card(ui, Some(ACCENT), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t.peer_type.icon()).size(28.0));
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(fill(s.wants_to_send, &[("name", &t.peer_name)]))
                                .strong()
                                .size(16.0),
                        );
                        ui.label(
                            RichText::new(format!("{} · {}", items_summary(t, s), format_size(t.bytes_total))).weak(),
                        );
                    });
                });
                if let Some(pin) = &t.pin {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(s.pin_label);
                        ui.label(RichText::new(pin).monospace().size(20.0).strong().color(ACCENT));
                        ui.label(RichText::new(s.pin_hint).weak().small());
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(primary_button(s.accept)).clicked() {
                        actions.push(Action::Respond(t.id, true));
                    }
                    if ui.button(s.decline).clicked() {
                        actions.push(Action::Respond(t.id, false));
                    }
                });
            });
        }
    }

    fn send_tab(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let s = self.s();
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
                    ui.label(RichText::new(s.drop_here).size(16.0).strong());
                    ui.label(RichText::new(s.or).weak());
                    if ui.add(primary_button(s.choose_files)).clicked() {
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
                let summary = fill(
                    s.files_selected,
                    &[
                        ("n", &self.selected_files.len().to_string()),
                        ("size", &format_size(total)),
                    ],
                );
                ui.label(RichText::new(summary).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button(s.remove_all).clicked() {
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
                        if ui.small_button("✕").on_hover_text(s.remove).clicked() {
                            actions.push(Action::RemoveFile(i));
                        }
                    });
                });
            }
        }

        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(s.nearby_devices).size(16.0).strong());
            if self.discovering {
                ui.label(RichText::new(searching_dots(ui)).color(ACCENT).strong());
            }
        });
        ui.add_space(4.0);

        if self.devices.is_empty() {
            card(ui, None, |ui| {
                ui.label(RichText::new(s.searching).strong());
                ui.label(RichText::new(s.searching_hint).weak());
            });
        }
        let can_send = !self.selected_files.is_empty();
        for device in self.devices.values() {
            card(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(device.device_type.icon()).size(26.0));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&device.name).strong().size(15.0));
                        ui.label(RichText::new(device_label(device.device_type, s)).weak().small());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let button = ui
                            .add_enabled(can_send, primary_button(s.send_button))
                            .on_disabled_hover_text(s.choose_files_first);
                        if button.clicked() {
                            actions.push(Action::SendTo(device.clone()));
                        }
                    });
                });
            });
        }
    }

    fn activity_tab(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let s = self.s();
        if self.transfers.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("📭").size(36.0));
                ui.label(RichText::new(s.no_transfers).weak());
            });
            return;
        }
        if self.transfers.iter().any(|t| t.state.is_finished()) {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if ui.small_button(s.clear_finished).clicked() {
                    actions.push(Action::ClearFinished);
                }
            });
        }
        let download_dir = self.settings.download_dir.clone();
        for t in self.transfers.iter().filter(|t| t.state != TransferState::AwaitingUser) {
            card(ui, None, |ui| transfer_card(ui, t, s, &download_dir, actions));
        }
    }

    fn settings_tab(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let s = self.s();
        let has_tray = self.tray.is_some();
        let d = &mut self.draft;

        section(ui, s.sec_device);
        egui::Grid::new("device")
            .num_columns(2)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                ui.label(s.device_name);
                ui.add(egui::TextEdit::singleline(&mut d.device_name).desired_width(220.0));
                ui.end_row();

                ui.label(s.visible_to_others);
                ui.checkbox(&mut d.visible, s.visible_checkbox);
                ui.end_row();

                // 🌐 + the English word, so the setting is recognizable in any language.
                let label = if s.language == "Language" {
                    "🌐 Language".to_string()
                } else {
                    format!("🌐 {} · Language", s.language)
                };
                ui.label(label);
                let detected = Lang::detect();
                let auto = fill(s.language_auto, &[("lang", &detected.picker_name())]);
                // Languages whose word for "automatic" doesn't start with "Auto" get a hint.
                let auto = if auto.starts_with("Auto") {
                    auto
                } else {
                    format!("{auto} · Auto")
                };
                let current = match Lang::from_code(&d.language) {
                    Some(l) if d.language != "auto" => l.picker_name(),
                    _ => auto.clone(),
                };
                egui::ComboBox::from_id_salt("language")
                    .selected_text(current)
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut d.language, "auto".to_string(), auto);
                        for lang in Lang::ALL {
                            ui.selectable_value(&mut d.language, lang.code().to_string(), lang.picker_name());
                        }
                    });
                ui.end_row();
            });

        section(ui, s.sec_receiving);
        egui::Grid::new("recv")
            .num_columns(2)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                ui.label(s.save_to);
                ui.vertical(|ui| {
                    ui.label(RichText::new(pretty_path(&d.download_dir)).monospace());
                    ui.horizontal(|ui| {
                        if ui.button(s.change).clicked() {
                            actions.push(Action::PickFolder);
                        }
                        let default_dir = crate::settings::default_download_dir();
                        if d.download_dir != default_dir && ui.button(s.use_downloads).clicked() {
                            d.download_dir = default_dir;
                        }
                    });
                });
                ui.end_row();
            });

        section(ui, s.sec_connection);
        egui::Grid::new("net")
            .num_columns(2)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                ui.label(s.share_via);
                ui.vertical(|ui| {
                    ui.radio_value(&mut d.medium, Medium::Wifi, s.wifi_option);
                    ui.add_enabled(
                        false,
                        egui::RadioButton::new(d.medium == Medium::Bluetooth, s.bt_option),
                    )
                    .on_disabled_hover_text(s.bt_tip);
                });
                ui.end_row();

                ui.label(s.port);
                ui.vertical(|ui| {
                    ui.add(egui::DragValue::new(&mut d.port).range(1024..=65535).speed(1));
                    ui.label(
                        RichText::new(fill(s.firewall_hint, &[("port", &d.port.to_string())]))
                            .weak()
                            .small(),
                    );
                });
                ui.end_row();
            });

        section(ui, s.sec_system);
        ui.checkbox(&mut d.autostart, s.autostart);
        ui.checkbox(&mut d.minimize_to_tray, s.minimize_tray);
        if !has_tray {
            ui.label(RichText::new(s.tray_unavailable).color(WARN).small());
        }

        ui.add_space(16.0);
        let dirty = self.draft != self.settings;
        ui.horizontal(|ui| {
            if ui.add_enabled(dirty, primary_button(s.save_changes)).clicked() {
                actions.push(Action::SaveSettings);
            }
            if ui.add_enabled(dirty, egui::Button::new(s.discard)).clicked() {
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

fn transfer_card(
    ui: &mut Ui,
    t: &Transfer,
    s: &'static Strings,
    download_dir: &std::path::Path,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        let (arrow, title) = match t.direction {
            Direction::Incoming => ("⬇", fill(s.from_peer, &[("name", &t.peer_name)])),
            Direction::Outgoing => ("⬆", fill(s.to_peer, &[("name", &t.peer_name)])),
        };
        ui.label(RichText::new(arrow).size(22.0).color(ACCENT));
        ui.vertical(|ui| {
            ui.label(RichText::new(title).strong());
            ui.label(
                RichText::new(format!("{} · {}", items_summary(t, s), format_size(t.bytes_total)))
                    .weak()
                    .small(),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (text, color) = state_label(&t.state, s);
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
            let progress = fill(
                s.progress,
                &[
                    ("done", &format_size(t.bytes_done)),
                    ("total", &format_size(t.bytes_total)),
                ],
            );
            ui.label(RichText::new(progress).weak().small());
        }
        TransferState::AwaitingPeer => {
            ui.label(format!("{}{}", s.waiting_peer, searching_dots(ui)));
        }
        TransferState::Failed(reason) => {
            ui.label(RichText::new(fail_text(reason, s)).color(DANGER).small());
        }
        _ => {}
    }

    if let Some(pin) = &t.pin {
        if !t.state.is_finished() {
            ui.label(RichText::new(fill(s.pin_value, &[("pin", pin)])).monospace().weak());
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
                    if ui.small_button(s.copy).clicked() {
                        ui.ctx().copy_text(text.text.clone());
                    }
                    if text.is_url && ui.small_button(s.open_link).clicked() {
                        let _ = open::that_detached(&text.text);
                    }
                });
            });
    }

    ui.horizontal(|ui| {
        if !t.state.is_finished() && ui.small_button(s.cancel).clicked() {
            actions.push(Action::Cancel(t.id));
        }
        if t.state == TransferState::Done && t.direction == Direction::Incoming && !t.saved_paths.is_empty() {
            if ui.small_button(s.open_folder).clicked() {
                let _ = open::that_detached(download_dir);
            }
            if let [only] = t.saved_paths.as_slice() {
                if ui.small_button(s.open_file).clicked() {
                    let _ = open::that_detached(only);
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

/// Cheap animated dots: repaints 3 times per second instead of at 60+ FPS
/// like `ui.spinner()`.
fn searching_dots(ui: &Ui) -> &'static str {
    ui.ctx().request_repaint_after(Duration::from_millis(350));
    let t = ui.input(|i| i.time);
    ["·", "··", "···"][((t / 0.35) as usize) % 3]
}

/// egui's on-demand system font fallback draws its glyphs without the text
/// color (headings and badges turn white). For Chinese and Japanese we load the
/// matching CJK font up front through fontconfig, so colors work as usual.
fn load_cjk_font(ctx: &egui::Context, lang: Lang) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    let pattern = match lang {
        Lang::Zh => "Noto Sans CJK SC:lang=zh-cn",
        Lang::Ja => "Noto Sans CJK JP:lang=ja",
        _ => return,
    };
    let Ok(out) = std::process::Command::new("fc-match")
        .args(["-f", "%{file}\n%{index}", pattern])
        .output()
    else {
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let (Some(path), Some(index)) = (lines.next(), lines.next()) else {
        return;
    };
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let mut data = egui::FontData::from_owned(bytes);
    data.index = index.trim().parse().unwrap_or(0);
    let families = [egui::FontFamily::Proportional, egui::FontFamily::Monospace]
        .into_iter()
        .map(|family| InsertFontFamily {
            family,
            priority: FontPriority::Lowest,
        })
        .collect();
    ctx.add_font(FontInsert {
        name: format!("cjk-{}", lang.code()),
        data,
        families,
    });
    tracing::info!(font = path, "loaded CJK font");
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

fn state_label(state: &TransferState, s: &'static Strings) -> (&'static str, Color32) {
    match state {
        TransferState::Connecting => (s.st_connecting, WARN),
        TransferState::AwaitingUser => (s.st_awaiting_user, WARN),
        TransferState::AwaitingPeer => (s.st_awaiting_peer, WARN),
        TransferState::InProgress => (s.st_in_progress, ACCENT),
        TransferState::Done => (s.st_done, ACCENT),
        TransferState::Rejected => (s.st_rejected, DANGER),
        TransferState::Cancelled => (s.st_cancelled, Color32::GRAY),
        TransferState::Failed(_) => (s.st_failed, DANGER),
    }
}

fn fail_text(reason: &FailReason, s: &Strings) -> String {
    match reason {
        FailReason::Timeout => s.fail_timeout.into(),
        FailReason::NotEnoughSpace => s.fail_no_space.into(),
        FailReason::Unsupported => s.fail_unsupported.into(),
        FailReason::PeerClosed => s.fail_peer_closed.into(),
        FailReason::Network(details) => format!("{}: {details}", s.fail_network),
        FailReason::Other(details) => format!("{}: {details}", s.fail_other),
    }
}

pub fn device_label(t: DeviceType, s: &Strings) -> &'static str {
    match t {
        DeviceType::Unknown => s.dev_unknown,
        DeviceType::Phone => s.dev_phone,
        DeviceType::Tablet => s.dev_tablet,
        DeviceType::Laptop => s.dev_laptop,
        DeviceType::Car => s.dev_car,
        DeviceType::Foldable => s.dev_foldable,
        DeviceType::Xr => s.dev_xr,
    }
}

/// File name, or the translated kind for shared text.
pub fn item_label(item: &TransferItem, s: &Strings) -> String {
    match item.kind {
        ItemKind::File => item.name.clone(),
        ItemKind::Text => s.kind_text.into(),
        ItemKind::Link => s.kind_link.into(),
        ItemKind::PhoneNumber => s.kind_phone.into(),
        ItemKind::Address => s.kind_address.into(),
    }
}

fn items_summary(t: &Transfer, s: &Strings) -> String {
    match t.items.as_slice() {
        [] => "…".into(),
        [one] => item_label(one, s),
        [first, rest @ ..] => fill(
            s.and_more,
            &[("first", &item_label(first, s)), ("n", &rest.len().to_string())],
        ),
    }
}

fn file_icon(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or_default();
    match ext {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "bmp" | "svg" => "🖼",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "🎞",
        "mp3" | "ogg" | "flac" | "wav" | "m4a" | "opus" => "🎵",
        "pdf" => "📕",
        "zip" | "gz" | "7z" | "rar" | "xz" => "🗜",
        _ => "📄",
    }
}

/// Shows the home folder as `~`.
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

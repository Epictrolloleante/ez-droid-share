//! System tray icon (StatusNotifierItem: KDE's standard, also supported by
//! GNOME with AppIndicator, XFCE, Cinnamon and others).

use std::sync::mpsc::Sender;

use ksni::blocking::TrayMethods;

use crate::i18n::Strings;

#[derive(Debug, Clone, Copy)]
pub enum TrayMsg {
    Show,
    ToggleVisible,
    Quit,
}

pub struct Tray {
    tx: Sender<TrayMsg>,
    ctx: egui::Context,
    pub visible: bool,
    pub strings: &'static Strings,
}

impl Tray {
    fn send(&self, msg: TrayMsg) {
        let _ = self.tx.send(msg);
        // Wakes eframe up even while the window is hidden (runs `App::logic`).
        self.ctx.request_repaint();
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "ez-droid-share".into()
    }

    fn title(&self) -> String {
        "ez-droid-share".into()
    }

    fn icon_name(&self) -> String {
        "ez-droid-share".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        // Fallback in case the icon theme doesn't have "ez-droid-share" installed.
        static PNG: &[u8] = include_bytes!("../../../assets/ez-droid-share.png");
        match eframe::icon_data::from_png_bytes(PNG) {
            Ok(icon) => {
                // ksni expects ARGB32 in network byte order.
                let data = icon
                    .rgba
                    .chunks_exact(4)
                    .flat_map(|p| [p[3], p[0], p[1], p[2]])
                    .collect();
                vec![ksni::Icon {
                    width: icon.width as i32,
                    height: icon.height as i32,
                    data,
                }]
            }
            Err(_) => vec![],
        }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "ez-droid-share".into(),
            description: if self.visible {
                self.strings.tray_tip_visible
            } else {
                self.strings.tray_tip_hidden
            }
            .into(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayMsg::Show);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        vec![
            StandardItem {
                label: self.strings.tray_open.into(),
                icon_name: "window-new".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayMsg::Show)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: self.strings.tray_visible.into(),
                checked: self.visible,
                activate: Box::new(|t: &mut Self| t.send(TrayMsg::ToggleVisible)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: self.strings.tray_quit.into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayMsg::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub fn spawn(
    tx: Sender<TrayMsg>,
    ctx: egui::Context,
    visible: bool,
    strings: &'static Strings,
) -> Option<ksni::blocking::Handle<Tray>> {
    match (Tray {
        tx,
        ctx,
        visible,
        strings,
    })
    .spawn()
    {
        Ok(handle) => Some(handle),
        Err(e) => {
            tracing::warn!("couldn't create the tray icon: {e}");
            None
        }
    }
}

//! Ícono en la bandeja del sistema (StatusNotifierItem, el estándar de KDE
//! que también soportan GNOME con AppIndicator, XFCE, etc.).

use std::sync::mpsc::Sender;

use ksni::blocking::TrayMethods;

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
}

impl Tray {
    fn send(&self, msg: TrayMsg) {
        let _ = self.tx.send(msg);
        // Despierta a eframe aunque la ventana esté oculta (llama a `App::logic`).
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
        // Respaldo por si el tema de íconos no tiene "ez-droid-share" instalado.
        static PNG: &[u8] = include_bytes!("../../../assets/ez-droid-share.png");
        match eframe::icon_data::from_png_bytes(PNG) {
            Ok(icon) => {
                // ksni espera ARGB32 en orden de red.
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
                "Visible para dispositivos cercanos"
            } else {
                "Oculto"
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
                label: "Abrir".into(),
                icon_name: "window-new".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayMsg::Show)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Visible para otros".into(),
                checked: self.visible,
                activate: Box::new(|t: &mut Self| t.send(TrayMsg::ToggleVisible)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Salir".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| t.send(TrayMsg::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub fn spawn(tx: Sender<TrayMsg>, ctx: egui::Context, visible: bool) -> Option<ksni::blocking::Handle<Tray>> {
    match (Tray { tx, ctx, visible }).spawn() {
        Ok(handle) => Some(handle),
        Err(e) => {
            tracing::warn!("no se pudo crear el ícono de la bandeja: {e}");
            None
        }
    }
}

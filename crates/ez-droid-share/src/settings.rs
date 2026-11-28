//! Ajustes de la app, guardados en `~/.config/ez-droid-share/config.toml`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Medio por el que se transfieren los archivos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Medium {
    /// Red local (Wi-Fi o cable). El teléfono y la PC deben estar en la misma red.
    #[default]
    Wifi,
    /// Bluetooth clásico. Aún no implementado: el protocolo de Google para este
    /// medio no está documentado públicamente.
    Bluetooth,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub device_name: String,
    pub download_dir: PathBuf,
    /// Puerto TCP fijo para recibir (hay que abrirlo en el firewall).
    pub port: u16,
    pub visible: bool,
    pub medium: Medium,
    /// Abrir la app (oculta en la bandeja) al iniciar sesión.
    pub autostart: bool,
    /// Al cerrar la ventana, ocultarla en la bandeja en lugar de salir.
    pub minimize_to_tray: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            device_name: default_device_name(),
            download_dir: default_download_dir(),
            port: 9310,
            visible: true,
            medium: Medium::Wifi,
            autostart: true,
            minimize_to_tray: true,
        }
    }
}

pub fn default_device_name() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Mi PC Linux".into())
}

/// La carpeta de Descargas del usuario (respeta `XDG_DOWNLOAD_DIR`).
pub fn default_download_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|d| d.download_dir().map(PathBuf::from))
        .or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "ez-droid-share").map(|d| d.config_dir().join("config.toml"))
}

impl Settings {
    /// Carga los ajustes. Devuelve también si es la primera vez que se abre.
    pub fn load() -> (Self, bool) {
        let Some(path) = config_path() else {
            return (Self::default(), true);
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str(&text) {
                Ok(s) => (s, false),
                Err(e) => {
                    tracing::warn!("config.toml inválido ({e}); se usan valores por defecto");
                    (Self::default(), false)
                }
            },
            Err(_) => (Self::default(), true),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = config_path() else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    pub fn core_config(&self) -> ez_droid_share_core::Config {
        ez_droid_share_core::Config {
            device_name: self.device_name.clone(),
            device_type: ez_droid_share_core::DeviceType::Laptop,
            download_dir: self.download_dir.clone(),
            port: self.port,
            visible: self.visible,
        }
    }
}

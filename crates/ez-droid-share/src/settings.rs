//! App settings, stored in `~/.config/ez-droid-share/config.toml`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// How files are transferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Medium {
    /// Local network (Wi-Fi or cable). Phone and PC must be on the same network.
    #[default]
    Wifi,
    /// Classic Bluetooth. Not implemented yet: Google's protocol for this
    /// medium isn't publicly documented.
    Bluetooth,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub device_name: String,
    pub download_dir: PathBuf,
    /// Fixed TCP port for receiving (must be open in the firewall).
    pub port: u16,
    pub visible: bool,
    pub medium: Medium,
    /// Start the app (hidden in the tray) at login.
    pub autostart: bool,
    /// Closing the window hides it in the tray instead of quitting.
    pub minimize_to_tray: bool,
    /// UI language code (`en`, `es`, …) or `auto` to follow the system.
    pub language: String,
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
            language: "auto".into(),
        }
    }
}

pub fn default_device_name() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Linux PC".into())
}

/// The user's Downloads folder (honors `XDG_DOWNLOAD_DIR`).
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
    /// Loads the settings. Also returns whether this is the first run.
    pub fn load() -> (Self, bool) {
        let Some(path) = config_path() else {
            return (Self::default(), true);
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str(&text) {
                Ok(s) => (s, false),
                Err(e) => {
                    tracing::warn!("invalid config.toml ({e}); using defaults");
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

    /// The UI language: the chosen one, or the system's (English if unsupported).
    pub fn lang(&self) -> crate::i18n::Lang {
        match self.language.as_str() {
            "auto" | "" => crate::i18n::Lang::detect(),
            code => crate::i18n::Lang::from_code(code).unwrap_or_else(crate::i18n::Lang::detect),
        }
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

//! Arranque automático al iniciar sesión mediante
//! `~/.config/autostart/ez-droid-share.desktop` (estándar XDG, lo respetan
//! KDE, GNOME, XFCE, etc.).

use std::path::PathBuf;

fn desktop_file() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.config_dir().join("autostart").join("ez-droid-share.desktop"))
}

/// Crea o borra la entrada de arranque automático según `enabled`.
pub fn sync(enabled: bool) -> std::io::Result<()> {
    let Some(path) = desktop_file() else { return Ok(()) };
    if !enabled {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe()?;
    let content = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=ez-droid-share\n\
         Comment=Recibe archivos por Quick Share en segundo plano\n\
         Exec=\"{}\" --background\n\
         Icon=ez-droid-share\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n\
         X-KDE-autostart-after=panel\n",
        exe.display()
    );
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, content)
}

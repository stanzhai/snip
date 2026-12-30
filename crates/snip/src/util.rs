//! Small desktop helpers.

use std::path::Path;
use std::process::Command;

/// Reveals a file in the system's file manager (`showItemInFolder`).
pub fn show_in_folder(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").args(["-R", &path.to_string_lossy()]).spawn().map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer").arg(format!("/select,{}", path.display())).spawn().map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = path.parent().filter(|p| p.is_dir()).unwrap_or(path);
        Command::new("xdg-open").arg(dir).spawn().map(|_| ())
    }
}

/// Opens a path or URL with the default application (`openExternal` / `openPath`).
pub fn open_external(target: &str) -> std::io::Result<()> {
    if !target.starts_with("http://") && !target.starts_with("https://") {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(target).spawn().map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd").args(["/C", "start", "", target]).spawn().map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(target).spawn().map(|_| ())
    }
}

/// Moves a file to the trash (`tryTrashItem`); falls back to nothing when no trash tool exists.
pub fn trash(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        Command::new("osascript").arg("-e").arg(format!("tell application \"Finder\" to delete POSIX file \"{}\"", path.display())).status().map(|s| s.success()).unwrap_or(false)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if Command::new("gio").arg("trash").arg(path).status().map(|s| s.success()).unwrap_or(false) {
            return true;
        }
        Command::new("trash-put").arg(path).status().map(|s| s.success()).unwrap_or(false)
    }
    #[cfg(target_os = "windows")]
    {
        let _ = path;
        false
    }
}

/// The platform and version line of the problem report.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

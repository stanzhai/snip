//! Release builds open no console window (as LosslessCut's packaged builds): on Windows a
//! `windows_subsystem = "windows"` binary is started without one, on macOS the binary is launched
//! from its `Snip.app` bundle (`scripts/bundle-macos.sh`), not from a terminal.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() -> Result<(), String> {
    snip::start()
}

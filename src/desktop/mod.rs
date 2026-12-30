//! Desktop surface (`termed --desktop` / `--gui`): a native window that
//! renders the shared core snapshot ([`crate::core::session`]) and feeds
//! input back through [`crate::core::input`], so every keybinding, chord,
//! palette, dialog, find bar and agent flow is the same `App` code the
//! TUI runs. This module is rendering + translation only; features live
//! in `App`/`commands.rs`/core and appear here via the palette at
//! minimum (parity enforced by `core::registry` tests).
//!
//! Compiled only with the `desktop` Cargo feature on Windows/macOS/Linux
//! (not Android/Termux); otherwise [`run`] prints a rebuild message.

use crate::app::App;

#[cfg(all(
    feature = "desktop",
    any(windows, target_os = "macos", all(unix, not(target_os = "android")))
))]
mod window;

#[cfg(all(
    feature = "desktop",
    any(windows, target_os = "macos", all(unix, not(target_os = "android")))
))]
pub fn run(app: App) -> anyhow::Result<()> {
    window::run(app)
}

#[cfg(not(all(
    feature = "desktop",
    any(windows, target_os = "macos", all(unix, not(target_os = "android")))
)))]
pub fn run(_app: App) -> anyhow::Result<()> {
    anyhow::bail!(
        "this termed build has no desktop surface (feature `desktop` off or \
         unsupported target). Rebuild with: cargo build --release \
         (desktop is on by default on Windows/macOS/Linux), or run without \
         --desktop for the terminal UI."
    )
}

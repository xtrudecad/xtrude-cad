// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! Configuration and log folders respect XDG overrides on every platform
//! and fall back to `%APPDATA%` / `%LOCALAPPDATA%` on Windows (`HOME` is
//! ignored there) and `~/.config` / `~/.local/state` on Unix.
//!
//! A test binary of its own: it mutates process-wide environment variables.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Mutex;

use xtrude_model::paths::user_log_dir;
use xtrude_model::settings::config_dir;

static ENV: Mutex<()> = Mutex::new(());

struct EnvGuard(Vec<(&'static str, Option<OsString>)>);

impl EnvGuard {
    fn new(vars: &[&'static str]) -> Self {
        let saved = vars.iter().map(|&k| (k, std::env::var_os(k))).collect();
        EnvGuard(saved)
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, v) in self.0.drain(..) {
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

struct TmpDir(PathBuf);

impl TmpDir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "xtrude-dirs-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&p).expect("temp dir");
        TmpDir(p)
    }
}

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn test_config_dir_xdg_wins_on_every_platform() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let _env = EnvGuard::new(&["XDG_CONFIG_HOME", "APPDATA", "HOME"]);
    let tmp = TmpDir::new();
    let xdg = tmp.0.join("xdg-cfg");
    std::env::set_var("XDG_CONFIG_HOME", &xdg);
    std::env::set_var("APPDATA", tmp.0.join("appdata"));
    std::env::set_var("HOME", tmp.0.join("home"));
    assert_eq!(config_dir(), Some(xdg.join("xtrude")));
}

#[cfg(windows)]
#[test]
fn test_config_dir_uses_appdata_and_ignores_home_on_windows() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let _env = EnvGuard::new(&["XDG_CONFIG_HOME", "APPDATA", "HOME"]);
    let tmp = TmpDir::new();
    let appdata = tmp.0.join("appdata");
    std::env::remove_var("XDG_CONFIG_HOME");
    std::env::set_var("APPDATA", &appdata);
    std::env::set_var("HOME", tmp.0.join("home"));
    assert_eq!(config_dir(), Some(appdata.join("xtrude")));

    // Unset APPDATA: HOME is still ignored.
    std::env::remove_var("APPDATA");
    assert_eq!(config_dir(), None);
}

#[cfg(not(windows))]
#[test]
fn test_config_dir_uses_home_on_unix() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let _env = EnvGuard::new(&["XDG_CONFIG_HOME", "HOME"]);
    let tmp = TmpDir::new();
    let home = tmp.0.join("home");
    std::env::remove_var("XDG_CONFIG_HOME");
    std::env::set_var("HOME", &home);
    assert_eq!(config_dir(), Some(home.join(".config").join("xtrude")));

    std::env::remove_var("HOME");
    assert_eq!(config_dir(), None);
}

#[test]
fn test_user_log_dir_xdg_wins_on_every_platform() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let _env = EnvGuard::new(&["XDG_STATE_HOME", "LOCALAPPDATA", "HOME"]);
    let tmp = TmpDir::new();
    let xdg = tmp.0.join("xdg-state");
    std::env::set_var("XDG_STATE_HOME", &xdg);
    std::env::set_var("LOCALAPPDATA", tmp.0.join("localappdata"));
    std::env::set_var("HOME", tmp.0.join("home"));
    assert_eq!(user_log_dir(), Some(xdg.join("xtrude")));
}

#[cfg(windows)]
#[test]
fn test_user_log_dir_uses_localappdata_and_ignores_home_on_windows() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let _env = EnvGuard::new(&["XDG_STATE_HOME", "LOCALAPPDATA", "HOME"]);
    let tmp = TmpDir::new();
    let local = tmp.0.join("localappdata");
    std::env::remove_var("XDG_STATE_HOME");
    std::env::set_var("LOCALAPPDATA", &local);
    std::env::set_var("HOME", tmp.0.join("home"));
    assert_eq!(user_log_dir(), Some(local.join("xtrude")));

    // Unset LOCALAPPDATA: HOME is ignored, falls back to the temp folder.
    std::env::remove_var("LOCALAPPDATA");
    assert_eq!(user_log_dir(), Some(std::env::temp_dir().join("xtrude")));
}

#[cfg(not(windows))]
#[test]
fn test_user_log_dir_uses_home_on_unix() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let _env = EnvGuard::new(&["XDG_STATE_HOME", "HOME"]);
    let tmp = TmpDir::new();
    let home = tmp.0.join("home");
    std::env::remove_var("XDG_STATE_HOME");
    std::env::set_var("HOME", &home);
    assert_eq!(
        user_log_dir(),
        Some(home.join(".local").join("state").join("xtrude"))
    );

    std::env::remove_var("HOME");
    assert_eq!(user_log_dir(), Some(std::env::temp_dir().join("xtrude")));
}

// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! The `xtrude-step` command line as a child process: `--` before a dashed
//! file name, and a path that is not valid UTF-8.

use std::process::Command;

use xtrude_io::step::protocol::EXIT_USAGE;

#[test]
fn test_double_dash_passes_a_dashed_file_name() {
    let out = Command::new(env!("CARGO_BIN_EXE_xtrude-step"))
        .args(["--", "--bracket.step"])
        .output()
        .expect("xtrude-step runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_ne!(out.status.code(), Some(EXIT_USAGE), "{stderr}");
    assert!(!stderr.contains("unknown option"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");

    // After `--`, `--version` names a file rather than printing the version.
    let out = Command::new(env!("CARGO_BIN_EXE_xtrude-step"))
        .args(["--", "--version"])
        .output()
        .expect("xtrude-step runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert_ne!(out.status.code(), Some(EXIT_USAGE), "{stderr}");
}

#[cfg(unix)]
#[test]
fn test_a_non_utf8_path_exits_with_an_error_without_panicking() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let bad = OsString::from_vec(b"bad-\xff.step".to_vec());
    let out = Command::new(env!("CARGO_BIN_EXE_xtrude-step"))
        .arg(&bad)
        .output()
        .expect("xtrude-step runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(EXIT_USAGE), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert!(stderr.contains("UTF-8"), "{stderr}");
}

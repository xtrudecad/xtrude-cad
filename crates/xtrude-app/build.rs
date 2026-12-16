// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! Windows executable metadata (icon, version info) and main-thread stack size.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // 8 MB main-thread stack to match Linux (Windows defaults to 1 MB).
    match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => println!("cargo:rustc-link-arg-bins=/STACK:8388608"),
        Ok("gnu") => println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608"),
        _ => {}
    }

    let icon = "../../resources/icons/xtrude.ico";
    let manifest = "../../packaging/windows/xtrude.manifest";
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed={manifest}");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon);
    res.set_manifest_file(manifest);
    res.set("ProductName", "Xtrude CAD");
    // Windows shows FileDescription as the program's name in Task Manager and "Open with".
    res.set("FileDescription", "Xtrude CAD");
    if let Err(err) = res.compile() {
        panic!("could not compile Windows resources: {err}");
    }
}

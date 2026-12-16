// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! The packaging identity: the app id that names the window, the desktop
//! file and the other desktop integration files.

use std::path::{Path, PathBuf};

use xtrude_app::APP_ID;
use xtrude_model::VERSION;

/// The files under `packaging/linux/` that are not named after the app id.
const NOT_NAMED_AFTER_APP_ID: &[&str] = &["install.sh"];

fn linux_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/linux")
}

fn hicolor_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/icons/hicolor")
}

/// Every file under `dir`, as paths relative to it.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(d) = pending.pop() {
        for entry in std::fs::read_dir(&d).expect("a readable directory") {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push(path.strip_prefix(dir).unwrap().to_path_buf());
            }
        }
    }
    files.sort();
    files
}

/// The value of `key` in the desktop file's `[Desktop Entry]` group.
fn desktop_entry(key: &str) -> Option<String> {
    let path = linux_dir().join(format!("{APP_ID}.desktop"));
    let text = std::fs::read_to_string(&path).expect("the desktop file");
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
        .map(str::to_owned)
}

#[test]
fn app_id_is_the_reverse_dns_of_the_project_domain() {
    assert_eq!(APP_ID, "org.xtrudecad.XtrudeCAD");
}

#[test]
fn every_linux_packaging_file_is_named_after_the_app_id() {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(linux_dir()).expect("packaging/linux/") {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if !NOT_NAMED_AFTER_APP_ID.contains(&name.as_str()) {
            assert!(name.starts_with(&format!("{APP_ID}.")), "{name}");
        }
        names.push(name);
    }
    names.sort();
    assert!(names.contains(&format!("{APP_ID}.desktop")), "{names:?}");
    assert!(names.contains(&format!("{APP_ID}.mime.xml")), "{names:?}");
    assert!(
        names.contains(&format!("{APP_ID}.metainfo.xml")),
        "{names:?}"
    );
}

#[test]
fn every_hicolor_icon_is_named_after_the_app_id() {
    let files = files_under(&hicolor_dir());
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy();
        assert!(
            name == format!("{APP_ID}.svg") || name == format!("{APP_ID}.png"),
            "{}",
            f.display()
        );
        assert_eq!(f.parent().and_then(Path::file_name), Some("apps".as_ref()));
    }
    let scalable = Path::new("scalable/apps").join(format!("{APP_ID}.svg"));
    assert!(files.contains(&scalable), "{files:?}");
}

#[test]
fn the_desktop_file_runs_the_binary_and_matches_the_window() {
    let bin = Path::new(env!("CARGO_BIN_EXE_xtrude"));
    let bin = bin.file_stem().unwrap().to_string_lossy();
    assert_eq!(desktop_entry("Exec"), Some(format!("{bin} %f")));
    assert_eq!(desktop_entry("Icon").as_deref(), Some(APP_ID));
    assert_eq!(desktop_entry("StartupWMClass").as_deref(), Some(APP_ID));
}

// Checks POSIX execute mode bits on the Linux install script.
#[cfg(unix)]
#[test]
fn the_install_script_is_executable_and_rewrites_the_desktop_exec() {
    use std::os::unix::fs::PermissionsExt;
    let path = linux_dir().join("install.sh");
    let mode = std::fs::metadata(&path)
        .expect("install.sh")
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111, "install.sh is executable: {mode:o}");
    let script = std::fs::read_to_string(&path).expect("install.sh");
    assert!(script.starts_with("#!/usr/bin/env bash\n"));
    // install.sh points the entry at the installed binary by matching
    // the `Exec` the desktop file has.
    assert!(desktop_entry("Exec").unwrap().starts_with("xtrude "));
    assert!(script.contains(r#""Exec=xtrude "*"#), "{script}");
}

/// The types the desktop entry opens that shared-mime-info already
/// defines; start-up imports them (`MainWindow::open_on_start`).
const SYSTEM_TYPES: &[&str] = &["image/vnd.dxf", "model/stl", "model/obj"];

#[test]
fn the_desktop_file_opens_documents_igz_and_the_system_types_start_up_imports() {
    let mime = std::fs::read_to_string(linux_dir().join(format!("{APP_ID}.mime.xml")))
        .expect("the MIME file");
    assert_eq!(xtrude_io::document::MIME, "application/x-xtrudecad");
    assert!(mime.contains(&format!(
        r#"<mime-type type="{}">"#,
        xtrude_io::document::MIME
    )));
    assert!(mime.contains(&format!(
        r#"<glob pattern="*.{}"/>"#,
        xtrude_io::document::EXTENSION
    )));
    assert!(mime.contains("<comment>Xtrude CAD document</comment>"));
    assert!(mime.contains(r#"<mime-type type="application/x-ingetrazo">"#));
    assert!(mime.contains(r#"<glob pattern="*.igz"/>"#));
    assert!(mime.contains("<comment>IngeTrazo document</comment>"));
    assert!(
        !mime.contains("<magic"),
        "an .xtrude is gzip and an .igz a zip: no magic"
    );
    let expected: String = ["application/x-xtrudecad", "application/x-ingetrazo"]
        .into_iter()
        .chain(SYSTEM_TYPES.iter().copied())
        .map(|t| format!("{t};"))
        .collect();
    assert_eq!(desktop_entry("MimeType"), Some(expected));
    for t in SYSTEM_TYPES {
        assert!(!mime.contains(t), "{t} is shared-mime-info's to declare");
    }
}

fn metainfo() -> String {
    std::fs::read_to_string(linux_dir().join(format!("{APP_ID}.metainfo.xml")))
        .expect("the metainfo file")
}

/// The text of the metainfo's first `<tag>` element directly under
/// `<component>`.
fn component_child<'a>(doc: &'a roxmltree::Document, tag: &str) -> Option<&'a str> {
    doc.root_element()
        .children()
        .find(|n| n.has_tag_name(tag))
        .and_then(|n| n.text())
}

#[test]
fn the_metainfo_names_the_app_id_and_launches_the_desktop_file() {
    let text = metainfo();
    let doc = roxmltree::Document::parse(&text).expect("well-formed XML");
    assert!(doc.root_element().has_tag_name("component"));
    assert_eq!(component_child(&doc, "id"), Some(APP_ID));
    let launchable = doc
        .descendants()
        .find(|n| n.has_tag_name("launchable"))
        .expect("a launchable");
    assert_eq!(launchable.attribute("type"), Some("desktop-id"));
    assert_eq!(
        launchable.text(),
        Some(format!("{APP_ID}.desktop").as_str())
    );
}

#[test]
fn the_newest_metainfo_release_is_the_workspace_version() {
    let text = metainfo();
    let doc = roxmltree::Document::parse(&text).expect("well-formed XML");
    // AppStream lists releases newest first.
    let newest = doc
        .descendants()
        .filter(|n| n.has_tag_name("releases"))
        .flat_map(|n| n.children().filter(|c| c.has_tag_name("release")))
        .next()
        .expect("a release");
    assert_eq!(newest.attribute("version"), Some(VERSION));
}

#[test]
fn the_candidates_of_a_listed_release_are_in_appstream_order() {
    let text = metainfo();
    let doc = roxmltree::Document::parse(&text).expect("well-formed XML");
    let versions: Vec<&str> = doc
        .descendants()
        .filter(|n| n.has_tag_name("releases"))
        .flat_map(|n| n.children().filter(|c| c.has_tag_name("release")))
        .filter_map(|r| r.attribute("version"))
        .collect();
    // AppStream sorts `0.1.0-rc.3` after `0.1.0` (`appstreamcli validate`
    // warns `releases-not-in-order`), and `0.1.0~rc.3` before it: once a
    // release is listed, its candidates below it use the tilde.
    for (i, newer) in versions.iter().enumerate() {
        for older in &versions[i + 1..] {
            assert!(
                older.split_once('-').is_none_or(|(v, _)| v != *newer),
                "{older} is listed below {newer}: write it {}",
                older.replacen('-', "~", 1)
            );
        }
    }
}

#[test]
fn the_metainfo_gives_the_project_contacts() {
    let text = metainfo();
    let doc = roxmltree::Document::parse(&text).expect("well-formed XML");
    assert_eq!(
        component_child(&doc, "update_contact"),
        Some("hello@xtrudecad.org")
    );
    let url = |kind: &str| {
        doc.root_element()
            .children()
            .find(|n| n.has_tag_name("url") && n.attribute("type") == Some(kind))
            .and_then(|n| n.text())
    };
    assert_eq!(url("contact"), Some("https://xtrudecad.org/#contact"));
    assert_eq!(
        url("contribute"),
        Some("https://github.com/xtrudecad/xtrude-cad/blob/main/CONTRIBUTING.md")
    );
}

fn flatpak_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/flatpak")
}

fn flatpak_manifest() -> String {
    std::fs::read_to_string(flatpak_dir().join(format!("{APP_ID}.yml")))
        .expect("the Flatpak manifest")
}

fn read_json(path: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(path).expect("a JSON file");
    serde_json::from_str(&text).expect("valid JSON")
}

/// The value of a top-level `key: value` line of the Flatpak manifest.
fn manifest_key(key: &str) -> Option<String> {
    flatpak_manifest()
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(": "))
        .map(|v| v.trim_matches('"').to_owned())
}

#[test]
fn the_flatpak_manifest_is_the_app_id_and_runs_the_binary() {
    let bin = Path::new(env!("CARGO_BIN_EXE_xtrude"));
    let bin = bin.file_stem().unwrap().to_string_lossy();
    assert_eq!(manifest_key("id").as_deref(), Some(APP_ID));
    assert_eq!(manifest_key("command"), Some(bin.into_owned()));
    // CARGO_HOME names the module's build folder.
    let manifest = flatpak_manifest();
    assert!(manifest.contains("  - name: xtrude-cad\n"), "{manifest}");
    assert!(manifest.contains("CARGO_HOME: /run/build/xtrude-cad/cargo"));
}

#[test]
fn the_flatpak_installs_both_binaries_and_the_desktop_files() {
    let manifest = flatpak_manifest();
    for installed in [
        "${FLATPAK_DEST}/bin/xtrude\n",
        "${FLATPAK_DEST}/bin/xtrude-step\n",
        "${FLATPAK_DEST}/share/applications/${FLATPAK_ID}.desktop\n",
        "${FLATPAK_DEST}/share/metainfo/${FLATPAK_ID}.metainfo.xml\n",
        "${FLATPAK_DEST}/share/mime/packages/${FLATPAK_ID}.xml\n",
        "${FLATPAK_DEST}/share/icons/hicolor/$size/apps/",
    ] {
        assert!(manifest.contains(installed), "installs {installed}");
    }
    // The helper is the real one, built with OpenCascade.
    assert!(manifest.contains("-p xtrude-step --features occt\n"));
    // No network: every crate comes from cargo-sources.json.
    assert!(!manifest.contains("--share=network\n"));
    assert!(manifest.contains("CARGO_NET_OFFLINE: \"true\""));
}

#[test]
fn flathub_builds_x86_64_only() {
    let json = read_json(&flatpak_dir().join("flathub.json"));
    assert_eq!(json, serde_json::json!({ "only-arches": ["x86_64"] }));
}

#[test]
fn the_lint_exceptions_name_the_app_id_and_flagged_finish_args() {
    let json = read_json(&flatpak_dir().join("lint-exceptions.json"));
    let apps = json.as_object().expect("an object");
    assert_eq!(apps.keys().collect::<Vec<_>>(), [APP_ID]);
    let manifest = flatpak_manifest();
    let flagged = [
        ("finish-args-home-filesystem-access", "--filesystem=home"),
        ("finish-args-contains-both-x11-and-wayland", "--socket=x11"),
    ];
    let exceptions = apps[APP_ID].as_object().expect("an object");
    assert_eq!(exceptions.len(), flagged.len(), "{exceptions:?}");
    for (lint, arg) in flagged {
        assert!(exceptions[lint].as_str().is_some_and(|r| !r.is_empty()));
        assert!(manifest.contains(&format!("  - {arg}\n")), "{arg}");
    }
}

#[test]
fn the_flatpak_workflow_builds_the_manifest_on_its_runtime_branch() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/flatpak.yml");
    let workflow = std::fs::read_to_string(path).expect("the Flatpak workflow");
    let runtime = manifest_key("runtime-version").expect("a runtime-version");
    let image = format!("ghcr.io/flathub-infra/flatpak-github-actions:freedesktop-{runtime}\n");
    assert!(workflow.contains(&image), "the image for runtime {runtime}");
    assert!(workflow.contains(&format!("MANIFEST: packaging/flatpak/{APP_ID}.yml\n")));
    // The build folder is one the manifest's `dir` source skips, so the
    // checkout copied into the build does not include it.
    assert!(workflow.contains("build-dir: build-dir\n"));
    assert!(flatpak_manifest().contains("          - build-dir\n"));
    assert!(workflow.contains("BUNDLE=xtrude-cad-$version-x86_64.flatpak"));
}

#[test]
fn the_release_workflow_builds_the_debian_package_on_its_debian_release() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let script =
        std::fs::read_to_string(root.join("scripts/release/build_deb.sh")).expect("build_deb.sh");
    let release = script
        .lines()
        .find_map(|l| l.strip_prefix("DEBIAN_RELEASE="))
        .expect("DEBIAN_RELEASE in build_deb.sh");
    let read = |name: &str| {
        std::fs::read_to_string(root.join(".github/workflows").join(name)).expect(name)
    };
    // The package's dependencies carry the versions of the system that
    // built it, so the job's container is the release the script names.
    let deb = read("deb.yml");
    assert!(deb.contains(&format!("    container: debian:{release}\n")));
    assert!(deb.contains("scripts/release/build_deb.sh dist"));
    assert!(deb.contains("          name: deb\n"));
    // The draft release waits for the package and attaches it.
    let workflow = read("release.yml");
    let job = workflow
        .split("\n  deb:\n")
        .nth(1)
        .and_then(|rest| rest.split("\n\n").next())
        .expect("the deb job");
    assert!(job.contains("    uses: ./.github/workflows/deb.yml\n"));
    assert!(job.contains("      release-tag: ${{ github.ref_name }}"));
    assert!(
        !job.contains("source-ref"),
        "a release builds its own commit"
    );
    assert!(workflow.contains("    needs: [checks, tarball, deb, flatpak, windows]\n"));
    // The control file's template is the package this project names.
    let control =
        std::fs::read_to_string(root.join("packaging/debian/control.in")).expect("control.in");
    assert!(control.contains("\nPackage: xtrude-cad\n"));
    assert!(control.contains("\nHomepage: https://xtrudecad.org\n"));
}

#[test]
fn a_package_is_added_to_an_existing_release_only_by_hand() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.github/workflows/deb-existing-release.yml");
    let workflow = std::fs::read_to_string(path).expect("deb-existing-release.yml");
    // Run by hand only, with the tag: it writes to a published release.
    let on = workflow
        .split("\non:\n")
        .nth(1)
        .and_then(|rest| rest.split("\n\n").next())
        .expect("the triggers");
    let triggers: Vec<&str> = on
        .lines()
        .filter(|l| l.starts_with("  ") && !l.starts_with("   "))
        .collect();
    assert_eq!(triggers, ["  workflow_dispatch:"]);
    // It builds the tag's source, and only the job that attaches the
    // files may write.
    assert!(workflow.contains("      source-ref: refs/tags/${{ inputs.tag }}\n"));
    assert!(workflow.contains("\npermissions:\n  contents: read\n"));
    assert_eq!(workflow.matches("contents: write").count(), 1);
    // A published file is never replaced: the package goes up without
    // --clobber, before the checksums.
    let upload = workflow
        .split("      - ")
        .find(|step| step.starts_with("name: Attach the package and the checksums\n"))
        .expect("the upload step");
    let lines: Vec<&str> = upload
        .lines()
        .filter(|l| l.contains("gh release upload"))
        .collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].ends_with("assets/*.deb"));
    assert!(lines[1].ends_with("assets/SHA256SUMS --clobber"));
}

#[test]
fn the_release_workflow_attests_except_in_a_private_repository() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/release.yml");
    let workflow = std::fs::read_to_string(path).expect("the release workflow");
    // GitHub refuses attestations for a private repository on the
    // organisation's plan: a dry run there skips them, with a warning,
    // and a public release attests every file.
    let attest = workflow
        .split("      - ")
        .find(|step| step.starts_with("uses: actions/attest-build-provenance@"))
        .expect("the attestation step");
    assert!(attest.contains("        if: ${{ !github.event.repository.private }}\n"));
    assert!(attest.contains("          subject-path: assets/*\n"));
    let warning = workflow
        .split("      - ")
        .find(|step| step.starts_with("name: No attestations in a private repository\n"))
        .expect("the warning step");
    assert!(warning.contains("        if: ${{ github.event.repository.private }}\n"));
    assert!(warning.contains("::warning::"));
}

#[test]
fn the_advisories_workflow_is_separate_and_not_a_required_check() {
    let workflows = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows");
    let read = |name: &str| std::fs::read_to_string(workflows.join(name)).expect(name);
    let workflow = read("advisories.yml");
    // cargo-deny is installed as the check job installs it, and only the
    // advisories are checked: `scripts/check.sh` checks the rest.
    let checks = read("checks.yml");
    let install = checks
        .split("      - ")
        .find(|step| step.starts_with("uses: taiki-e/install-action@"))
        .expect("the cargo-deny install step in checks.yml");
    assert!(install.contains("tool: cargo-deny@"), "{install}");
    assert!(
        workflow.contains(&format!("      - {install}")),
        "{install}"
    );
    assert!(workflow.contains("run: cargo deny check advisories\n"));
    let script = read("../../scripts/check.sh");
    assert!(script.contains("cargo deny check licenses bans sources\n"));
    // Weekly, on the pull requests that change the dependencies, and by hand.
    assert!(workflow.contains("  schedule:\n"));
    assert!(workflow.contains("    - cron: "));
    for path in [
        "Cargo.lock",
        "deny.toml",
        ".github/workflows/advisories.yml",
    ] {
        assert!(workflow.contains(&format!("      - {path}\n")), "{path}");
    }
    assert!(workflow.contains("  workflow_dispatch:\n"));
    // Its one job takes none of the names the ruleset requires.
    let jobs = workflow.split("\njobs:\n").nth(1).expect("the jobs");
    let names: Vec<_> = jobs
        .lines()
        .filter(|l| !l.starts_with("   "))
        .filter_map(|l| l.strip_prefix("  ")?.strip_suffix(':'))
        .collect();
    assert_eq!(names, ["advisories"]);
    for required in ["check", "packaging", "cargo-sources", "step-helper"] {
        assert!(!names.contains(&required), "{required}");
    }
}

/// The crates.io packages of `Cargo.lock`, as `(name-version, checksum)`.
fn locked_registry_crates() -> Vec<(String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");
    let lock = std::fs::read_to_string(path).expect("Cargo.lock");
    let field = |pkg: &str, key: &str| {
        pkg.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(" = "))
            .map(|v| v.trim_matches('"').to_owned())
    };
    let mut crates: Vec<_> = lock
        .split("[[package]]")
        .filter(|pkg| {
            field(pkg, "source").as_deref()
                == Some("registry+https://github.com/rust-lang/crates.io-index")
        })
        .map(|pkg| {
            let name = field(pkg, "name").expect("a name");
            let version = field(pkg, "version").expect("a version");
            let checksum = field(pkg, "checksum").expect("a checksum");
            (format!("{name}-{version}"), checksum)
        })
        .collect();
    crates.sort();
    crates
}

#[test]
fn the_flatpak_cargo_sources_match_cargo_lock() {
    // Fails after a Cargo.lock change: run
    // scripts/release/update_cargo_sources.sh.
    let json = read_json(&flatpak_dir().join("cargo-sources.json"));
    let mut archives: Vec<(String, String)> = json
        .as_array()
        .expect("a list of sources")
        .iter()
        .filter(|s| s["type"] == "archive")
        .map(|s| {
            let dest = s["dest"].as_str().expect("a dest");
            let name = dest.strip_prefix("cargo/vendor/").expect("a vendor dest");
            let sha = s["sha256"].as_str().expect("a sha256");
            (name.to_owned(), sha.to_owned())
        })
        .collect();
    archives.sort();
    assert_eq!(archives, locked_registry_crates());
}

#[test]
fn the_flatpak_manifold_module_names_the_locked_manifold_csg_sys() {
    // The module builds the Manifold commit that this manifold-csg-sys
    // pins: a new manifold-csg-sys needs the module's commits checked.
    let locked = locked_registry_crates();
    let (sys, _) = locked
        .iter()
        .find(|(c, _)| {
            c.strip_prefix("manifold-csg-sys-")
                .is_some_and(|v| v.starts_with(char::is_numeric))
        })
        .expect("manifold-csg-sys in Cargo.lock");
    let version = sys.strip_prefix("manifold-csg-sys-").unwrap();
    let manifest = flatpak_manifest();
    assert!(
        manifest.contains(&format!("(manifold-csg-sys {version}:")),
        "the manifest's Manifold module names manifold-csg-sys {version}"
    );
    assert!(manifest.contains("MANIFOLD_CSG_LIB_DIR: /app/lib/manifold-csg\n"));
    assert!(
        manifest.contains("      - /lib/manifold-csg\n"),
        "cleaned up"
    );
}

#[test]
fn the_flatpak_opencascade_module_builds_the_locked_occt_sys_sources() {
    // The module builds the OpenCascade that this occt-sys vendors, from
    // its crate archive: a new occt-sys needs the module's archive and
    // build options checked against the crate's build_occt().
    let locked = locked_registry_crates();
    let (sys, checksum) = locked
        .iter()
        .find(|(c, _)| {
            c.strip_prefix("occt-sys-")
                .is_some_and(|v| v.starts_with(char::is_numeric))
        })
        .expect("occt-sys in Cargo.lock");
    let version = sys.strip_prefix("occt-sys-").unwrap();
    let manifest = flatpak_manifest();
    assert!(manifest.contains("  - name: opencascade\n"));
    assert!(
        manifest.contains(&format!(
            "        url: https://static.crates.io/crates/occt-sys/{sys}.crate\n\
             \x20       sha256: {checksum}\n"
        )),
        "the module's archive is occt-sys {version}"
    );
    assert!(manifest.contains(&format!("(occt-sys {version}, src/lib.rs)")));
    // The helper links it instead of building OpenCascade again.
    assert!(manifest.contains("XTRUDE_OCCT_DIR: /app/lib/opencascade\n"));
    assert!(manifest.contains("-DCMAKE_INSTALL_PREFIX=${FLATPAK_DEST}/lib/opencascade\n"));
    assert!(
        manifest.contains("      - /lib/opencascade\n"),
        "cleaned up"
    );
}

#[test]
fn the_app_id_is_a_valid_reverse_dns_id() {
    // Flathub and the desktop entry spec: three parts or more, each of
    // `[A-Za-z0-9_]`, none starting with a digit.
    let parts: Vec<&str> = APP_ID.split('.').collect();
    assert!(parts.len() >= 3, "APP_ID {APP_ID:?} has fewer than 3 parts");
    for part in parts {
        assert!(
            part.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_'),
            "APP_ID {APP_ID:?}: part {part:?} is empty or starts with a digit"
        );
        assert!(
            part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "APP_ID {APP_ID:?}: part {part:?} has a character outside [A-Za-z0-9_]"
        );
    }
}

/// The types the MIME file declares.
fn declared_mime_types() -> Vec<String> {
    let path = linux_dir().join(format!("{APP_ID}.mime.xml"));
    let text = std::fs::read_to_string(&path).expect("the MIME file");
    let doc = roxmltree::Document::parse(&text).expect("well-formed XML");
    doc.descendants()
        .filter(|n| n.has_tag_name("mime-type"))
        .map(|n| n.attribute("type").expect("a type").to_owned())
        .collect()
}

#[test]
fn the_desktop_file_and_the_metainfo_name_the_declared_and_system_types() {
    let mut expected = declared_mime_types();
    expected.extend(SYSTEM_TYPES.iter().map(|t| t.to_string()));
    expected.sort();
    let mime_type = desktop_entry("MimeType").expect("a MimeType");
    let mut desktop: Vec<String> = mime_type
        .split(';')
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect();
    desktop.sort();
    assert_eq!(
        desktop, expected,
        "{APP_ID}.desktop MimeType={mime_type}: the types of {APP_ID}.mime.xml and SYSTEM_TYPES"
    );
    let text = metainfo();
    let doc = roxmltree::Document::parse(&text).expect("well-formed XML");
    let mut provided: Vec<String> = doc
        .descendants()
        .filter(|n| n.has_tag_name("provides"))
        .flat_map(|n| n.children().filter(|c| c.has_tag_name("mediatype")))
        .map(|n| n.text().unwrap_or_default().trim().to_owned())
        .collect();
    provided.sort();
    assert_eq!(
        provided, expected,
        "{APP_ID}.metainfo.xml <provides><mediatype>: the types of {APP_ID}.mime.xml and SYSTEM_TYPES"
    );
}

/// The width and height in a PNG's `IHDR` chunk.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    // The signature, then the IHDR chunk: length (4), type (4), width
    // (4), height (4), big-endian.
    if bytes.len() < 24 || &bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let be = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    Some((be(16), be(20)))
}

#[test]
fn every_hicolor_png_has_the_size_of_its_folder() {
    let mut pngs = 0;
    for f in files_under(&hicolor_dir()) {
        if f.extension() != Some("png".as_ref()) {
            continue;
        }
        let folder = f.components().next().unwrap().as_os_str().to_string_lossy();
        let n: u32 = folder
            .split_once('x')
            .filter(|(w, h)| w == h)
            .and_then(|(w, _)| w.parse().ok())
            .unwrap_or_else(|| panic!("{}: the folder is not NxN", f.display()));
        let bytes = std::fs::read(hicolor_dir().join(&f)).expect("a readable icon");
        let size = png_size(&bytes).unwrap_or_else(|| panic!("{}: not a PNG", f.display()));
        assert_eq!(
            size,
            (n, n),
            "{}: {}x{} pixels",
            f.display(),
            size.0,
            size.1
        );
        pngs += 1;
    }
    assert!(pngs > 0, "no PNG icon under resources/icons/hicolor/");
    let svg = hicolor_dir().join(format!("scalable/apps/{APP_ID}.svg"));
    assert!(svg.is_file(), "{} is missing", svg.display());
}

#[test]
fn the_screenshot_urls_name_existing_files_at_the_release_tag() {
    // A release candidate links the final release's tag, where the URLs
    // will resolve: 0.1.0-rc.1 links v0.1.0.
    let release = VERSION.split_once('-').map_or(VERSION, |(v, _)| v);
    let prefix = format!(
        "https://raw.githubusercontent.com/xtrudecad/xtrude-cad/v{release}/packaging/screenshots/"
    );
    let screenshots = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/screenshots");
    let text = metainfo();
    let doc = roxmltree::Document::parse(&text).expect("well-formed XML");
    let urls: Vec<&str> = doc
        .descendants()
        .filter(|n| n.has_tag_name("screenshot"))
        .flat_map(|n| n.children().filter(|c| c.has_tag_name("image")))
        .map(|n| n.text().unwrap_or_default().trim())
        .collect();
    assert!(!urls.is_empty(), "{APP_ID}.metainfo.xml has no screenshot");
    for url in urls {
        let name = url.strip_prefix(&prefix).unwrap_or_else(|| {
            panic!("{APP_ID}.metainfo.xml screenshot {url}: not under {prefix}")
        });
        assert!(
            screenshots.join(name).is_file(),
            "{APP_ID}.metainfo.xml screenshot {url}: packaging/screenshots/{name} is missing"
        );
    }
}

fn windows_iss() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/windows/xtrude-cad.iss");
    std::fs::read_to_string(path).expect("packaging/windows/xtrude-cad.iss")
}

/// Non-empty, non-comment lines belonging to `[section]` in an Inno Setup script.
fn iss_section<'a>(iss: &'a str, section: &str) -> Vec<&'a str> {
    let header = format!("[{section}]");
    let mut in_section = false;
    let mut lines = Vec::new();
    for raw in iss.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line == header;
            continue;
        }
        if in_section {
            lines.push(line);
        }
    }
    lines
}

#[test]
fn the_windows_installer_installs_both_programs_per_user_with_dynamic_version() {
    let iss = windows_iss();
    let setup = iss_section(&iss, "Setup");
    assert!(
        setup.contains(&"PrivilegesRequired=lowest"),
        "installer must be per-user"
    );
    assert!(setup.contains(&"AppName=Xtrude CAD"));
    assert!(setup.contains(&"ArchitecturesAllowed=x64compatible"));
    assert!(setup.contains(&"ArchitecturesInstallIn64BitMode=x64compatible"));
    assert!(
        setup.iter().any(|l| l.starts_with("AppId={{")),
        "installer needs a fixed GUID AppId"
    );
    // The version comes from build_windows.sh, never hard-coded.
    assert!(setup.contains(&"AppVersion={#AppVersion}"));
    assert!(setup.contains(&"VersionInfoVersion={#AppNumericVersion}"));
    for line in &setup {
        if let Some(val) = line
            .strip_prefix("AppVersion=")
            .or_else(|| line.strip_prefix("VersionInfoVersion="))
        {
            assert!(
                val.starts_with("{#") && val.ends_with('}'),
                "version field must come from a preprocessor define: {line}"
            );
        }
    }
    assert!(
        !iss.contains(VERSION),
        "xtrude-cad.iss must not hard-code the workspace version {VERSION}"
    );

    let files = iss_section(&iss, "Files");
    for exe in ["xtrude.exe", "xtrude-step.exe"] {
        assert!(
            files.iter().any(|l| l.contains(exe)),
            "[Files] must install {exe}"
        );
    }
}

#[test]
fn the_windows_installer_associates_xtrude_and_nothing_else() {
    let iss = windows_iss();
    assert!(
        !iss.to_ascii_lowercase().contains(".skp"),
        "installer must not mention .skp"
    );

    let registry = iss_section(&iss, "Registry");
    assert!(!registry.is_empty(), "[Registry] must register .xtrude");
    for line in &registry {
        assert!(
            line.starts_with("Root: HKCU;"),
            "file association must be per-user under HKCU: {line}"
        );
        assert!(
            line.contains("uninsdeletekey"),
            "registry entry must be removed on uninstall: {line}"
        );
    }

    let mut extensions: Vec<String> = Vec::new();
    for line in &registry {
        if let Some(rest) = line.split("Subkey: \"Software\\Classes\\.").nth(1) {
            let ext = rest.split(['"', '\\']).next().expect("extension name");
            extensions.push(ext.to_owned());
        }
    }
    assert_eq!(
        extensions,
        [xtrude_io::document::EXTENSION],
        "only .{} may be associated",
        xtrude_io::document::EXTENSION
    );
    assert!(
        registry
            .iter()
            .any(|l| l.contains("\\DefaultIcon\"") && l.contains("xtrude.exe")),
        "ProgID must register the program icon"
    );
    assert!(
        registry
            .iter()
            .any(|l| l.contains("\\shell\\open\\command\"")
                && l.contains("xtrude.exe")
                && l.contains("%1")),
        "ProgID must register the open command with %1"
    );
}

#[test]
fn the_windows_manifest_is_minimal_and_embedded() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("packaging/windows/xtrude.manifest"))
        .expect("packaging/windows/xtrude.manifest");
    let doc = roxmltree::Document::parse(&text).expect("well-formed XML");

    let exec = doc
        .descendants()
        .find(|n| n.has_tag_name("requestedExecutionLevel"))
        .expect("requestedExecutionLevel");
    assert_eq!(exec.attribute("level"), Some("asInvoker"));
    assert_eq!(exec.attribute("uiAccess"), Some("false"));

    let supported_os: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name("supportedOS"))
        .map(|n| n.attribute("Id").unwrap_or_default())
        .collect();
    assert_eq!(
        supported_os,
        ["{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"],
        "manifest should target Windows 10/11 only"
    );

    let long_path = doc
        .descendants()
        .find(|n| n.has_tag_name("longPathAware"))
        .expect("longPathAware");
    assert_eq!(long_path.text(), Some("true"));

    // No version number and no DPI setting (winit sets per-monitor DPI awareness).
    assert!(
        doc.descendants().all(|n| n.attribute("version").is_none()),
        "manifest must not hard-code a version"
    );
    assert!(
        doc.descendants()
            .all(|n| !n.tag_name().name().to_ascii_lowercase().contains("dpi")),
        "manifest must not set DPI awareness"
    );

    let build_rs = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs"))
        .expect("build.rs");
    assert!(build_rs.contains("packaging/windows/xtrude.manifest"));
    assert!(build_rs.contains("set_manifest_file"));
    assert!(build_rs.contains("cargo:rerun-if-changed={manifest}"));
}

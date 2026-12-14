// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! An IngeTrazo `.igz` that cannot be read is an error, never a panic: a
//! newer format, a ZIP container without its document, damaged bytes.

use crate::common;
use common::*;
use std::io::Write;
use std::path::Path;
use xtrude_io::igz::{self, IgzError, CURRENT_FORMAT};
use xtrude_model::scene::Scene;

fn load(path: &Path) -> Result<(), IgzError> {
    igz::load_into(&mut Scene::new(), path, None)
}

fn zip_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut out);
        for (name, data) in entries {
            z.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }
    out.into_inner()
}

#[test]
fn test_a_newer_igz_format_is_refused_with_its_number() {
    let tmp = TmpDir::new();
    let path = tmp.join("big.igz");
    let doc = serde_json::json!({"igz_format": CURRENT_FORMAT + 1, "scene": {}});
    std::fs::write(&path, doc.to_string()).unwrap();
    let err = load(&path).expect_err("refused");
    assert!(
        matches!(err, IgzError::TooNew(n) if n == CURRENT_FORMAT + 1),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        format!(
            "IngeTrazo document format v{} is newer than this build reads (v{CURRENT_FORMAT}).",
            CURRENT_FORMAT + 1
        )
    );
}

#[test]
fn test_a_zip_without_its_document_is_not_an_igz() {
    let tmp = TmpDir::new();
    let path = tmp.join("textures.igz");
    std::fs::write(&path, zip_with(&[("textures/wood.png", b"png")])).unwrap();
    assert!(matches!(load(&path), Err(IgzError::NotADocument(n)) if n == "textures.igz"));
}

#[test]
fn test_damaged_igz_files_are_errors() {
    let tmp = TmpDir::new();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        (
            "zip_magic_then_garbage",
            b"PK\x03\x04 not a zip at all".to_vec(),
        ),
        ("not_utf8", vec![0xff, 0xfe, 0x00]),
        ("not_json", b"{\"igz_format\": 1, \"scene\":".to_vec()),
        (
            "bad_document_json",
            zip_with(&[("document.json", b"[1, 2")]),
        ),
    ];
    for (name, bytes) in cases {
        let p = tmp.join(&format!("{name}.igz"));
        std::fs::write(&p, bytes).unwrap();
        match load(&p) {
            Err(IgzError::Corrupt(..) | IgzError::Json(_) | IgzError::Io(_)) => {}
            other => panic!("{name}: {other:?}"),
        }
    }
}

#[test]
fn test_a_format_4_document_is_refused() {
    let tmp = TmpDir::new();
    let path = tmp.join("next.igz");
    let doc = serde_json::json!({"igz_format": 4, "app_version": "0.6.0", "scene": {}});
    std::fs::write(
        &path,
        zip_with(&[("document.json", doc.to_string().as_bytes())]),
    )
    .unwrap();
    let err = load(&path).expect_err("refused");
    assert_eq!(
        err.to_string(),
        "IngeTrazo document format v4 is newer than this build reads (v3)."
    );
}

/// The format-3 fixture's entries, `geom/0.bin` (the loose mesh's block)
/// changed by `edit` (`None`: left out).
fn format3_with(edit: impl Fn(&[u8]) -> Option<Vec<u8>>) -> Vec<u8> {
    let raw = std::fs::read(data("ingetrazo-0.5.8-format3.igz")).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(raw)).unwrap();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut bytes).unwrap();
        let name = f.name().unwrap().into_owned();
        if name == "geom/0.bin" {
            match edit(&bytes) {
                Some(b) => entries.push((name, b)),
                None => continue,
            }
        } else {
            entries.push((name, bytes));
        }
    }
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip_with(&refs)
}

#[test]
fn test_a_damaged_geometry_block_is_an_error_and_leaves_the_scene() {
    let tmp = TmpDir::new();
    let cases: [(&str, Vec<u8>, &str); 3] = [
        (
            "truncated",
            format3_with(|b| Some(b[..b.len() / 2].to_vec())),
            "damaged geometry block (",
        ),
        (
            "out_of_range",
            // the first edge's first end, an index into the points, set far past them
            format3_with(|b| {
                let mut b = b.to_vec();
                let at = 3733 * 12 + 4; // after the points, padded to 8 bytes
                b[at..at + 4].copy_from_slice(&1_000_000i32.to_le_bytes());
                Some(b)
            }),
            "damaged geometry block (edges)",
        ),
        (
            "missing",
            format3_with(|_| None),
            "the document lost its geometry block geom/0.bin",
        ),
    ];
    for (name, bytes, why) in cases {
        let path = tmp.join(&format!("{name}.igz"));
        std::fs::write(&path, bytes).unwrap();
        let mut s = Scene::new();
        let mut m = xtrude_core::Mesh::new();
        quad(&mut m, 0., 1., 0., 1., 0.);
        s.doc
            .meshes
            .insert(xtrude_model::ids::MeshId::LOOSE, std::sync::Arc::new(m));
        match igz::load_into(&mut s, &path, None) {
            Err(IgzError::Corrupt(file, msg)) => {
                assert_eq!(file, format!("{name}.igz"));
                assert!(msg.starts_with(why), "{name}: {msg}");
            }
            other => panic!("{name}: {other:?}"),
        }
        assert_eq!(
            s.mesh().faces.len(),
            1,
            "{name}: the scene is left as it was"
        );
    }
}

/// The format-3 fixture with its `document.json` changed by `edit`.
fn format3_with_document(edit: impl Fn(&mut serde_json::Value)) -> Vec<u8> {
    let raw = std::fs::read(data("ingetrazo-0.5.8-format3.igz")).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(raw)).unwrap();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut bytes).unwrap();
        if f.name().unwrap() == "document.json" {
            let mut doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            edit(&mut doc);
            bytes = doc.to_string().into_bytes();
        }
        entries.push((f.name().unwrap().into_owned(), bytes));
    }
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip_with(&refs)
}

#[test]
fn test_one_geometry_block_may_be_used_twice_with_one_layout() {
    let tmp = TmpDir::new();
    let same = tmp.join("same.igz");
    std::fs::write(
        &same,
        format3_with_document(|d| d["scene"]["groups"][0]["geom"] = d["scene"]["geom"].clone()),
    )
    .unwrap();
    let mut s = Scene::new();
    igz::load_into(&mut s, &same, None).expect("opens");
    let plate = s.doc.mesh(s.doc.groups[0].mesh);
    assert_eq!(plate.faces.len(), s.mesh().faces.len());

    let other = tmp.join("other.igz");
    std::fs::write(
        &other,
        format3_with_document(|d| {
            d["scene"]["groups"][0]["geom"]["member"] = d["scene"]["geom"]["member"].clone()
        }),
    )
    .unwrap();
    match load(&other) {
        Err(IgzError::Corrupt(_, msg)) => assert_eq!(msg, "damaged geometry block (shared member)"),
        r => panic!("{r:?}"),
    }
}

#[test]
fn test_igz_format_below_one_is_refused_while_absent_format_reads_as_v1() {
    let tmp = TmpDir::new();
    let mut base = Scene::new();
    quad(base.mesh_mut(), 0., 1., 0., 1., 0.);

    // An old .igz without `igz_format` still opens as format 1 (plain and ZIP).
    let mut legacy = igz_json(&base);
    legacy.as_object_mut().unwrap().remove("igz_format");
    let plain_legacy = tmp.join("legacy_plain.igz");
    std::fs::write(&plain_legacy, legacy.to_string()).unwrap();
    let mut s = Scene::new();
    igz::load_into(&mut s, &plain_legacy, None).expect("plain without igz_format opens");
    assert_eq!(s.mesh().faces.len(), 1);

    let zip_legacy = tmp.join("legacy_zip.igz");
    std::fs::write(
        &zip_legacy,
        zip_with(&[("document.json", legacy.to_string().as_bytes())]),
    )
    .unwrap();
    let mut s = Scene::new();
    igz::load_into(&mut s, &zip_legacy, None).expect("zip without igz_format opens");
    assert_eq!(s.mesh().faces.len(), 1);

    for (label, bad) in [
        ("zero", serde_json::json!(0)),
        ("minus_one", serde_json::json!(-1)),
        ("string", serde_json::json!("0")),
        ("float", serde_json::json!(1.5)),
        ("null", serde_json::Value::Null),
    ] {
        let doc = serde_json::json!({"igz_format": bad, "scene": {}});
        let plain = tmp.join(&format!("plain_{label}.igz"));
        std::fs::write(&plain, doc.to_string()).unwrap();
        assert!(
            matches!(load(&plain), Err(IgzError::Corrupt(ref f, _)) if f == &format!("plain_{label}.igz")),
            "plain {label}"
        );

        let zipped = tmp.join(&format!("zip_{label}.igz"));
        std::fs::write(
            &zipped,
            zip_with(&[("document.json", doc.to_string().as_bytes())]),
        )
        .unwrap();
        assert!(
            matches!(load(&zipped), Err(IgzError::Corrupt(ref f, _)) if f == &format!("zip_{label}.igz")),
            "zip {label}"
        );
    }
}

#[test]
fn test_igz_document_json_over_the_byte_ceiling_is_refused() {
    assert_eq!(igz::MAX_DOCUMENT_BYTES, 4 * 1024 * 1024 * 1024);
    assert_eq!(igz::MAX_GEOM_BYTES, 4 * 1024 * 1024 * 1024);

    let tmp = TmpDir::new();
    let mut base = Scene::new();
    quad(base.mesh_mut(), 0., 1., 0., 1., 0.);
    let text = igz_json(&base).to_string();
    let exact = text.len() as u64;

    let plain = tmp.join("plain.igz");
    std::fs::write(&plain, &text).unwrap();
    let zipped = tmp.join("zipped.igz");
    std::fs::write(&zipped, zip_with(&[("document.json", text.as_bytes())])).unwrap();

    for path in [&plain, &zipped] {
        let mut s = Scene::new();
        igz::load_into_with_limits(
            &mut s,
            path,
            igz::Limits {
                document_bytes: exact,
                ..igz::Limits::default()
            },
            None,
        )
        .expect("exact document limit opens");
        assert_eq!(s.mesh().faces.len(), 1);

        for cap in [exact - 1, 64] {
            let mut s = Scene::new();
            match igz::load_into_with_limits(
                &mut s,
                path,
                igz::Limits {
                    document_bytes: cap,
                    ..igz::Limits::default()
                },
                None,
            ) {
                Err(IgzError::Corrupt(_, msg)) => {
                    assert!(msg.contains("too large"), "{path:?} ({cap}): {msg}");
                }
                other => panic!("{path:?} ({cap}): {other:?}"),
            }
        }
    }
}

#[test]
fn test_igz_geometry_blocks_over_the_combined_ceiling_are_refused() {
    let f3 = data("ingetrazo-0.5.8-format3.igz");
    let raw = std::fs::read(&f3).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(raw)).unwrap();
    let mut total_geom = 0u64;
    let mut max_single_geom = 0u64;
    let mut geom_count = 0usize;
    for i in 0..z.len() {
        let f = z.by_index(i).unwrap();
        if f.name().unwrap().starts_with("geom/") {
            geom_count += 1;
            total_geom += f.size();
            max_single_geom = max_single_geom.max(f.size());
        }
    }
    assert!(geom_count >= 2 && total_geom > max_single_geom);

    let mut s = Scene::new();
    igz::load_into_with_limits(
        &mut s,
        &f3,
        igz::Limits {
            geom_bytes: total_geom,
            ..igz::Limits::default()
        },
        None,
    )
    .expect("exact combined geometry limit opens");
    assert_eq!(s.mesh().faces.len(), 3601);

    // Every individual geom/* block fits inside `just_under_total`, so only
    // the combined budget across all geom/* blocks triggers this refusal.
    let just_under_total = total_geom - 1;
    assert!(just_under_total >= max_single_geom);
    for cap in [just_under_total, 64] {
        let mut s = Scene::new();
        match igz::load_into_with_limits(
            &mut s,
            &f3,
            igz::Limits {
                geom_bytes: cap,
                ..igz::Limits::default()
            },
            None,
        ) {
            Err(IgzError::Corrupt(file, msg)) => {
                assert_eq!(file, "ingetrazo-0.5.8-format3.igz");
                assert!(msg.contains("too large"), "{cap}: {msg}");
            }
            other => panic!("{cap}: {other:?}"),
        }
    }
}

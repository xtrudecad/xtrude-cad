// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! OBJ import: units, foreign-encoded .mtl, smoothing groups.

use crate::common;
use common::*;
use xtrude_io::{document, obj};
use xtrude_model::history::History;
use xtrude_model::scene::Scene;

#[test]
fn test_the_document_is_gzipped_json() {
    let mut s = Scene::new();
    let mut h = History::new();
    drawn_cube(&mut s, &mut h);
    let tmp = TmpDir::new();
    let doc = tmp.join("cube.xtrude");
    document::save_scene(&s, &doc).unwrap();
    assert!(std::fs::read(&doc).unwrap().starts_with(b"\x1f\x8b"));
    let data = document_json(&doc);
    assert_eq!(data["xtrude_format"], 2);
    assert!(data.get("igz_format").is_none());
}

#[test]
fn test_an_mtl_in_a_foreign_encoding_still_loads() {
    let tmp = TmpDir::new();
    std::fs::write(
        tmp.join("m.mtl"),
        b"# color caf\xe9\nnewmtl skin\nKd 0.8 0.1 0.1\n",
    )
    .unwrap();
    let path = tmp.join("m.obj");
    std::fs::write(
        &path,
        "mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl skin\nf 1 2 3\n",
    )
    .unwrap();
    let mut s = Scene::new();
    obj::load_obj(&mut s, &path, None, 1.0, None).unwrap();
    let m = s.mesh();
    assert_eq!(
        m.face(m.face_ids()[0]).attrs.paint.color,
        Some([0.8, 0.1, 0.1])
    );
}

fn obj_of_size(tmp: &TmpDir, sub: &str, span: f64) -> std::path::PathBuf {
    let dir = tmp.join(sub);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("s.obj");
    std::fs::write(
        &p,
        format!("v 0 0 0\nv {span} 0 0\nv 0 {span} 0\nf 1 2 3\n"),
    )
    .unwrap();
    p
}

#[test]
fn test_suggest_unit_only_speaks_when_metres_are_impossible() {
    let tmp = TmpDir::new();
    assert_eq!(obj::suggest_unit(&obj_of_size(&tmp, "a", 234.0)), "cm");
    assert_eq!(obj::suggest_unit(&obj_of_size(&tmp, "b", 45000.0)), "mm");
    assert_eq!(obj::suggest_unit(&obj_of_size(&tmp, "c", 115.0)), "m");
    assert_eq!(obj::suggest_unit(&obj_of_size(&tmp, "d", 3.2)), "m");
}

fn xs_ys(s: &Scene) -> (f64, f64) {
    let m = s.mesh();
    let pts: Vec<_> = m
        .face_ids()
        .iter()
        .flat_map(|&f| m.face_positions(f))
        .collect();
    (
        pts.iter().map(|p| p.x).fold(f64::MIN, f64::max),
        pts.iter().map(|p| p.y).fold(f64::MIN, f64::max),
    )
}

#[test]
fn test_the_import_scale_lands_the_model_in_metres() {
    let tmp = TmpDir::new();
    let p = tmp.join("chair.obj");
    std::fs::write(&p, "v 0 0 0\nv 51 0 0\nv 0 80 0\nf 1 2 3\n").unwrap();
    let mut s = Scene::new();
    obj::load_obj(&mut s, &p, None, 0.01, None).unwrap();
    let (x, y) = xs_ys(&s);
    assert!((x - 0.51).abs() < 1e-6 && (y - 0.80).abs() < 1e-6);
}

#[test]
fn test_the_default_scale_leaves_a_model_untouched() {
    let tmp = TmpDir::new();
    let p = tmp.join("m.obj");
    std::fs::write(&p, "v 0 0 0\nv 2 0 0\nv 0 3 0\nf 1 2 3\n").unwrap();
    let mut s = Scene::new();
    obj::load_obj(&mut s, &p, None, 1.0, None).unwrap();
    assert!((xs_ys(&s).0 - 2.0).abs() < 1e-9);
}

fn obj_with_smoothing(tmp: &TmpDir, smooth: &str) -> std::path::PathBuf {
    let p = tmp.join("s.obj");
    std::fs::write(&p, format!("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 2 1\nv 1 2 1\n{smooth}\nf 1 2 3 4\nf 4 3 6 5\n")).unwrap();
    p
}

fn shared_soft(s: &Scene) -> Vec<bool> {
    let m = s.mesh();
    m.edge_ids()
        .into_iter()
        .filter(|&e| m.edge(e).faces.len() == 2)
        .map(|e| m.edge(e).soft)
        .collect()
}

#[test]
fn test_a_file_that_says_the_surface_is_smooth_is_believed() {
    let tmp = TmpDir::new();
    let mut s = Scene::new();
    obj::load_obj(&mut s, &obj_with_smoothing(&tmp, "s 1"), None, 1.0, None).unwrap();
    let shared = shared_soft(&s);
    assert!(!shared.is_empty() && shared.iter().all(|&x| x));
}

#[test]
fn test_a_file_that_says_nothing_keeps_its_line() {
    let tmp = TmpDir::new();
    let mut s = Scene::new();
    obj::load_obj(&mut s, &obj_with_smoothing(&tmp, "s off"), None, 1.0, None).unwrap();
    let shared = shared_soft(&s);
    assert!(!shared.is_empty() && !shared.iter().any(|&x| x));
}

#[test]
fn test_the_smoothing_group_never_reaches_the_model() {
    let tmp = TmpDir::new();
    let mut s = Scene::new();
    obj::load_obj(&mut s, &obj_with_smoothing(&tmp, "s 1"), None, 1.0, None).unwrap();
    let m = s.mesh();
    assert!(m
        .face_ids()
        .iter()
        .all(|&f| m.face(f).attrs.smooth.is_none()));
}

#[test]
fn test_suggest_unit_measures_a_constant_x_mesh() {
    let tmp = TmpDir::new();
    let p = tmp.join("yz.obj");
    std::fs::write(&p, "v 5 0 0\nv 5 30000 0\nv 5 0 1000\nf 1 2 3\n").unwrap();
    assert_eq!(obj::suggest_unit(&p), "mm");
}

#[test]
fn test_suggest_unit_reads_tab_and_indented_vertices_and_skips_non_finite() {
    let tmp = TmpDir::new();
    let tabbed = tmp.join("tabbed.obj");
    std::fs::write(
        &tabbed,
        "v\t0\t0\t0\nv\t30000\t0\t0\nv\t0\t30000\t0\nf 1 2 3\n",
    )
    .unwrap();
    assert_eq!(obj::suggest_unit(&tabbed), "mm");

    let indented = tmp.join("indented.obj");
    std::fs::write(&indented, "  v 0 0 0\n\tv 500 0 0\n  v 0 500 0\nf 1 2 3\n").unwrap();
    assert_eq!(obj::suggest_unit(&indented), "cm");

    let non_finite = tmp.join("non_finite.obj");
    std::fs::write(&non_finite, "v 0 0 0\nv 10 0 0\nv inf 0 0\nv 50000 nan 0\n").unwrap();
    assert_eq!(obj::suggest_unit(&non_finite), "m");

    let only_inf = tmp.join("only_inf.obj");
    std::fs::write(&only_inf, "v inf 0 0\nv -inf 0 0\n").unwrap();
    assert_eq!(obj::suggest_unit(&only_inf), "m");
}

#[test]
fn test_non_finite_vertices_are_refused() {
    let tmp = TmpDir::new();
    for bad in [
        "v nan 0 0",
        "v 0 NaN 0",
        "v inf 0 0",
        "v 0 0 -inf",
        "v infinity 0 0",
    ] {
        let p = tmp.join("bad_v.obj");
        std::fs::write(&p, format!("{bad}\nv 1 0 0\nv 0 1 0\nf 1 2 3\n")).unwrap();
        let mut s = Scene::new();
        let err = obj::load_obj(&mut s, &p, None, 1.0, None).unwrap_err();
        assert!(matches!(err, obj::ObjError::Invalid(_)), "got {err:?}");
    }

    let overflow = tmp.join("overflow.obj");
    std::fs::write(&overflow, "v 1e308 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    let mut s = Scene::new();
    let err = obj::load_obj(&mut s, &overflow, None, 10.0, None).unwrap_err();
    assert!(matches!(err, obj::ObjError::Invalid(_)), "got {err:?}");
}

#[test]
fn test_non_finite_kd_is_refused() {
    let tmp = TmpDir::new();
    let obj_path = tmp.join("m.obj");
    std::fs::write(
        &obj_path,
        "mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl mat\nf 1 2 3\n",
    )
    .unwrap();

    for bad_kd in [
        "Kd NaN 0 0",
        "Kd 0 nan 0",
        "Kd inf 0 0",
        "Kd 0 0 -inf",
        "Kd 0 infinity 0",
    ] {
        std::fs::write(tmp.join("m.mtl"), format!("newmtl mat\n{bad_kd}\n")).unwrap();
        let mut s = Scene::new();
        let err = obj::load_obj(&mut s, &obj_path, None, 1.0, None).unwrap_err();
        assert!(matches!(err, obj::ObjError::Invalid(_)), "got {err:?}");
    }

    // Finite values outside 0..=1 remain accepted without clamping.
    std::fs::write(tmp.join("m.mtl"), "newmtl mat\nKd 1.5 -0.1 0.2\n").unwrap();
    let mut s = Scene::new();
    obj::load_obj(&mut s, &obj_path, None, 1.0, None).unwrap();
    let m = s.mesh();
    assert_eq!(
        m.face(m.face_ids()[0]).attrs.paint.color,
        Some([1.5, -0.1, 0.2])
    );
}

#[test]
fn test_foreign_encoded_obj_comments_still_suggest_unit_and_load() {
    let tmp = TmpDir::new();
    let p = tmp.join("latin1.obj");
    std::fs::write(
        &p,
        b"# pi\xe8ce caf\xe9\r\nv 0 0 0\r\nv 35000 0 0\r\nv 0 35000 0\r\nf 1 2 3\r\n",
    )
    .unwrap();
    assert_eq!(obj::suggest_unit(&p), "mm");
    let mut s = Scene::new();
    obj::load_obj(&mut s, &p, None, 0.001, None).unwrap();
    assert_eq!(s.mesh().faces.len(), 1);
    let (x, y) = xs_ys(&s);
    assert!((x - 35.0).abs() < 1e-6 && (y - 35.0).abs() < 1e-6);
}

#[test]
fn test_suggest_unit_streams_across_buffer_boundaries_and_final_line() {
    let tmp = TmpDir::new();
    let p = tmp.join("chunked.obj");
    // Pad past 128 KiB so vertex lines cross BufReader chunk boundaries,
    // and end with a vertex line that has no trailing newline.
    let mut body = "# ".to_string();
    body.push_str(&"x".repeat(70_000));
    body.push('\n');
    for i in 0..4000 {
        body.push_str(&format!("v {} 0 0\n", i % 10));
    }
    body.push_str("v 0 25000 0");
    std::fs::write(&p, body).unwrap();
    assert_eq!(obj::suggest_unit(&p), "mm");
}

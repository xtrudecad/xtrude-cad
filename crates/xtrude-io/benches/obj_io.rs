// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! OBJ export, unit suggestion and import timing on a ~200k-triangle UV sphere.

use criterion::{criterion_group, criterion_main, Criterion};
use glam::DVec3;
use xtrude_core::Mesh;
use xtrude_io::obj::{load_obj, save_obj, suggest_unit};
use xtrude_model::group::Group;
use xtrude_model::Scene;

/// A UV sphere of radius 1 m with `(rings - 1) * segments * 2` triangles,
/// split into two coloured halves so both `.obj` and `.mtl` material groups
/// are exercised.
fn sphere_scene(rings: usize, segments: usize) -> (Scene, usize) {
    let at = |r: usize, s: usize| {
        let th = std::f64::consts::PI * r as f64 / rings as f64;
        let ph = std::f64::consts::TAU * (s % segments) as f64 / segments as f64;
        DVec3::new(th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos())
    };
    let mut pos = Vec::with_capacity((rings - 1) * segments * 6);
    for r in 0..rings {
        for s in 0..segments {
            let (a, b, c, d) = (at(r, s), at(r + 1, s), at(r + 1, s + 1), at(r, s + 1));
            if r > 0 {
                pos.extend_from_slice(&[a, b, d]);
            }
            if r + 1 < rings {
                pos.extend_from_slice(&[b, c, d]);
            }
        }
    }
    let n_tris = pos.len() / 3;
    let mut mesh = Mesh::new();
    let (vobjs, ids) = mesh.bulk_weld(&pos);
    mesh.add_faces_welded(&vobjs, &ids, &vec![3; n_tris], &vec![1; n_tris], &[]);
    for f in mesh.face_ids() {
        if mesh.pos(mesh.face(f).outer[0]).z >= 0.0 {
            mesh.face_mut(f).attrs.paint.color = Some([0.85, 0.25, 0.15]);
        }
    }
    let mut scene = Scene::new();
    let id = scene.doc.add_mesh(mesh);
    scene.doc.groups.push(Group::new(id, Some("sphere")));
    (scene, n_tris)
}

fn bench_obj(c: &mut Criterion) {
    xtrude_model::settings::use_memory_store();
    let (scene, n_tris) = sphere_scene(320, 320);
    assert!(n_tris >= 200_000, "{n_tris} triangles");

    let dir = std::env::temp_dir().join(format!("xtrude-obj-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create bench temp dir");
    let export_path = dir.join("export.obj");
    let import_path = dir.join("import.obj");
    save_obj(&scene, &import_path).expect("seed import.obj");

    let mut g = c.benchmark_group("obj_io");
    g.sample_size(10);
    g.bench_function("save_200k", |b| {
        b.iter(|| {
            save_obj(&scene, &export_path).expect("save_obj");
        })
    });
    g.bench_function("suggest_unit_200k", |b| {
        b.iter(|| {
            assert_eq!(suggest_unit(&import_path), "m");
        })
    });
    g.bench_function("load_200k", |b| {
        b.iter(|| {
            let mut s = Scene::new();
            load_obj(&mut s, &import_path, None, 1.0, None).expect("load_obj");
        })
    });
    g.finish();

    let _ = std::fs::remove_dir_all(&dir);
}

criterion_group!(benches, bench_obj);
criterion_main!(benches);

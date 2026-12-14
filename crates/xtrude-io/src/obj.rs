// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! Wavefront OBJ import/export, with per-face colour as `.mtl` materials.
//!
//! Export: vertices de-duplicated by position, every face triangulated,
//! triangles grouped by their colour (`usemtl`). Import: polygons welded
//! and fused back into the faces they were exported from; a file made of
//! named parts arrives as a container of parts; big files become a
//! reference group.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use indexmap::{IndexMap, IndexSet};
use xtrude_core::attrs::{Back, FaceAttrs, Rgb};
use xtrude_core::fuse::{
    drop_smoothing_groups, fuse_coplanar_loops, soften_by_smoothing_group, soften_smooth_edges,
    Fused, Loop,
};
use xtrude_core::math::DMat4;
use xtrude_core::orient::{orient_outward, DEFAULT_SEED};
use xtrude_core::stable_json::round_exact;
use xtrude_core::stitch::run_stitch;
use xtrude_core::{DVec3, FaceId, Mesh};
use xtrude_model::group::Group;
use xtrude_model::i18n::tr;
use xtrude_model::scene::Scene;

use crate::meshexport::{export_names, world_faces, MaterialInfo, MaterialKey, DEFAULT_COLOR};
use crate::stl::MAX_FUSE_LOOPS;

/// Metres per file unit.
pub const OBJ_UNITS: [(&str, f64); 5] = [
    ("m", 1.0),
    ("cm", 0.01),
    ("mm", 0.001),
    ("in", 0.0254),
    ("ft", 0.3048),
];

/// Row-major 3×3 that stands a Y-up file up.
pub const Y_UP_TO_Z_UP: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0];

#[derive(Debug, thiserror::Error)]
pub enum ObjError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Invalid(String),
}

/// Progress callback: `(fraction, text)`.
pub type Progress<'a> = &'a mut dyn FnMut(f64, &str);

/// Write the scene as `path` (.obj) plus a sibling `.mtl`; face colours
/// become `Kd` materials.
pub fn save_obj(scene: &Scene, path: &Path) -> Result<(), ObjError> {
    let round6 = |v: f64| (v * 1e6).round_ties_even() as i64;
    let mut verts: Vec<DVec3> = Vec::new();
    let mut vindex: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut vidx = |p: DVec3| -> usize {
        // An integer key in 1e-6 units has no -0.0, so -0.0 and 0.0 merge.
        let (kx, ky, kz) = (round6(p.x), round6(p.y), round6(p.z));
        *vindex.entry((kx, ky, kz)).or_insert_with(|| {
            verts.push(DVec3::new(
                if kx == 0 { 0.0 } else { p.x },
                if ky == 0 { 0.0 } else { p.y },
                if kz == 0 { 0.0 } else { p.z },
            ));
            verts.len() // OBJ indices are 1-based
        })
    };
    let mut materials: IndexMap<MaterialKey, MaterialInfo> = IndexMap::new();
    let mut groups: IndexMap<MaterialKey, Vec<[usize; 3]>> = IndexMap::new();
    for face in world_faces(scene, false) {
        let col = face.attrs.paint.color.unwrap_or(DEFAULT_COLOR);
        let key = MaterialKey {
            color: col,
            opacity: None,
        };
        let info = materials
            .entry(key.clone())
            .or_insert_with(|| MaterialInfo {
                color: col,
                opacity: None,
                mat: None,
            });
        if info.mat.is_none() {
            if let Some(m) = face.attrs.paint.mat.as_ref().filter(|m| !m.is_empty()) {
                info.mat = Some(m.clone());
            }
        }
        for t in &face.tris {
            let tri = [vidx(t[0]), vidx(t[1]), vidx(t[2])];
            groups.entry(key.clone()).or_default().push(tri);
        }
    }
    let used: IndexMap<MaterialKey, MaterialInfo> = groups
        .keys()
        .map(|k| (k.clone(), materials[k].clone()))
        .collect();
    let names = export_names(&used);
    let mtl_path = path.with_extension("mtl");
    {
        let mut mtl = BufWriter::new(File::create(&mtl_path)?);
        for k in groups.keys() {
            let [r, g, b] = used[k].color;
            writeln!(mtl, "newmtl {}\nKd {r:.4} {g:.4} {b:.4}\n", names[k])?;
        }
        mtl.flush()?;
    }
    let mtl_name = mtl_path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let mut out = BufWriter::with_capacity(64 * 1024, File::create(path)?);
    writeln!(out, "# Xtrude CAD OBJ export\nmtllib {mtl_name}")?;
    for p in &verts {
        writeln!(out, "v {:.6} {:.6} {:.6}", p.x, p.y, p.z)?;
    }
    for (k, tris) in &groups {
        writeln!(out, "usemtl {}", names[k])?;
        for t in tris {
            writeln!(out, "f {} {} {}", t[0], t[1], t[2])?;
        }
    }
    out.flush()?;
    Ok(())
}

/// Material name → `Kd` colour, from a `.mtl` file (a `map_Kd` image is not
/// imported: a textured material keeps its `Kd` colour).
fn parse_mtl(path: &Path) -> Result<HashMap<String, Option<Rgb>>, ObjError> {
    let mut mats = HashMap::new();
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(mats);
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut current: Option<String> = None;
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }
        if parts[0] == "newmtl" {
            let name = parts.get(1).copied().unwrap_or("").to_string();
            mats.insert(name.clone(), None);
            current = Some(name);
        } else if let Some(cur) = &current {
            if parts[0] == "Kd" && parts.len() >= 4 {
                let c = |i: usize| -> Result<f64, ObjError> {
                    parts[i]
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| ObjError::Invalid(format!("bad Kd value {:?}", parts[i])))
                };
                mats.insert(cur.clone(), Some([c(1)?, c(2)?, c(3)?]));
            }
        }
    }
    Ok(mats)
}

/// The unit an OBJ was most likely written in, from its own size: over
/// 20000 units across is millimetres, over 200 centimetres, else metres.
pub fn suggest_unit(path: &Path) -> &'static str {
    let Ok(file) = File::open(path) else {
        return "m";
    };
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut carry = Vec::with_capacity(128);
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut has_vert = false;
    let mut scan_line = |line: &[u8]| -> bool {
        if matches!(line.first(), Some(&b) if b.is_ascii() && b != b'v' && !(b as char).is_whitespace())
        {
            return true;
        }
        let text = String::from_utf8_lossy(line);
        let mut words = text.split_whitespace();
        if words.next() != Some("v") {
            return true;
        }
        let (Some(sx), Some(sy), Some(sz)) = (words.next(), words.next(), words.next()) else {
            return true;
        };
        let (Ok(x), Ok(y), Ok(z)) = (sx.parse::<f64>(), sy.parse::<f64>(), sz.parse::<f64>())
        else {
            return false;
        };
        let coords = [x, y, z];
        if !coords.iter().all(|v| v.is_finite()) {
            return true;
        }
        for (k, v) in coords.into_iter().enumerate() {
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
        has_vert = true;
        true
    };
    loop {
        let chunk = match reader.fill_buf() {
            Ok([]) => break,
            Ok(c) => c,
            Err(_) => return "m",
        };
        let len = chunk.len();
        let mut rest = chunk;
        if !carry.is_empty() {
            if let Some(nl) = rest.iter().position(|&b| b == b'\n') {
                carry.extend_from_slice(&rest[..nl]);
                if !scan_line(&carry) {
                    return "m";
                }
                carry.clear();
                rest = &rest[nl + 1..];
            } else {
                carry.extend_from_slice(rest);
                reader.consume(len);
                continue;
            }
        }
        if let Some(last_nl) = rest.iter().rposition(|&b| b == b'\n') {
            for line in rest[..last_nl].split(|&b| b == b'\n') {
                if !scan_line(line) {
                    return "m";
                }
            }
            carry.extend_from_slice(&rest[last_nl + 1..]);
        } else {
            carry.extend_from_slice(rest);
        }
        reader.consume(len);
    }
    if !carry.is_empty() && !scan_line(&carry) {
        return "m";
    }
    let span = if has_vert {
        (0..3).map(|k| hi[k] - lo[k]).fold(f64::MIN, f64::max)
    } else {
        0.0
    };
    if span > 20000.0 {
        "mm"
    } else if span > 200.0 {
        "cm"
    } else {
        "m"
    }
}

struct Pending {
    loop_: Vec<DVec3>,
    color: Option<Rgb>,
    smooth: i64,
    piece: usize,
}

fn non_default_color(color: Rgb) -> Option<Rgb> {
    let r4 = |c: Rgb| c.map(|v| round_exact(v, 4));
    (r4(color) != r4(DEFAULT_COLOR)).then_some(color)
}

fn face_attrs(color: Option<Rgb>, smooth: i64) -> Option<FaceAttrs> {
    let mut a = FaceAttrs::default();
    if smooth != 0 {
        a.smooth = Some(smooth.to_string());
    }
    if let Some(color) = color {
        a.paint.color = Some(color);
        a.back = Some(Back::Mirror);
    }
    if a.is_empty() {
        None
    } else {
        Some(a)
    }
}

/// Add `fuse_coplanar_loops` output to `mesh`.
pub fn add_fused(mesh: &mut Mesh, fused: Vec<Fused>) {
    for (outer, holes, attrs, _originals) in fused {
        let f = mesh.add_face(&outer, &holes);
        if let Some(a) = attrs {
            mesh.face_mut(f).attrs.update(&a);
        }
    }
}

pub fn tidy_blender_name(name: &str) -> String {
    let mut out = name.to_string();
    if let Some((head, tail)) = name.rsplit_once('_') {
        // a capitalised word, optionally with a copy number: Cube, Cube.007
        let (word, num) = match tail.split_once('.') {
            Some((w, n)) => (w, Some(n)),
            None => (tail, None),
        };
        let word_ok = word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && word.chars().all(|c| c.is_ascii_alphabetic());
        let num_ok = num.is_none_or(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if !head.is_empty() && word_ok && num_ok {
            out = head.to_string();
        }
    }
    // strip trailing (.ddd)+
    let mut s = out.as_str();
    loop {
        let b = s.as_bytes();
        if b.len() >= 4 && b[b.len() - 4] == b'.' && b[b.len() - 3..].iter().all(u8::is_ascii_digit)
        {
            s = &s[..s.len() - 4];
        } else {
            break;
        }
    }
    let trimmed = s.trim();
    if trimmed.is_empty() {
        out
    } else {
        trimmed.to_string()
    }
}

fn piece_name(key: &(String, String), number: usize) -> String {
    let (obj_name, group_name) = key;
    let raw = if group_name.is_empty() {
        obj_name
    } else {
        group_name
    };
    let name = tidy_blender_name(raw.trim());
    if name.is_empty() {
        return tr("Part {n}", &[("n", &number)]);
    }
    if !name.chars().any(char::is_alphabetic) {
        return tr("Part {n}", &[("n", &name)]);
    }
    name
}

fn finish_mesh(mesh: &mut Mesh) {
    soften_by_smoothing_group(mesh, 0.17);
    soften_smooth_edges(mesh, 0.85);
    drop_smoothing_groups(mesh);
}

fn pieces_group(
    scene: &mut Scene,
    stem: &str,
    piece_keys: &IndexSet<(String, String)>,
    by_piece: &[Vec<&Pending>],
    tick: &mut dyn FnMut(f64, &str),
) -> Group {
    let mut kids = Vec::new();
    let n = piece_keys.len().max(1);
    for (k, (key, items)) in piece_keys.iter().zip(by_piece).enumerate() {
        let k = k + 1;
        tick(0.5 + 0.45 * k as f64 / n as f64, "Building the model…");
        let raw: Vec<Loop> = items
            .iter()
            .map(|p| (p.loop_.clone(), face_attrs(p.color, p.smooth)))
            .collect();
        let mut mesh = Mesh::new();
        add_fused(&mut mesh, fuse_coplanar_loops(&raw, 0.99999, false));
        if mesh.faces.is_empty() {
            continue;
        }
        finish_mesh(&mut mesh);
        let id = scene.doc.add_mesh(mesh);
        let mut kid = Group::new(id, Some(&piece_name(key, k)));
        kid.xform = Some(DMat4::IDENTITY);
        kid.component = false; // a part is a group inside the component
        kids.push(kid);
    }
    let own = scene.doc.add_mesh(Mesh::new());
    let mut container = Group::new(own, Some(stem));
    container.adopt(kids);
    container
}

/// Add the faces of a Wavefront OBJ to `scene` (the caller wraps it for
/// undo). `scale` is metres per file unit; `matrix` an optional row-major
/// 3×3 applied after it (e.g. [`Y_UP_TO_Z_UP`]).
pub fn load_obj(
    scene: &mut Scene,
    path: &Path,
    mut progress: Option<Progress<'_>>,
    scale: f64,
    matrix: Option<[f64; 9]>,
) -> Result<(), ObjError> {
    let mut tick = |f: f64, t: &str| {
        if let Some(p) = progress.as_mut() {
            p(f, t);
        }
    };
    tick(0.05, "Reading file…");
    let mut pending: Vec<Pending> = Vec::new();
    let mut piece_keys: IndexSet<(String, String)> = IndexSet::new();
    {
        let raw = std::fs::read(path)?;
        let text = String::from_utf8_lossy(&raw);
        let mut verts: Vec<DVec3> = Vec::new();
        let mut materials: HashMap<String, Option<Rgb>> = HashMap::new();
        let mut current_color: Option<Rgb> = None;
        let mut current_smooth = 0i64;
        let (mut current_o, mut current_g) = (String::new(), String::new());
        let mut current_piece: Option<usize> = None;
        let num = |s: &str| -> Result<f64, ObjError> {
            let v: f64 = s.parse().map_err(|_| {
                ObjError::Invalid(format!("could not convert string to float: {s:?}"))
            })?;
            if !v.is_finite() {
                return Err(ObjError::Invalid(format!(
                    "non-finite vertex coordinate: {s:?}"
                )));
            }
            Ok(v)
        };
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let Some(kw) = words.next() else {
                continue;
            };
            match kw {
                "v" => {
                    let (Some(sx), Some(sy), Some(sz)) = (words.next(), words.next(), words.next())
                    else {
                        return Err(ObjError::Invalid(format!(
                            "vertex line too short: {line:?}"
                        )));
                    };
                    let (mut x, mut y, mut z) =
                        (num(sx)? * scale, num(sy)? * scale, num(sz)? * scale);
                    if let Some(m) = matrix {
                        (x, y, z) = (
                            m[0] * x + m[1] * y + m[2] * z,
                            m[3] * x + m[4] * y + m[5] * z,
                            m[6] * x + m[7] * y + m[8] * z,
                        );
                    }
                    if ![x, y, z].iter().all(|v| v.is_finite()) {
                        return Err(ObjError::Invalid(format!(
                            "non-finite vertex coordinate: {line:?}"
                        )));
                    }
                    verts.push(DVec3::new(x, y, z));
                }
                "mtllib" => {
                    if let Some(name) = words.next() {
                        materials = parse_mtl(&path.with_file_name(name))?;
                    }
                }
                "usemtl" => {
                    current_color = words
                        .next()
                        .and_then(|n| materials.get(n))
                        .copied()
                        .flatten()
                        .and_then(non_default_color);
                }
                "o" => {
                    current_o = words.collect::<Vec<_>>().join(" ");
                    current_g.clear();
                    current_piece = None;
                }
                "g" => {
                    current_g = words.collect::<Vec<_>>().join(" ");
                    current_piece = None;
                }
                "s" => {
                    let v = words
                        .next()
                        .map(str::to_lowercase)
                        .unwrap_or_else(|| "off".into());
                    current_smooth = if !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()) {
                        v.parse().unwrap_or(0)
                    } else {
                        0
                    };
                }
                "f" => {
                    let mut loop_ = Vec::with_capacity(4);
                    let mut ok = true;
                    for tok in words {
                        match tok.split('/').next().unwrap_or("").parse::<i64>() {
                            Ok(raw_idx) => {
                                let i = if raw_idx > 0 {
                                    raw_idx - 1
                                } else {
                                    verts.len() as i64 + raw_idx
                                };
                                if 0 <= i && (i as usize) < verts.len() {
                                    loop_.push(verts[i as usize]);
                                } else {
                                    ok = false;
                                    break;
                                }
                            }
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok && loop_.len() >= 3 {
                        let piece = *current_piece.get_or_insert_with(|| {
                            piece_keys
                                .insert_full((current_o.clone(), current_g.clone()))
                                .0
                        });
                        pending.push(Pending {
                            loop_,
                            color: current_color,
                            smooth: current_smooth,
                            piece,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    if piece_keys.len() > 1 {
        let mut by_piece: Vec<Vec<&Pending>> = vec![Vec::new(); piece_keys.len()];
        for p in &pending {
            by_piece[p.piece].push(p);
        }
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let g = pieces_group(scene, &stem, &piece_keys, &by_piece, &mut tick);
        scene.doc.groups.push(g);
        scene.version += 1;
        tick(1.0, "Done");
        return Ok(());
    }

    if pending.len() > MAX_FUSE_LOOPS {
        let raw: Vec<Loop> = pending
            .into_iter()
            .map(|p| (p.loop_, face_attrs(p.color, p.smooth)))
            .collect();
        tick(0.5, "Merging coplanar faces…");
        let fused = fuse_coplanar_loops(&raw, 0.99999, false);
        drop(raw);
        let n = fused.len().max(1);
        let mut target = Mesh::new();
        for (k, (outer, holes, attrs, _originals)) in fused.into_iter().enumerate() {
            if k % 8192 == 0 {
                tick(0.6 + 0.3 * k as f64 / n as f64, "Building the model…");
            }
            let f = target.add_face(&outer, &holes);
            if let Some(a) = attrs {
                target.face_mut(f).attrs.update(&a);
            }
        }
        tick(0.92, "Smoothing edges…");
        finish_mesh(&mut target);
        let id = scene.doc.add_mesh(target);
        scene.doc.groups.push(Group::new(id, None));
        scene.version += 1;
        tick(1.0, "Done");
        return Ok(());
    }

    let mut seed: Vec<DVec3> = Vec::new();
    let mut new_faces: HashSet<FaceId> = HashSet::new();
    {
        let target = scene.mesh_mut();
        for p in &pending {
            let f = target.add_face(&p.loop_, &[]);
            new_faces.insert(f);
            if let Some(a) = face_attrs(p.color, p.smooth) {
                target.face_mut(f).attrs.update(&a);
            }
            seed.extend(p.loop_.iter().copied());
        }
        run_stitch(target, &seed, Some(&mut new_faces), true, true);
        orient_outward(target, DEFAULT_SEED, None);
        soften_by_smoothing_group(target, 0.17);
        drop_smoothing_groups(target);
    }
    scene.version += 1;
    Ok(())
}

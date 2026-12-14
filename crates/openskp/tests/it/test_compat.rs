// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2024-2026 Ahsan Mehmood
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! Classic and VFF format compatibility tests (OpenSKP v1.8.0: #514, #551,
//! #284, #377, #396, #486, #534).

use std::io::{Cursor, Write};

use openskp::container;
use openskp::legacy::{reanchor_on_string_marker, Archive, Cursor as LegacyCursor};
use openskp::SkpModel;

fn tlv(tag: [u8; 2], payload: &[u8]) -> Vec<u8> {
    let mut out = tag.to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn mfc_str(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = vec![0xFF, 0xFE, 0xFF];
    assert!(units.len() < 0xFF);
    out.push(units.len() as u8);
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn mfc_class_decl(schema: u16, name: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFF];
    out.extend_from_slice(&schema.to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out
}

fn vff_file(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = container::MAGIC.to_vec();
    out.extend(utf16("SketchUp Model"));
    out.extend(b"\xFF\xFE\xFF\x0E");
    out.extend(utf16("{24.0.484}"));
    let mut zip = Cursor::new(Vec::new());
    let mut w = zip::ZipWriter::new(&mut zip);
    for (name, data) in entries {
        w.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
    out.extend(zip.into_inner());
    out
}

fn classic_header(ver_str: &str) -> Vec<u8> {
    let mut out = container::MAGIC.to_vec();
    out.extend(utf16("SketchUp Model"));
    out.extend(b"\xFF\xFE\xFF\x0E");
    out.extend(utf16(ver_str));
    out.extend_from_slice(b"CVersionMap");
    out.extend_from_slice(&[0u8; 16]);
    out
}

fn mfc_layer_body(ver: i64, name: &str, rgba: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    if ver >= 4 {
        // preamble: null attr container + (pid mask 0 on v17+)
        out.extend_from_slice(&0u16.to_le_bytes());
        if ver >= 17 {
            out.push(0);
        }
    }
    out.extend(mfc_str(name));
    // flags bytes (hidden = 0)
    out.extend_from_slice(if ver >= 17 { &[0, 0, 0, 0] } else { &[0, 0, 0] });
    out.extend(mfc_str(&format!("Layer_{name}")));
    // flags u16 (0 = plain colour)
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&rgba);
    out.extend(mfc_str(""));
    out.extend(vec![0u8; if ver < 4 { 17 } else { 21 }]);
    out
}

fn mfc_line_style_body(ver: i64, name: &str, pattern: &str) -> Vec<u8> {
    let mut out = Vec::new();
    // 2019 writes entity preamble twice; 2020 writes it once.
    let preambles = if ver < 20 { 2 } else { 1 };
    for _ in 0..preambles {
        out.extend_from_slice(&0u16.to_le_bytes());
        if ver >= 17 {
            out.push(0);
        }
    }
    out.extend(mfc_str(name));
    out.extend(mfc_str(pattern));
    for v in [1.0f64, 0.0, 0.0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

#[test]
fn vff_excludes_tag_colour_records_but_keeps_real_layer_named_materials() {
    let tag_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="Layer_Wall" colorRed="10" colorGreen="20" colorBlue="30"/>
</materialDocument>"#;
    let user_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="Layer_Paint" colorRed="200" colorGreen="100" colorBlue="50"/>
</materialDocument>"#;
    // C832 material-manager entry referencing folder "Layer_Paint" (id 42).
    let dc05 = tlv([0xDC, 0x05], &tlv([0xDE, 0x05], &[42]));
    let d007 = tlv([0xD0, 0x07], &dc05);
    let cc32 = tlv([0xCC, 0x32], b"Layer_Paint");
    let c832 = tlv([0xC8, 0x32], &[d007, cc32].concat());
    let model_dat = tlv([0xF4, 0x01], &c832);

    let file = vff_file(&[
        ("materials/Layer_Wall/material.xml", tag_xml),
        ("materials/Layer_Paint/material.xml", user_xml),
        ("model.dat", &model_dat),
    ]);
    let model = SkpModel::from_parsed(openskp::full_parse_bytes(file).unwrap());
    // Only the real user material is in model.materials (#551).
    let mat_names: Vec<&str> = model.materials.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(mat_names, vec!["Layer_Paint"]);
    // The tag colour record still populates the layer colour.
    let wall = model.layers.iter().find(|l| l.name == "Wall").unwrap();
    assert_eq!((wall.color_r, wall.color_g, wall.color_b), (10, 20, 30));
}

#[test]
fn classic_2019_and_2020_tag_line_styles_keep_slots_aligned() {
    for (ver, ver_str) in [(19, "{19.0.685}"), (20, "{20.0.363}")] {
        let mut buf = classic_header(ver_str);
        // Zero-material prefix: 4-byte unknown + 1-byte v17 pad + u32 layer_count = 3.
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.push(0);
        buf.extend_from_slice(&3u32.to_le_bytes());

        // Suppose base = 10:
        // slot 10 = CLayer class, slot 11 = Layer0
        // slot 12 = CCustomLineStyle class, slot 13 = Dash style
        // slot 14 = Dashed1 (uses class-ref 0x8000 | 12 -> slot 15 = Dotted style)
        // slot 16 = Dashed2 (uses back-ref 13 to Dash style)
        buf.extend(mfc_class_decl(1, "CLayer"));
        buf.extend(mfc_layer_body(ver, "Layer0", [100, 100, 100, 255]));
        // Inline new-class CCustomLineStyle right after Layer0
        buf.extend(mfc_class_decl(1, "CCustomLineStyle"));
        buf.extend(mfc_line_style_body(ver, "Dash", "12.0, -6.0"));

        // Second layer via class-ref to CLayer (slot 10)
        buf.extend_from_slice(&(0x8000u16 | 10).to_le_bytes());
        buf.extend(mfc_layer_body(ver, "Dashed1", [200, 0, 0, 255]));
        // Inline class-ref to CCustomLineStyle (slot 12)
        buf.extend_from_slice(&(0x8000u16 | 12).to_le_bytes());
        buf.extend(mfc_line_style_body(ver, "Dot", "2.0, -4.0"));

        // Third layer via class-ref to CLayer (slot 10)
        buf.extend_from_slice(&(0x8000u16 | 10).to_le_bytes());
        buf.extend(mfc_layer_body(ver, "Dashed2", [0, 200, 0, 255]));
        // Back-ref to Dash style (slot 13)
        buf.extend_from_slice(&13u16.to_le_bytes());

        // Definition-list anchor: back-ref to Layer0 (slot 11)
        buf.extend_from_slice(&11u16.to_le_bytes());
        // def_count = 0, root_count = 0
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());

        let parsed = openskp::full_parse_bytes(buf)
            .unwrap_or_else(|e| panic!("v{ver} line style file failed: {e}"));
        let model = SkpModel::from_parsed(parsed);
        let names: Vec<&str> = model.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, vec!["Layer0", "Dashed1", "Dashed2"], "v{ver}");
    }
}

#[test]
fn classic_sketchup_3_zero_material_file_opens() {
    let mut buf = classic_header("{3.0.100}");
    // SketchUp 3 zero-material header: 4 bytes before CLayer, no layer count.
    buf.extend_from_slice(&0u32.to_le_bytes());
    // Suppose base = 5: slot 5 = CLayer class, slot 6 = Layer0.
    buf.extend(mfc_class_decl(1, "CLayer"));
    buf.extend(mfc_layer_body(3, "Layer0", [128, 128, 128, 255]));
    // Anchor back-ref to Layer0 (slot 6), def_count = 0, root_count = 0.
    buf.extend_from_slice(&6u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
    assert_eq!(model.layers.len(), 1);
    assert_eq!(model.layers[0].name, "Layer0");
}

#[test]
fn classic_empty_2020_model_with_filler_opens() {
    let mut buf = classic_header("{20.0.363}");
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.push(0);
    buf.extend_from_slice(&1u32.to_le_bytes());
    // base = 10: slot 10 = CLayer class, slot 11 = Layer0
    buf.extend(mfc_class_decl(1, "CLayer"));
    buf.extend(mfc_layer_body(20, "Layer0", [136, 136, 136, 255]));
    // Anchor back-ref to Layer0 (slot 11)
    buf.extend_from_slice(&11u16.to_le_bytes());
    // v20 filler right where def_count would be: triggers def_count > 1_000_000,
    // followed by empty string record (FF FE FF 00) + 13 zero bytes + root_count 0.
    buf.extend_from_slice(&[0xFF, 0xFE, 0xFF, 0x00]);
    buf.extend_from_slice(&[0u8; 13]);
    buf.extend_from_slice(&0u32.to_le_bytes());

    let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
    assert_eq!(model.layers.len(), 1);
    assert!(model.definitions.is_empty());
    assert!(model.root.faces.is_empty());
}

#[test]
fn classic_c_api_null_layer_entry_is_skipped_in_base_probe() {
    let mut buf = classic_header("{20.0.363}");
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.push(0);
    // layer_count = 2, with a null separator entry (u16 0) after Layer0
    buf.extend_from_slice(&2u32.to_le_bytes());
    // base = 10: slot 10 = CLayer class, slot 11 = Layer0
    buf.extend(mfc_class_decl(1, "CLayer"));
    buf.extend(mfc_layer_body(20, "Layer0", [136, 136, 136, 255]));
    // Null entry in layer list (C API 2019/2020)
    buf.extend_from_slice(&0u16.to_le_bytes());
    // Anchor back-ref to Layer0 (slot 11)
    buf.extend_from_slice(&11u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
    assert_eq!(model.layers.len(), 1);
    assert_eq!(model.layers[0].name, "Layer0");
}

#[test]
fn classic_slot_534_def_count_matching_layer_slot_is_not_eaten() {
    // Two layers at slots 11 and 12 (base 10). Right after Layer1's tail sit:
    //   <anchor = 11 (u16)> <def_count = 12 (u32, low u16 == slot 12!)> <CComponentDefinition>
    // Before #534, skip_clayer_parent_ref saw two CLayer slots (11, 12) and
    // consumed the anchor u16 as a parent back-ref!
    let mut buf = Vec::new();
    buf.extend_from_slice(&11u16.to_le_bytes()); // anchor
    buf.extend_from_slice(&12u32.to_le_bytes()); // def_count == 12 (matches Layer1 slot)
    buf.extend(mfc_class_decl(1, "CComponentDefinition"));

    // Read a synthetic archive where slot 11 and slot 12 are CLayer objects.
    let mut full = Vec::new();
    full.extend(mfc_class_decl(1, "CLayer"));
    full.extend(mfc_layer_body(18, "Layer0", [1, 2, 3, 255]));
    full.extend_from_slice(&(0x8000u16 | 10).to_le_bytes());
    full.extend(mfc_layer_body(18, "Layer1", [4, 5, 6, 255]));
    let anchor_pos = full.len();
    full.extend_from_slice(&buf);

    let mut ar = Archive::new(&full, 18);
    ar.next_slot = 10;
    ar.walk_base = 10;
    let mut cur = LegacyCursor::new(&full, 0);
    ar.read_object(&mut cur, Some("CLayer")).unwrap();
    ar.read_object(&mut cur, Some("CLayer")).unwrap();
    // Cursor must remain right at `anchor_pos` (NOT +2).
    assert_eq!(cur.pos, anchor_pos);
}

#[test]
fn reanchor_on_string_marker_searches_both_directions() {
    // Exact match at offset 10 + 16 = 26
    let mut buf = vec![0u8; 40];
    buf[26..29].copy_from_slice(b"\xFF\xFE\xFF");
    assert_eq!(reanchor_on_string_marker(&buf, 10), 10);
    // Shorter prefix (-2): cursor at 12, marker at 26 -> returns 10
    assert_eq!(reanchor_on_string_marker(&buf, 12), 10);
    // Longer prefix (+2): cursor at 8, marker at 26 -> returns 10
    assert_eq!(reanchor_on_string_marker(&buf, 8), 10);
    // Out of range (>4 bytes off) -> unchanged
    assert_eq!(reanchor_on_string_marker(&buf, 2), 2);
}

#[test]
fn vff_scene_without_camera_is_kept() {
    // 6F54 -> 6F55 ("NoCam"), 7150 (hidden layer id 7), no 714A camera record.
    let head = tlv([0x54, 0x6F], &tlv([0x55, 0x6F], b"NoCam"));
    let hidden = tlv([0x50, 0x71], &[1, 7]);
    let page = tlv([0x48, 0x71], &[head, hidden].concat());
    let list = tlv([0x61, 0x6D], &page);
    let pages_wrap = tlv([0x60, 0x6D], &list);
    let pages_rec = tlv([0x07, 0x02], &pages_wrap);
    let model_dat = tlv([0xF4, 0x01], &pages_rec);

    let file = vff_file(&[("model.dat", &model_dat)]);
    let parsed = openskp::full_parse_bytes(file).unwrap();
    assert_eq!(parsed.pages.len(), 1);
    assert_eq!(parsed.pages[0].name, "NoCam");
    assert_eq!(parsed.pages[0].eye, None);
    assert_eq!(parsed.pages[0].target, None);
    assert_eq!(parsed.pages[0].hidden_layer_ids, vec![7]);
}

#[test]
fn vff_definition_kind_sets_is_group_and_is_image() {
    let make_def = |id: u8, name: &str, kind: u8| {
        let dc05 = tlv([0xDC, 0x05], &tlv([0xDE, 0x05], &[id]));
        let d007 = tlv([0xD0, 0x07], &dc05);
        let name_node = tlv([0x7E, 0x15], name.as_bytes());
        let kind_node = tlv([0x83, 0x15], &[kind]);
        tlv([0x7C, 0x15], &[d007, name_node, kind_node].concat())
    };
    let defs = [
        make_def(1, "Comp", 0),
        make_def(2, "Grp", 1),
        make_def(3, "Img", 2),
    ]
    .concat();
    let f901 = tlv([0xF9, 0x01], &tlv([0x70, 0x17], &tlv([0x71, 0x17], &defs)));
    let model_dat = tlv([0xF4, 0x01], &f901);

    let file = vff_file(&[("model.dat", &model_dat)]);
    let model = SkpModel::from_parsed(openskp::full_parse_bytes(file).unwrap());
    let comp = &model.definitions[&Some(1)];
    let grp = &model.definitions[&Some(2)];
    let img = &model.definitions[&Some(3)];
    assert!(!comp.is_group && !comp.is_image);
    assert!(grp.is_group && !grp.is_image);
    assert!(!img.is_group && img.is_image);
}

#[test]
fn classic_styles_and_resolved_dimensions_on_fixtures() {
    let blank = openskp::SkpFile::open(crate::common::fixture("blank_v17.skp"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(!blank.styles.is_empty());
    assert!(blank.styles[0].front_color.is_some());
    assert!(blank.styles[0].back_color.is_some());

    // #840 resolves the 2 previously unresolved classic dimensions (26 -> 28).
    let capilla = openskp::SkpFile::open(crate::common::fixture("capilla_quiroz_v17.skp"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(capilla.dimensions.len(), 28);
    assert!(capilla
        .dimensions
        .iter()
        .all(|d| d.a.is_some() && d.b.is_some()));
}

fn mfc_dib_body(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1u32.to_le_bytes()); // subtype
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn mfc_camera_body(ver: i64) -> Vec<u8> {
    let mut out = vec![0u8; 137];
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend(mfc_str(""));
    out.extend(vec![0u8; if ver >= 6 { 33 } else { 10 }]);
    out
}

fn mfc_page_camera_body(eye: [f64; 3], target: [f64; 3], up: [f64; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in [eye, target, up] {
        for c in p {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    out.extend_from_slice(&1.0f64.to_le_bytes());
    out.extend_from_slice(&1000.0f64.to_le_bytes());
    out.push(1); // perspective
    out.extend_from_slice(&35.0f64.to_le_bytes()); // fov
    out.extend_from_slice(&0.0f64.to_le_bytes()); // ortho_height
    out.extend(vec![0u8; 137 - 105]);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend(mfc_str(""));
    out.extend(vec![0u8; 33]);
    out
}

fn mfc_texture_tail(fname: &str, rgba: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&10.0f64.to_le_bytes()); // w
    out.extend_from_slice(&10.0f64.to_le_bytes()); // h
    out.extend(mfc_str(fname));
    out.extend_from_slice(&rgba);
    out.push(0);
    out.extend_from_slice(&rgba);
    out.extend(mfc_str(""));
    out.extend_from_slice(&[0u8; 8]); // blob
    out.extend_from_slice(&1.0f64.to_le_bytes()); // opacity
    out.push(0); // use_opacity
    out
}

fn mfc_minimal_def(ver: i64, name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    // preamble: null attrs (+ pid 0 on v17+)
    out.extend_from_slice(&0u16.to_le_bytes());
    if ver >= 17 {
        out.push(0);
    }
    let base_len = if ver >= 17 {
        22
    } else if ver >= 5 {
        20
    } else if ver >= 4 {
        19
    } else {
        13
    };
    out.extend(vec![0u8; base_len]);
    out.extend_from_slice(&0u32.to_le_bytes()); // nlayers = 0
    out.extend_from_slice(&0u16.to_le_bytes()); // decl
    out.extend_from_slice(&0u32.to_le_bytes()); // unknown u32
    out.extend_from_slice(&0u32.to_le_bytes()); // entity count = 0
    out.extend_from_slice(&0u32.to_le_bytes()); // nrel = 0
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0x11u8; 16]); // guid
    out.extend(mfc_str(name));
    out.extend(mfc_str(""));
    out.extend(mfc_str(""));
    out.extend_from_slice(&0u32.to_le_bytes()); // timestamp
    out.extend_from_slice(&[0u8; 12]); // gap (is_group = 0)
                                       // CThumbnail
    out.extend(mfc_class_decl(1, "CThumbnail"));
    out.extend_from_slice(&0u16.to_le_bytes());
    if ver >= 17 {
        out.push(0);
    }
    out.extend(mfc_class_decl(5, "CCamera"));
    out.extend(mfc_camera_body(ver));
    if ver >= 6 {
        out.extend_from_slice(&0u16.to_le_bytes()); // null CDib
    }
    out
}

#[test]
fn classic_sketchup_4_and_5_definitions_textures_and_instances_open() {
    // SketchUp 4: 19-byte def base, thumbnail without CDib, 7-byte drawbase,
    // unnamed instance (no name string).
    {
        let mut buf = classic_header("{4.0.100}");
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        // layer_count = 1 (base = 10: 10=CLayer, 11=Layer0)
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend(mfc_class_decl(1, "CLayer"));
        buf.extend(mfc_layer_body(4, "Layer0", [100, 100, 100, 255]));
        // anchor -> slot 11
        buf.extend_from_slice(&11u16.to_le_bytes());
        // def_count = 1: slot 12=CComponentDefinition cls, slot 13=def,
        // 14=CThumbnail cls, 15=thumb, 16=CCamera cls, 17=cam
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend(mfc_class_decl(1, "CComponentDefinition"));
        buf.extend(mfc_minimal_def(4, "V4Part"));
        // root_count = 1: CComponentInstance with 7-byte drawbase, no name string
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend(mfc_class_decl(1, "CComponentInstance"));
        buf.extend_from_slice(&0u16.to_le_bytes()); // null attrs
        buf.extend_from_slice(&[0u8; 7]); // v4 drawbase = 7 bytes
        buf.extend_from_slice(&0u16.to_le_bytes()); // layer id 0
        buf.extend_from_slice(&13u16.to_le_bytes()); // def backref (slot 13)
        for v in [
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0f64,
        ] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.extend_from_slice(&[0u8; 16]); // pre-2014 guid

        let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
        assert_eq!(model.definitions.len(), 1);
        assert_eq!(model.root.instances.len(), 1);
        assert_eq!(model.root.instances[0].name, "");
    }

    // SketchUp 5: inline texture DIB (pre-v6, no CDib tag), thumbnail without
    // CDib, named instance (8-byte drawbase).
    {
        let mut buf = classic_header("{5.0.100}");
        // mat_count = 1 (base = 10: 10=CMaterial cls, 11=TexMat, 12=CLayer cls, 13=Layer0)
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend(mfc_class_decl(1, "CMaterial"));
        buf.extend_from_slice(&0u16.to_le_bytes()); // null attrs
        buf.extend(mfc_str("V5Tex"));
        buf.extend_from_slice(&1u16.to_le_bytes()); // texflag = 1 (textured)
        buf.extend(mfc_dib_body(b"\x89PNG\r\n\x1a\nV5"));
        buf.extend(mfc_texture_tail("v5.png", [10, 20, 30, 255]));
        // layer list header (u32 + u32 layer_count = 1)
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend(mfc_class_decl(1, "CLayer"));
        buf.extend(mfc_layer_body(5, "Layer0", [100, 100, 100, 255]));
        // anchor -> Layer0 (slot 13)
        buf.extend_from_slice(&13u16.to_le_bytes());
        // def_count = 1: slot 14=def cls, 15=def
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend(mfc_class_decl(1, "CComponentDefinition"));
        buf.extend(mfc_minimal_def(5, "V5Part"));
        // root_count = 1: named instance
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend(mfc_class_decl(1, "CComponentInstance"));
        buf.extend_from_slice(&0u16.to_le_bytes()); // null attrs
        buf.extend_from_slice(&[0u8; 8]); // v5 drawbase = 8 bytes
        buf.extend_from_slice(&0u16.to_le_bytes()); // layer id 0
        buf.extend_from_slice(&15u16.to_le_bytes()); // def backref (slot 15)
        for v in [
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0f64,
        ] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.extend(mfc_str("V5Inst"));
        buf.extend_from_slice(&[0u8; 16]); // pre-2014 guid

        let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
        assert_eq!(model.materials.len(), 1);
        assert_eq!(
            model.materials[0].texture.as_ref().unwrap().data.as_deref(),
            Some(b"\x89PNG\r\n\x1a\nV5".as_slice())
        );
        assert_eq!(model.root.instances.len(), 1);
        assert_eq!(model.root.instances[0].name, "V5Inst");
    }
}

#[test]
fn classic_sketchup_6_attribute_dictionary_has_no_trailing_u32() {
    let mut buf = classic_header("{6.0.100}");
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    // base = 10: 10=CLayer cls, 11=Layer0
    buf.extend(mfc_class_decl(1, "CLayer"));
    buf.extend(mfc_layer_body(6, "Layer0", [100, 100, 100, 255]));
    buf.extend_from_slice(&11u16.to_le_bytes()); // anchor -> Layer0
                                                 // def_count = 1: slot 12=def cls, 13=def
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend(mfc_class_decl(1, "CComponentDefinition"));
    buf.extend(mfc_minimal_def(6, "V6Part"));
    // root_count = 2: an instance with a v6 CAttributeNamed (NO trailing u32),
    // immediately followed by a CConstructionPoint sibling.
    buf.extend_from_slice(&2u32.to_le_bytes());
    buf.extend(mfc_class_decl(1, "CComponentInstance"));
    // preamble: CAttributeContainer -> CAttributeNamed (no trailing u32 in v6!)
    buf.extend(mfc_class_decl(1, "CAttributeContainer"));
    buf.extend_from_slice(&0u16.to_le_bytes()); // container preamble
    buf.extend(mfc_class_decl(1, "CAttributeNamed"));
    buf.extend_from_slice(&0u16.to_le_bytes()); // dict preamble
    buf.extend_from_slice(&0u32.to_le_bytes()); // 4 bytes
    buf.extend(mfc_str("v6dict"));
    buf.extend(mfc_str("k"));
    buf.push(0x04); // Int32
    buf.extend_from_slice(&7i32.to_le_bytes());
    buf.extend(mfc_str("")); // empty key terminator (NO trailing u32 in v6!)
    buf.extend_from_slice(&0u16.to_le_bytes()); // end of CAttributeContainer
                                                // instance body
    buf.extend_from_slice(&[0u8; 8]); // drawbase
    buf.extend_from_slice(&0u16.to_le_bytes()); // layer 0
    buf.extend_from_slice(&13u16.to_le_bytes()); // def backref (slot 13)
    for v in [
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0f64,
    ] {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    buf.extend(mfc_str("V6Inst"));
    // Sibling root entity: CConstructionPoint at (1, 2, 3)
    buf.extend(mfc_class_decl(1, "CConstructionPoint"));
    buf.extend_from_slice(&0u16.to_le_bytes()); // null attrs
    buf.extend_from_slice(&[0u8; 8]); // drawbase
    buf.extend_from_slice(&0u16.to_le_bytes()); // layer 0
    for c in [1.0, 2.0, 3.0, 0.0, 0.0, 0.0f64] {
        buf.extend_from_slice(&c.to_le_bytes());
    }
    buf.push(0);

    let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
    assert_eq!(model.unread_root_entities, 0);
    assert_eq!(model.root.instances.len(), 1);
    assert_eq!(
        model.root.instances[0].attribute_dictionaries["v6dict"]["k"],
        openskp::AttrValue::Int(7)
    );
    assert_eq!(model.root.construction_points.len(), 1);
    assert_eq!(model.root.construction_points[0].position, [1.0, 2.0, 3.0]);
}

#[test]
fn classic_2020_textured_tag_with_inline_line_style_parses() {
    let mut buf = classic_header("{20.0.363}");
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.push(0);
    buf.extend_from_slice(&2u32.to_le_bytes());
    // base = 10:
    // 10=CLayer cls, 11=Layer0,
    // 12=TexTag (textured, flags=1 -> 13=CDib cls, 14=dib,
    //   then inline 15=CCustomLineStyle cls, 16=style)
    buf.extend(mfc_class_decl(1, "CLayer"));
    buf.extend(mfc_layer_body(20, "Layer0", [136, 136, 136, 255]));

    // Second layer: textured TexTag followed by inline CCustomLineStyle (#514)
    buf.extend_from_slice(&(0x8000u16 | 10).to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0); // v17+ pid
    buf.extend(mfc_str("TexTag"));
    buf.extend_from_slice(&[0, 0, 0, 0]); // flags
    buf.extend(mfc_str("Layer_TexTag"));
    // flags u16: low byte = 1 (textured), high byte = 0 (first byte of texture preamble!)
    buf.extend_from_slice(&1u16.to_le_bytes());
    // second byte of null attr ref + v17 pid byte 0
    buf.push(0);
    buf.push(0);
    buf.extend(mfc_class_decl(3, "CDib"));
    buf.extend(mfc_dib_body(b"\x89PNG\r\n\x1a\nT"));
    buf.extend(mfc_texture_tail("tag.png", [50, 60, 70, 255]));
    buf.extend_from_slice(&0u32.to_le_bytes()); // textured layer trailing u32
                                                // Inline CCustomLineStyle right after textured CLayer (#514)
    buf.extend(mfc_class_decl(1, "CCustomLineStyle"));
    buf.extend(mfc_line_style_body(20, "Dash", "6.0, -3.0"));

    // Anchor -> Layer0 (slot 11), def_count = 0, root_count = 0
    buf.extend_from_slice(&11u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
    let names: Vec<&str> = model.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, vec!["Layer0", "TexTag"]);
}

#[test]
fn classic_v18_zero_material_custom_tag_ahead_of_layer0_parses() {
    let mut buf = classic_header("{18.0.16975}");
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.push(0);
    // Declares layer_count = 1, writes CustomTag + 16-byte colour ext, then
    // trailing Layer0 + parent back-ref (slot 11) + active anchor (slot 12).
    buf.extend_from_slice(&1u32.to_le_bytes());
    // base = 10: 10=CLayer cls, 11=CustomTag, 12=Layer0
    buf.extend(mfc_class_decl(1, "CLayer"));
    buf.extend(mfc_layer_body(18, "CustomTag", [10, 20, 30, 255]));
    // 12 zero bytes + u32 colour extension before trailing Layer0 (#373)
    buf.extend_from_slice(&[0u8; 12]);
    buf.extend_from_slice(&1u32.to_le_bytes());
    // Trailing Layer0
    buf.extend_from_slice(&(0x8000u16 | 10).to_le_bytes());
    buf.extend(mfc_layer_body(18, "Layer0", [136, 136, 136, 255]));
    // Parent back-ref (slot 11) followed by active layer anchor (slot 12)
    buf.extend_from_slice(&11u16.to_le_bytes());
    buf.extend_from_slice(&12u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // def_count = 0
    buf.extend_from_slice(&0u32.to_le_bytes()); // root_count = 0

    let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
    let names: Vec<&str> = model.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, vec!["CustomTag", "Layer0"]);
}

#[test]
fn classic_texture_carrying_attribute_dictionary_parses() {
    let mut buf = classic_header("{17.0.18899}");
    // mat_count = 1
    buf.extend_from_slice(&1u32.to_le_bytes());
    // base = 10:
    // 10=CMaterial cls, 11=Mat,
    // 12=CAttributeContainer cls, 13=container,
    // 14=CAttributeNamed cls, 15=dict,
    // 16=CDib cls, 17=dib,
    // 18=CLayer cls, 19=Layer0
    buf.extend(mfc_class_decl(1, "CMaterial"));
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0); // material preamble
    buf.extend(mfc_str("AttrTex"));
    // texflag low byte = 1; high byte = 0xFF (first byte of 0xFFFF CAttributeContainer!)
    buf.push(1);
    buf.extend(mfc_class_decl(1, "CAttributeContainer"));
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0); // container preamble
    buf.extend(mfc_class_decl(1, "CAttributeNamed"));
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0); // dict preamble
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend(mfc_str("render"));
    buf.extend(mfc_str("")); // end dict
    buf.extend_from_slice(&0u32.to_le_bytes()); // v7+ trailing u32
    buf.extend_from_slice(&0u16.to_le_bytes()); // end container
    buf.push(0); // texture entity pid byte
    buf.extend(mfc_class_decl(3, "CDib"));
    buf.extend(mfc_dib_body(b"\x89PNG\r\n\x1a\nA"));
    buf.extend(mfc_texture_tail("attr.png", [11, 22, 33, 255]));

    // Layer list
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.push(0);
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend(mfc_class_decl(1, "CLayer"));
    buf.extend(mfc_layer_body(17, "Layer0", [136, 136, 136, 255]));
    buf.extend_from_slice(&19u16.to_le_bytes()); // anchor -> Layer0
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
    assert_eq!(model.materials.len(), 1);
    assert_eq!(model.materials[0].name, "AttrTex");
    assert_eq!(
        model.materials[0].texture.as_ref().unwrap().data.as_deref(),
        Some(b"\x89PNG\r\n\x1a\nA".as_slice())
    );
}

#[test]
fn classic_dimension_with_inline_full_vertex_connection_points_resolves() {
    let mut buf = classic_header("{17.0.18899}");
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.push(0);
    buf.extend_from_slice(&1u32.to_le_bytes());
    // base = 10: 10=CLayer cls, 11=Layer0
    buf.extend(mfc_class_decl(1, "CLayer"));
    buf.extend(mfc_layer_body(17, "Layer0", [136, 136, 136, 255]));
    buf.extend_from_slice(&11u16.to_le_bytes()); // anchor
    buf.extend_from_slice(&0u32.to_le_bytes()); // def_count = 0
                                                // root_count = 1: CDimensionLinear with both vertices serialized inline (#474)
    buf.extend_from_slice(&1u32.to_le_bytes());
    // 12=CDimensionLinear cls, 13=dim, 14=CSkFont cls, 15=font,
    // 16=CVertex cls, 17=v1, 18=v2
    buf.extend(mfc_class_decl(1, "CDimensionLinear"));
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0); // preamble
    buf.extend_from_slice(&[0u8; 8]); // drawbase
    buf.extend_from_slice(&0u16.to_le_bytes()); // layer
    buf.extend(mfc_str("10\""));
    buf.extend(mfc_class_decl(1, "CSkFont"));
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0); // font preamble
    buf.extend(mfc_str("Arial"));
    buf.extend_from_slice(&[0u8; 15]);
    buf.extend_from_slice(&[0u8; 5]); // v6+ 5-byte prefix
                                      // Connection 1: kind=2 (vertex), inline CVertex declaration at (1, 2, 3)
    buf.extend_from_slice(&2u32.to_le_bytes());
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&[0u8; 24]); // params
    buf.extend(mfc_class_decl(1, "CVertex"));
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0);
    for c in [1.0, 2.0, 3.0f64] {
        buf.extend_from_slice(&c.to_le_bytes());
    }
    // empty connection_paths: extra=0, len1=0, len2=0
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    // Connection 2: kind=2 (vertex), inline CVertex class-ref (slot 16) at (11, 2, 3)
    buf.extend_from_slice(&2u32.to_le_bytes());
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&[0u8; 24]);
    buf.extend_from_slice(&(0x8000u16 | 16).to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0);
    for c in [11.0, 2.0, 3.0f64] {
        buf.extend_from_slice(&c.to_le_bytes());
    }
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    // 72-byte placement block (offset at byte 52)
    let mut b72 = [0u8; 72];
    b72[52..60].copy_from_slice(&2.5f64.to_le_bytes());
    buf.extend_from_slice(&b72);

    let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
    assert_eq!(model.unread_root_entities, 0);
    assert_eq!(model.dimensions.len(), 1);
    assert_eq!(model.dimensions[0].a, Some([1.0, 2.0, 3.0]));
    assert_eq!(model.dimensions[0].b, Some([11.0, 2.0, 3.0]));
    assert_eq!(model.dimensions[0].offset, 2.5);
}

#[test]
fn classic_leaderless_text_and_non_vertex_edge_ref() {
    // 1. Leaderless CText (display_leader == 0) followed by a sibling entity (#592).
    let mut buf = classic_header("{17.0.18899}");
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.push(0);
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend(mfc_class_decl(1, "CLayer"));
    buf.extend(mfc_layer_body(17, "Layer0", [136, 136, 136, 255]));
    buf.extend_from_slice(&11u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // def_count = 0
    buf.extend_from_slice(&2u32.to_le_bytes()); // root_count = 2
    buf.extend(mfc_class_decl(1, "CText"));
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0);
    buf.extend_from_slice(&[0u8; 8]);
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend(mfc_class_decl(1, "CSkFont"));
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0);
    buf.extend(mfc_str("Arial"));
    buf.extend_from_slice(&[0u8; 15]);
    // 63-byte block before text string: label_point (24B) + 28B zeros + 11B delimiter
    // with display_leader = 0 (leaderless!)
    for c in [0.0, 0.0, 0.0f64] {
        buf.extend_from_slice(&c.to_le_bytes());
    }
    buf.extend_from_slice(&[0u8; 28]);
    buf.extend_from_slice(&[1, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0]); // b10 = 0
    buf.extend(mfc_str("ScreenNote"));
    buf.extend_from_slice(&[0u8; 5]);
    // Sibling entity: CConstructionPoint
    buf.extend(mfc_class_decl(1, "CConstructionPoint"));
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.push(0);
    buf.extend_from_slice(&[0u8; 8]);
    buf.extend_from_slice(&0u16.to_le_bytes());
    for c in [4.0, 5.0, 6.0, 0.0, 0.0, 0.0f64] {
        buf.extend_from_slice(&c.to_le_bytes());
    }
    buf.push(0);

    let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
    assert_eq!(model.unread_root_entities, 0);
    assert_eq!(model.root.texts.len(), 1);
    assert_eq!(model.root.texts[0].text, "ScreenNote");
    assert_eq!(model.root.construction_points.len(), 1);

    // 2. Non-vertex CEdge reference is rejected (#592).
    let mut bad = Vec::new();
    bad.extend(mfc_class_decl(1, "CLayer"));
    bad.extend(mfc_layer_body(17, "Layer0", [1, 2, 3, 255]));
    let edge_pos = bad.len();
    bad.extend(mfc_class_decl(1, "CEdge"));
    bad.extend_from_slice(&0u16.to_le_bytes());
    bad.push(0);
    bad.extend_from_slice(&[0u8; 8]);
    bad.extend_from_slice(&0u16.to_le_bytes());
    bad.extend_from_slice(&11u16.to_le_bytes()); // points to CLayer (slot 11), NOT CVertex!
    bad.extend_from_slice(&11u16.to_le_bytes());
    bad.extend_from_slice(&0u16.to_le_bytes());

    let mut ar = Archive::new(&bad, 17);
    ar.next_slot = 10;
    ar.walk_base = 10;
    let mut cur = LegacyCursor::new(&bad, 0);
    ar.read_object(&mut cur, Some("CLayer")).unwrap();
    assert_eq!(cur.pos, edge_pos);
    assert!(ar.read_object(&mut cur, Some("CEdge")).is_err());
}

#[test]
fn classic_scenes_shadows_axes_hidden_and_2018_layout_parse() {
    // Helper to build a minimal v17/v18 file with a CViewPage list in its tail.
    let make_scene_file = |ver: i64, ver_str: &str, tail: &[u8]| {
        let mut buf = classic_header(ver_str);
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.push(0);
        buf.extend_from_slice(&1u32.to_le_bytes());
        // base = 10: 10=CLayer cls, 11=Layer0
        buf.extend(mfc_class_decl(1, "CLayer"));
        buf.extend(mfc_layer_body(ver, "Layer0", [136, 136, 136, 255]));
        buf.extend_from_slice(&11u16.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // def_count = 0
        buf.extend_from_slice(&0u32.to_le_bytes()); // root_count = 0
        buf.extend_from_slice(tail);
        buf
    };

    // 1. #661 (shadows alone = 0x04, axes alone = 0x08) + #632 (hidden objects
    //    without axes = 0x10) in a v17 schema-15 scene list.
    {
        let mut tail = Vec::new();
        tail.extend_from_slice(&3u32.to_le_bytes()); // 3 scenes
                                                     // Scene 1: shadows alone (flags = 0x04)
        tail.extend(mfc_class_decl(15, "CViewPage"));
        tail.extend_from_slice(&0u16.to_le_bytes()); // null attrs
        tail.push(0); // pid (v17+)
        tail.extend(mfc_str("ShadowsOnly"));
        tail.extend(mfc_str(""));
        tail.extend_from_slice(&0x04u32.to_le_bytes());
        tail.extend_from_slice(&[0u8; 3]); // 2017+ shadows prefix
        tail.extend_from_slice(&0u32.to_le_bytes()); // time
        tail.push(0);
        tail.extend(mfc_str("Boulder"));
        tail.extend(mfc_str("USA"));
        tail.extend_from_slice(&[0u8; 62]); // SHADOW_INFO_FIXED_LEN = 62 (#661)
        tail.extend_from_slice(&[0u8; 21]); // compact trailer

        // Scene 2: axes alone (flags = 0x08), class-ref to CViewPage (slot 100)
        tail.extend_from_slice(&(0x8000u16 | 100).to_le_bytes());
        tail.extend_from_slice(&0u16.to_le_bytes());
        tail.push(0); // pid
        tail.extend(mfc_str("AxesOnly"));
        tail.extend(mfc_str(""));
        tail.extend_from_slice(&0x08u32.to_le_bytes());
        tail.extend_from_slice(&[0u8; 108 + 1 + 1]); // PAGE_AXES_LEN(108)+closing(1)+pid(1)
        tail.extend_from_slice(&[0u8; 21]);

        // Scene 3: hidden objects without axes (flags = 0x10, #632)
        tail.extend_from_slice(&(0x8000u16 | 100).to_le_bytes());
        tail.extend_from_slice(&0u16.to_le_bytes());
        tail.push(0); // pid
        tail.extend(mfc_str("HiddenOnly"));
        tail.extend(mfc_str(""));
        tail.extend_from_slice(&0x10u32.to_le_bytes());
        tail.extend_from_slice(&1u32.to_le_bytes()); // 1 hidden entity ref (no leading byte!)
        tail.extend_from_slice(&11u16.to_le_bytes());
        tail.extend_from_slice(&[0u8; 21]);

        tail.extend_from_slice(&0u16.to_le_bytes()); // null selected-scene ref

        let buf = make_scene_file(17, "{17.0.18899}", &tail);
        let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
        let names: Vec<&str> = model.pages.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["ShadowsOnly", "AxesOnly", "HiddenOnly"]);
    }

    // 2. #754: SketchUp 2018 file whose CViewPage is declared at schema 12
    //    (0x0C) but uses pid=true, compact=true layout.
    {
        let mut tail = Vec::new();
        tail.extend_from_slice(&1u32.to_le_bytes()); // 1 scene
        tail.extend(mfc_class_decl(12, "CViewPage"));
        tail.extend_from_slice(&0u16.to_le_bytes());
        tail.push(0); // pid=true despite schema 12 (#754)
        tail.extend(mfc_str("Scene2018"));
        tail.extend(mfc_str(""));
        tail.extend_from_slice(&(0x01u32 | 0x20).to_le_bytes()); // camera + hidden layers
        tail.extend(mfc_class_decl(5, "CCamera"));
        tail.extend(mfc_page_camera_body(
            [10.0, 20.0, 30.0],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
        ));
        tail.extend_from_slice(&1u32.to_le_bytes()); // 1 hidden layer
        tail.extend_from_slice(&11u16.to_le_bytes()); // Layer0 (slot 11)
        tail.extend_from_slice(&[0u8; 21]); // compact trailer
        tail.extend_from_slice(&0u16.to_le_bytes()); // selected-scene ref

        let buf = make_scene_file(18, "{18.0.16975}", &tail);
        let model = SkpModel::from_parsed(openskp::full_parse_bytes(buf).unwrap());
        assert_eq!(model.pages.len(), 1);
        assert_eq!(model.pages[0].name, "Scene2018");
        assert_eq!(model.pages[0].eye, Some([10.0, 20.0, 30.0]));
        assert_eq!(model.pages[0].hidden_layers, vec!["Layer0"]);
    }
}

#[test]
fn vff_style_face_colors_through_full_file_use_2002_2003_abgr() {
    // 0xFF332211 (signed i32 = -13426159): R=0x11(17), G=0x22(34), B=0x33(51).
    // 0xFF665544 (signed i32 = -10070716): R=0x44(68), G=0x55(85), B=0x66(102).
    // Items 4000/4001 are background/sky and must NOT override 2002/2003.
    let front_i32 = u32::from_le_bytes([17, 34, 51, 255]) as i32;
    let back_i32 = u32::from_le_bytes([68, 85, 102, 255]) as i32;
    let style_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<styleDocument xmlns="http://sketchup.google.com/schemas/sketchup/1.0/style"
               xmlns:sty="http://sketchup.google.com/schemas/sketchup/1.0/style">
  <sty:style xmlns:t="http://sketchup.google.com/schemas/1.0/types" name="AbgrCheck">
    <sty:item id="2002"><t:variant type="4">{front_i32}</t:variant></sty:item>
    <sty:item id="2003"><t:variant type="4">{back_i32}</t:variant></sty:item>
    <sty:item id="4000"><t:variant type="4">-1</t:variant></sty:item>
    <sty:item id="4001"><t:variant type="4">-1</t:variant></sty:item>
  </sty:style>
</styleDocument>"#
    );
    let model_dat = tlv([0xF4, 0x01], &[]);
    let bytes = vff_file(&[
        ("styles/AbgrCheck/style.xml", style_xml.as_bytes()),
        ("model.dat", &model_dat),
    ]);
    let dir = crate::common::temp_dir("vff_style_abgr");
    let path = dir.join("abgr.skp");
    std::fs::write(&path, bytes).unwrap();
    let model = openskp::SkpFile::open(&path).unwrap().parse().unwrap();
    assert_eq!(model.styles.len(), 1);
    assert_eq!(model.styles[0].name, "AbgrCheck");
    assert_eq!(model.styles[0].front_color, Some([17, 34, 51]));
    assert_eq!(model.styles[0].back_color, Some([68, 85, 102]));
}

// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2024-2026 Ahsan Mehmood
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! Hostile-file guards and robustness tests (OpenSKP v1.8.0: #496, #497,
//! #498, #500, #552, #557, #588, and 4 GiB+ wrapped TLV lengths).

use std::io::{Cursor, Write};

use crate::common::fixture;
use openskp::container::{self, read_meta_units};
use openskp::legacy::Cursor as LegacyCursor;
use openskp::tlv::{
    iter_top_level, parse_tlv_recursive, wrapped_model_records, Tag, TlvNode, WideHeader,
    CONTAINER_TAGS, MAX_TLV_DEPTH,
};
use openskp::vff::extract_attribute_dictionaries;
use openskp::{SkpFile, SkpModel, Stage};

fn tlv(tag: [u8; 2], payload: &[u8]) -> Vec<u8> {
    let mut out = tag.to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn vff_file(model_dat: &[u8]) -> Vec<u8> {
    let mut out = container::MAGIC.to_vec();
    out.extend(utf16("SketchUp Model"));
    out.extend(b"\xFF\xFE\xFF\x0E");
    out.extend(utf16("{24.0.484}"));
    let mut zip = Cursor::new(Vec::new());
    let mut w = zip::ZipWriter::new(&mut zip);
    w.start_file("model.dat", zip::write::SimpleFileOptions::default())
        .unwrap();
    w.write_all(model_dat).unwrap();
    w.finish().unwrap();
    out.extend(zip.into_inner());
    out
}

#[test]
fn tlv_depth_cap_allows_64_and_rejects_65() {
    assert_eq!(MAX_TLV_DEPTH, 64);

    // 64 container levels around a leaf -> allowed.
    let mut ok_data = tlv([0x01, 0x00], b"leaf");
    for _ in 0..MAX_TLV_DEPTH {
        ok_data = tlv([0x7C, 0x15], &ok_data);
    }
    assert!(parse_tlv_recursive(&ok_data, 0, ok_data.len(), &CONTAINER_TAGS).is_ok());

    // 65 container levels -> rejected at Stage::TlvWalk.
    let bad_data = tlv([0x7C, 0x15], &ok_data);
    let err = parse_tlv_recursive(&bad_data, 0, bad_data.len(), &CONTAINER_TAGS).unwrap_err();
    assert_eq!(err.stage, Some(Stage::TlvWalk));
}

#[test]
fn tlv_depth_cap_applies_through_f901_definition_wrapper() {
    // F401 (1) -> F901 (2) -> 7017 (3) -> 7117 (4) -> 7C15 (5) -> 60 more 7C15 = 65 levels.
    let mut inner = tlv([0x01, 0x00], b"leaf");
    for _ in 0..61 {
        inner = tlv([0x7C, 0x15], &inner);
    }
    let f901 = tlv([0xF9, 0x01], &tlv([0x70, 0x17], &tlv([0x71, 0x17], &inner)));
    let data = tlv([0xF4, 0x01], &f901);

    let err = iter_top_level(&data, 0, data.len(), &CONTAINER_TAGS)
        .next()
        .unwrap()
        .unwrap_err();
    assert_eq!(err.stage, Some(Stage::TlvWalk));
}

#[test]
fn attribute_dictionary_nested_arrays_hit_depth_cap() {
    let mut list = tlv([0xAD, 0x38], b"deep");
    for _ in 0..=MAX_TLV_DEPTH {
        list = tlv([0xAE, 0x38], &list);
    }
    let val = tlv([0xA4, 0x38], &list);
    let dc05 = TlvNode {
        offset: 0,
        tag: Tag::new(0xDC, 0x05),
        size: val.len(),
        children: Vec::new(),
        payload: &val,
    };
    let d007 = TlvNode {
        offset: 0,
        tag: Tag::new(0xD0, 0x07),
        size: 0,
        children: vec![dc05],
        payload: &[],
    };
    assert!(extract_attribute_dictionaries(&d007).is_err());
}

#[test]
fn meta_units_unwraps_up_to_64_wrappers_iteratively() {
    let mut ok = tlv([0x6D, 0x00], b"Millimeter");
    for _ in 0..MAX_TLV_DEPTH {
        ok = tlv([0x64, 0x00], &ok);
    }
    assert_eq!(read_meta_units(&ok).as_deref(), Some("Millimeter"));

    let too_deep = tlv([0x64, 0x00], &ok);
    assert_eq!(read_meta_units(&too_deep), None);

    // Thousands of nested wrappers must return None without stack overflow.
    let mut hostile = tlv([0x6D, 0x00], b"Millimeter");
    for _ in 0..2000 {
        hostile = tlv([0x64, 0x00], &hostile);
    }
    assert_eq!(read_meta_units(&hostile), None);
}

#[test]
fn truncated_top_level_f401_is_rejected() {
    // Declare 100 bytes inside F401, but supply only 10.
    let mut model_dat = vec![0xF4, 0x01];
    model_dat.extend_from_slice(&100u32.to_le_bytes());
    model_dat.extend_from_slice(&[0u8; 10]);

    let file = vff_file(&model_dat);
    let err = openskp::full_parse_bytes(file).unwrap_err();
    assert_eq!(err.stage, Some(Stage::TlvWalk));
    assert_eq!(err.tag, Some(Tag::new(0xF4, 0x01)));
    assert!(err.message.contains("truncated"));
}

#[test]
fn nested_container_trailing_bytes_remain_lenient() {
    // A valid F401 containing a container with 3 trailing non-record bytes.
    let mut inner_body = tlv([0x01, 0x00], b"ok");
    inner_body.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
    let container_rec = tlv([0xD4, 0x30], &inner_body);
    let model_dat = tlv([0xF4, 0x01], &container_rec);

    let file = vff_file(&model_dat);
    assert!(openskp::full_parse_bytes(file).is_ok());
}

#[test]
fn wrapped_model_records_recovers_4gib_lengths() {
    // Synthetic > 4 GiB layout:
    //   0: F401 (wrapped size)
    //   6: D430 (10 bytes payload -> ends at 22)
    //  22: F901 (wrapped size)
    //  28: 7017 (wrapped size)
    //  34: 7117 (wrapped size)
    //  40: 7C15 (0xFFFF_FF00 bytes payload -> ends at 40 + 6 + 0xFFFF_FF00)
    //  def2: 7C15 (0x0000_0200 bytes payload -> pushes past 4 GiB!)
    //  entities: F601 (16 bytes payload)
    let def1_off = 40u64;
    let def1_sz = 0xFFFF_FF00u64;
    let def2_off = def1_off + 6 + def1_sz;
    let def2_sz = 0x0000_0200u64;
    let entities_off = def2_off + 6 + def2_sz;
    let entities_sz = 16u64;
    let total_end = entities_off + 6 + entities_sz;
    assert!(total_end - 6 > (1u64 << 32));

    let tag = |p: u64| match p {
        0 => 0x01f4,
        6 => 0x30d4,
        22 => 0x01f9,
        28 => 0x1770,
        34 => 0x1771,
        x if x == def1_off || x == def2_off => 0x157c,
        x if x == entities_off => 0x01f6,
        _ => 0,
    };
    let len = |p: u64| match p {
        0 => (total_end - 6) as u32,
        6 => 10,
        22 => (entities_off - 22 - 6) as u32,
        28 => (entities_off - 28 - 6) as u32,
        34 => (entities_off - 34 - 6) as u32,
        x if x == def1_off => def1_sz as u32,
        x if x == def2_off => def2_sz as u32,
        x if x == entities_off => entities_sz as u32,
        _ => 0,
    };

    let recs = wrapped_model_records(total_end, tag, len).expect("should recover wrapped layout");
    assert_eq!(
        recs,
        vec![
            WideHeader {
                offset: 6,
                size: 10
            },
            WideHeader {
                offset: def1_off,
                size: def1_sz
            },
            WideHeader {
                offset: def2_off,
                size: def2_sz
            },
            WideHeader {
                offset: entities_off,
                size: entities_sz
            },
        ]
    );
}

#[test]
fn unpaired_utf16_surrogates_in_classic_string_decode_with_replacement() {
    // FF FE FF <len=3> 'A' 0xD800(lone high surrogate) 'B'
    let bytes = [
        0xFF, 0xFE, 0xFF, 3, // header + 3 code units
        b'A', 0x00, 0x00, 0xD8, b'B', 0x00,
    ];
    let mut cur = LegacyCursor::new(&bytes, 0);
    assert_eq!(cur.utf16().unwrap(), "A\u{FFFD}B");
}

/// Loads `legacy_v2014_synthetic.skp` and returns its bytes along with the
/// offset of the `CComponentInstance` class name inside the root entity list.
fn legacy_v2014_root_instance() -> (Vec<u8>, usize) {
    let synth = std::fs::read(fixture("legacy_v2014_synthetic.skp")).unwrap();
    let needle = b"CComponentInstance";
    let pos = synth
        .windows(needle.len())
        .rposition(|w| w == needle)
        .expect("fixture has CComponentInstance");
    assert_eq!(&synth[pos - 6..pos - 4], &[0xFF, 0xFF]);
    (synth, pos)
}

#[test]
fn classic_broken_root_entity_reports_unread_root_entities() {
    let (mut partial, pos) = legacy_v2014_root_instance();
    partial[pos + 1] = b'X';
    let parsed = openskp::full_parse_bytes(partial).unwrap();
    let model = SkpModel::from_parsed(parsed);
    assert!(
        model.unread_root_entities > 0,
        "expected unread_root_entities > 0 after breaking a root entity"
    );
}

#[test]
fn classic_deep_attribute_array_is_rejected_not_masked() {
    let (synth, pos) = legacy_v2014_root_instance();
    let attr_cls = b"CAttributeNamed";
    let mut deep_array = Vec::new();
    deep_array.extend_from_slice(&[0xFF, 0xFF, 0x00, 0x00]);
    deep_array.extend_from_slice(&(attr_cls.len() as u16).to_le_bytes());
    deep_array.extend_from_slice(attr_cls);
    // v14 preamble (null attr container u16(0)) + 4 bytes
    deep_array.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    // dict name "d" + key "k"
    deep_array.extend_from_slice(&[0xFF, 0xFE, 0xFF, 1, b'd', 0]);
    deep_array.extend_from_slice(&[0xFF, 0xFE, 0xFF, 1, b'k', 0]);
    // Value type 0x0B (array), nested 70 levels deep.
    for _ in 0..70 {
        deep_array.push(0x0B);
        deep_array.extend_from_slice(&1u32.to_le_bytes());
    }
    deep_array.push(0x00);

    let mut file = synth[..pos - 6].to_vec();
    file.extend_from_slice(&deep_array);
    let err = openskp::full_parse_bytes(file).unwrap_err();
    assert_eq!(err.stage, Some(Stage::LegacyWalk));
}

#[test]
fn classic_deep_nested_objects_are_rejected_not_masked() {
    let (synth, pos) = legacy_v2014_root_instance();
    let cont_cls = b"CAttributeContainer";
    let mut deep_obj = Vec::new();
    for _ in 0..70 {
        deep_obj.extend_from_slice(&[0xFF, 0xFF, 0x00, 0x00]);
        deep_obj.extend_from_slice(&(cont_cls.len() as u16).to_le_bytes());
        deep_obj.extend_from_slice(cont_cls);
    }
    deep_obj.extend_from_slice(&[0x00, 0x00]);

    let mut file = synth[..pos - 6].to_vec();
    file.extend_from_slice(&deep_obj);
    let err = openskp::full_parse_bytes(file).unwrap_err();
    assert_eq!(err.stage, Some(Stage::LegacyWalk));
}

#[test]
fn vff_and_classic_golden_fixtures_have_zero_unread_root_entities() {
    for name in [
        "Untitled.skp",
        "SU_File.skp",
        "blank_v17.skp",
        "single_material_v17.skp",
        "capilla_quiroz_v17.skp",
        "legacy_v7_synthetic.skp",
        "legacy_v2014_synthetic.skp",
    ] {
        let model = SkpFile::open(fixture(name)).unwrap().parse().unwrap();
        assert_eq!(
            model.unread_root_entities, 0,
            "{name} should have 0 unread_root_entities"
        );
    }
}

// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2024-2026 Ahsan Mehmood
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! TLV records of `model.dat` (`openskp/_core.py`, "TLV Parsing").
//!
//! VFF (2021+) `model.dat` is a stream of Type-Length-Value records: a
//! 2-byte tag, a little-endian `u32` length, then the payload. Most tags
//! carry raw leaf payloads; container tags hold nested records.
//!
//! `openskp/parser.py` is an older copy of the same functions that the
//! real pipeline does not use; its tests run against this module.

use std::fmt;

use crate::errors::{SkpParseError, Stage};

/// A record tag, in file byte order. Displays as the Python hex string
/// (`F401`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tag(pub [u8; 2]);

impl Tag {
    pub const fn new(b0: u8, b1: u8) -> Tag {
        Tag([b0, b1])
    }

    const fn index(self) -> usize {
        ((self.0[0] as usize) << 8) | self.0[1] as usize
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02X}{:02X}", self.0[0], self.0[1])
    }
}

impl fmt::Debug for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Tag({self})")
    }
}

/// A set of tags as a 65536-bit table, so the per-record container check
/// on the hot path is one lookup (the Python set membership test).
pub struct TagSet([u64; 1024]);

impl TagSet {
    pub const fn new(tags: &[Tag]) -> TagSet {
        let mut bits = [0u64; 1024];
        let mut i = 0;
        while i < tags.len() {
            let k = tags[i].index();
            bits[k / 64] |= 1 << (k % 64);
            i += 1;
        }
        TagSet(bits)
    }

    pub const fn contains(&self, tag: Tag) -> bool {
        let k = tag.index();
        self.0[k / 64] & (1 << (k % 64)) != 0
    }
}

pub const F401: Tag = Tag::new(0xF4, 0x01);
pub const F901: Tag = Tag::new(0xF9, 0x01);
pub const T7017: Tag = Tag::new(0x70, 0x17);
pub const T7117: Tag = Tag::new(0x71, 0x17);
/// One component/group definition (`_DEFINITION_TAG`).
pub const DEFINITION: Tag = Tag::new(0x7C, 0x15);

/// `CONTAINER_TAGS`: every tag the TLV parser recurses into.
pub static CONTAINER_TAGS: TagSet = TagSet::new(&[
    F401,
    Tag::new(0xF7, 0x01),
    Tag::new(0xD4, 0x30),
    Tag::new(0xD5, 0x30),
    Tag::new(0xC8, 0x32),
    DEFINITION,
    Tag::new(0x88, 0x13),
    Tag::new(0x89, 0x13),
    Tag::new(0x8A, 0x13),
    Tag::new(0x8B, 0x13),
    Tag::new(0x8C, 0x13),
    Tag::new(0x8D, 0x13),
    Tag::new(0x4C, 0x1D),
    Tag::new(0x64, 0x19),
    F901,
    T7017,
    T7117,
    Tag::new(0xD0, 0x07),
    Tag::new(0xC4, 0x09),
    Tag::new(0x94, 0x11),
    Tag::new(0x95, 0x11),
    Tag::new(0x0F, 0x01),
    Tag::new(0x38, 0x4A),
    Tag::new(0xB8, 0x0B),
    Tag::new(0x97, 0x13),
    Tag::new(0x2C, 0x4C),
    Tag::new(0xAC, 0x0D),
    Tag::new(0xAE, 0x0D),
    Tag::new(0xF6, 0x01),
    Tag::new(0xF8, 0x01),
    Tag::new(0x98, 0x3A),
    Tag::new(0x99, 0x3A),
    Tag::new(0x8C, 0x3C),
    Tag::new(0x8D, 0x3C),
    // Image-entity placement: an Image placed in the model wraps a
    // standard 6419 instance node inside 9013 -> 401F.
    Tag::new(0x90, 0x13),
    Tag::new(0x40, 0x1F),
]);

/// Deepest container nesting [`parse_tlv_recursive`] follows. Real files
/// nest about a dozen levels deep; capping at 64 turns hostile deeply nested
/// files into a parse error instead of overflowing the stack (#496).
pub const MAX_TLV_DEPTH: usize = 64;

const TLV_WRAP: u64 = 1u64 << 32;

/// Size of a record header: 2-byte tag + `u32` length.
pub const HEADER_LEN: usize = 6;

/// `read_u32`: little-endian `u32` at `offset`, `None` past the end.
pub fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let b = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(b.try_into().ok()?))
}

/// `read_f64`: little-endian `f64` at `offset`, `None` past the end.
pub fn read_f64(data: &[u8], offset: usize) -> Option<f64> {
    let b = data.get(offset..offset.checked_add(8)?)?;
    Some(f64::from_le_bytes(b.try_into().ok()?))
}

/// `parse_var_int`: a little-endian unsigned integer of `length` bytes
/// (at most 8; Python's integers are unbounded, real files use ≤ 8).
pub fn parse_var_int(data: &[u8], offset: usize, length: usize) -> Option<u64> {
    if length > 8 {
        return None;
    }
    let b = data.get(offset..offset.checked_add(length)?)?;
    Some(
        b.iter()
            .enumerate()
            .fold(0u64, |v, (i, &byte)| v | u64::from(byte) << (8 * i)),
    )
}

/// One parsed TLV record (`_TlvNode`). A container's `payload` is empty:
/// its content lives in `children`. Payloads borrow from the buffer, so
/// Python's lazy slicing is unnecessary.
#[derive(Debug, Clone)]
pub struct TlvNode<'a> {
    pub offset: usize,
    pub tag: Tag,
    pub size: usize,
    pub children: Vec<TlvNode<'a>>,
    pub payload: &'a [u8],
}

/// A record header without its subtree (`_flat_headers` tuple).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub tag: Tag,
    pub offset: usize,
    pub size: usize,
}

/// The header at `pos` if a whole record fits before `end`. The guard is
/// `pos + 6 <= end` (openskp's boundary fix: a header filling exactly the
/// last 6 bytes is a real record).
fn header_at(data: &[u8], pos: usize, end: usize) -> Option<Header> {
    if pos + HEADER_LEN > end {
        return None;
    }
    let size = read_u32(data, pos + 2)? as usize;
    if pos + HEADER_LEN + size > end {
        return None;
    }
    Some(Header {
        tag: Tag([data[pos], data[pos + 1]]),
        offset: pos,
        size,
    })
}

/// `parse_tlv_recursive`: the records in `data[start..end]`, recursing
/// into the tags in `containers`. A truncated trailing record ends the
/// list, as in Python. `end` is clamped to the buffer.
pub fn parse_tlv_recursive<'a>(
    data: &'a [u8],
    start: usize,
    end: usize,
    containers: &TagSet,
) -> Result<Vec<TlvNode<'a>>, SkpParseError> {
    parse_level(data, start, end.min(data.len()), containers, 0)
}

fn parse_level<'a>(
    data: &'a [u8],
    start: usize,
    end: usize,
    containers: &TagSet,
    depth: usize,
) -> Result<Vec<TlvNode<'a>>, SkpParseError> {
    let mut elements = Vec::new();
    let mut pos = start;
    while let Some(h) = header_at(data, pos, end) {
        let body = pos + HEADER_LEN..pos + HEADER_LEN + h.size;
        let children = if containers.contains(h.tag) && h.size > 0 {
            if depth >= MAX_TLV_DEPTH {
                return Err(SkpParseError::new(
                    format!("TLV records nest deeper than {MAX_TLV_DEPTH} levels"),
                    Stage::TlvWalk,
                )
                .with_tag(h.tag)
                .at_offset(pos));
            }
            parse_level(data, body.start, body.end, containers, depth + 1)?
        } else {
            Vec::new()
        };
        let payload = if children.is_empty() {
            &data[body]
        } else {
            &[]
        };
        elements.push(TlvNode {
            offset: pos,
            tag: h.tag,
            size: h.size,
            children,
            payload,
        });
        pos += HEADER_LEN + h.size;
    }
    Ok(elements)
}

/// Rejects a top-level range whose record declares more bytes than remain
/// (#498, #588). Nested containers stay lenient because some real files carry
/// trailing non-record bytes inside containers.
pub fn require_complete_top_level(
    data: &[u8],
    start: usize,
    end: usize,
) -> Result<(), SkpParseError> {
    let end = end.min(data.len());
    let mut pos = start;
    while pos + HEADER_LEN <= end {
        let tag = Tag([data[pos], data[pos + 1]]);
        let size = read_u32(data, pos + 2).unwrap_or(0) as usize;
        if size > end - pos - HEADER_LEN {
            return Err(SkpParseError::new(
                format!(
                    "model.dat is truncated: the top-level record declares {size} \
                     bytes but only {} remain",
                    end - pos - HEADER_LEN
                ),
                Stage::TlvWalk,
            )
            .with_tag(tag)
            .at_offset(pos));
        }
        pos += HEADER_LEN + size;
    }
    Ok(())
}

/// Offset and payload size of a single TLV record header for `>= 4 GiB`
/// length-wrap recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WideHeader {
    pub offset: u64,
    pub size: u64,
}

struct ModelScan<T, L> {
    end: u64,
    stored_root_end: u64,
    stored_parent_end: u64,
    contradicts_stored_lengths: bool,
    pos: u64,
    tag: T,
    length: L,
}

impl<T, L> ModelScan<T, L>
where
    T: FnMut(u64) -> u16,
    L: FnMut(u64) -> u32,
{
    fn crosses(pos: u64, size: u64, limit: u64) -> bool {
        pos <= limit && limit - pos >= 6 && size > limit - pos - 6
    }

    fn checked_length(&mut self) -> u64 {
        let size = u64::from((self.length)(self.pos));
        if Self::crosses(self.pos, size, self.stored_root_end)
            || Self::crosses(self.pos, size, self.stored_parent_end)
        {
            self.contradicts_stored_lengths = true;
        }
        size
    }

    fn has(&mut self, expected: u16) -> bool {
        self.end - self.pos >= 6 && (self.tag)(self.pos) == expected
    }

    fn advance(&mut self) -> bool {
        if self.end - self.pos < 6 {
            return false;
        }
        let size = self.checked_length();
        if size > self.end - self.pos - 6 {
            return false;
        }
        self.pos += 6 + size;
        true
    }

    fn append_range(&mut self, records: &mut Vec<WideHeader>, begin: u64, stop: u64) {
        let mut p = begin;
        while p < stop {
            let size = u64::from((self.length)(p));
            records.push(WideHeader { offset: p, size });
            p += 6 + size;
        }
    }
}

/// Disambiguates a `>= 4 GiB` `model.dat` whose outer `F401` 32-bit length
/// wrapped modulo `2^32`.
pub fn wrapped_model_records<T, L>(end: u64, mut tag: T, mut length: L) -> Option<Vec<WideHeader>>
where
    T: FnMut(u64) -> u16,
    L: FnMut(u64) -> u32,
{
    if end < 6 || end - 6 < TLV_WRAP || tag(0) != 0x01f4 || length(0) != (end - 6) as u32 {
        return None;
    }
    let stored_root_end = 6 + u64::from(length(0));
    let mut scan = ModelScan {
        end,
        stored_root_end,
        stored_parent_end: stored_root_end,
        contradicts_stored_lengths: false,
        pos: 6,
        tag,
        length,
    };
    while !scan.has(0x01f9) {
        if !scan.advance() {
            return None;
        }
    }
    let catalog = scan.pos;
    let mut wrappers = [0u64; 3];
    for (slot, expected) in wrappers.iter_mut().zip([0x01f9u16, 0x1770, 0x1771]) {
        if !scan.has(expected) {
            return None;
        }
        *slot = scan.pos;
        let size = scan.checked_length();
        if scan.pos <= scan.stored_parent_end
            && scan.stored_parent_end - scan.pos >= 6
            && size <= scan.stored_parent_end - scan.pos - 6
        {
            scan.stored_parent_end = scan.pos + 6 + size;
        }
        scan.pos += 6;
        if scan.has(0x0063) && !scan.advance() {
            return None;
        }
    }
    let definitions = scan.pos;
    while scan.has(0x157c) {
        if !scan.advance() {
            return None;
        }
    }
    let entities = scan.pos;
    if definitions == entities || !scan.has(0x01f6) {
        return None;
    }
    for offset in wrappers {
        if (scan.length)(offset) != (entities - offset - 6) as u32 {
            return None;
        }
    }
    scan.stored_parent_end = scan.stored_root_end;
    while scan.pos < end {
        if !scan.advance() {
            return None;
        }
    }
    if !scan.contradicts_stored_lengths {
        return None;
    }
    let mut records = Vec::new();
    scan.append_range(&mut records, 6, catalog);
    scan.append_range(&mut records, definitions, entities);
    scan.append_range(&mut records, entities, end);
    Some(records)
}

/// `_flat_headers`: the direct-child headers in `data[start..end]`,
/// without recursing.
pub fn flat_headers(data: &[u8], start: usize, end: usize) -> Vec<Header> {
    let end = end.min(data.len());
    let mut headers = Vec::new();
    let mut pos = start;
    while let Some(h) = header_at(data, pos, end) {
        headers.push(h);
        pos += HEADER_LEN + h.size;
    }
    headers
}

/// `_unwrap_definitions_container`: `F901` wraps the definition list in
/// `7017` then `7117`; returns the `7C15` headers inside, or `None` when
/// the file has another shape.
fn unwrap_definitions_container(data: &[u8], h: Header) -> Option<Vec<Header>> {
    let mut level = flat_headers(data, h.offset + HEADER_LEN, h.offset + HEADER_LEN + h.size);
    for expected in [T7017, T7117] {
        let c = level.iter().find(|c| c.tag == expected)?;
        level = flat_headers(data, c.offset + HEADER_LEN, c.offset + HEADER_LEN + c.size);
    }
    let defs: Vec<Header> = level.into_iter().filter(|c| c.tag == DEFINITION).collect();
    (!defs.is_empty()).then_some(defs)
}

/// `iter_top_level_lazy`: each top-level record, fully parsed, one at a
/// time, as `(index, total, node)`. A lone `F401` wrapper is unwrapped,
/// and an `F901` definition list yields one item per definition, so only
/// one subtree is alive at a time.
pub fn iter_top_level<'a, 's>(
    data: &'a [u8],
    start: usize,
    end: usize,
    containers: &'s TagSet,
) -> TopLevel<'a, 's> {
    let clamped_end = end.min(data.len());
    if start == 0
        && clamped_end == data.len()
        && (data.len() as u64) >= TLV_WRAP + HEADER_LEN as u64
    {
        if let Some(wrapped) = wrapped_model_records(
            data.len() as u64,
            |p| u16::from_le_bytes([data[p as usize], data[p as usize + 1]]),
            |p| read_u32(data, p as usize + 2).unwrap_or(0),
        ) {
            let expanded: Vec<(Header, usize)> = wrapped
                .into_iter()
                .map(|w| {
                    let off = w.offset as usize;
                    (
                        Header {
                            tag: Tag([data[off], data[off + 1]]),
                            offset: off,
                            size: w.size as usize,
                        },
                        1,
                    )
                })
                .collect();
            return TopLevel {
                data,
                containers,
                total: expanded.len(),
                headers: expanded.into_iter().enumerate(),
                initial_err: None,
            };
        }
    }
    if let Err(err) = require_complete_top_level(data, start, clamped_end) {
        return TopLevel {
            data,
            containers,
            total: 0,
            headers: Vec::new().into_iter().enumerate(),
            initial_err: Some(err),
        };
    }
    let mut headers = flat_headers(data, start, clamped_end);
    let mut base_depth = 0usize;
    if let [only] = headers[..] {
        if only.tag == F401 {
            headers = flat_headers(
                data,
                only.offset + HEADER_LEN,
                only.offset + HEADER_LEN + only.size,
            );
            base_depth = 1;
        }
    }
    let mut expanded = Vec::with_capacity(headers.len());
    for h in headers {
        match (h.tag == F901)
            .then(|| unwrap_definitions_container(data, h))
            .flatten()
        {
            Some(defs) => {
                // F901 -> 7017 -> 7117 unwrapped 3 container levels.
                let def_depth = base_depth + 3;
                expanded.extend(defs.into_iter().map(|d| (d, def_depth)));
            }
            None => expanded.push((h, base_depth)),
        }
    }
    TopLevel {
        data,
        containers,
        total: expanded.len(),
        headers: expanded.into_iter().enumerate(),
        initial_err: None,
    }
}

/// Iterator returned by [`iter_top_level`].
pub struct TopLevel<'a, 's> {
    data: &'a [u8],
    containers: &'s TagSet,
    headers: std::iter::Enumerate<std::vec::IntoIter<(Header, usize)>>,
    total: usize,
    initial_err: Option<SkpParseError>,
}

impl TopLevel<'_, '_> {
    /// Number of top-level records (`total`).
    pub fn total(&self) -> usize {
        self.total
    }
}

impl<'a> Iterator for TopLevel<'a, '_> {
    type Item = Result<(usize, usize, TlvNode<'a>), SkpParseError>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(err) = self.initial_err.take() {
            return Some(Err(err));
        }
        for (index, (h, depth)) in self.headers.by_ref() {
            let end = h.offset + HEADER_LEN + h.size;
            match parse_level(self.data, h.offset, end, self.containers, depth) {
                Ok(nodes) => {
                    if let Some(node) = nodes.into_iter().next() {
                        return Some(Ok((index, self.total, node)));
                    }
                }
                Err(e) => return Some(Err(e.at_record(index, self.total).with_tag(h.tag))),
            }
        }
        None
    }
}

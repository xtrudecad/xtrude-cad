// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! Lua 5.4 string pattern matching (`string.find`, `string.match`,
//! `string.gmatch`, `string.gsub`) with periodic deadline checks.
//!
//! Standard Lua runs pattern matching inside C without executing VM
//! instructions, so exponential backtracking would ignore the instruction
//! hook. Replacing the four pattern entries on `string` (which string values
//! also index through their metatable) runs the same byte-level Lua 5.4
//! matcher in Rust while checking [`Watch`] against [`Limits`].

use std::rc::Rc;
use std::time::Duration;

use mlua::{Function, Lua, LuaString, MultiValue, Table, Value};

use crate::runtime::{Limits, Watch};

/// Maximum number of captures in one pattern (`LUA_MAXCAPTURES` in `lstrlib.c`).
const LUA_MAXCAPTURES: usize = 32;

/// Maximum recursion depth of `match_at` (`MAXCCALLS` in `lstrlib.c`).
const MAXCCALLS: usize = 200;

/// How often (in matcher steps, a power of two) the wall-clock deadline is
/// polled (~20 µs per interval).
const STEP_CHECK: u32 = 4_096;

const L_ESC: u8 = b'%';
const SPECIALS: &[u8] = b"^$*+?.([%-";

/// Installs the deadline-checked `find`, `match`, `gmatch` and `gsub` on
/// Lua's global `string` table.
pub(crate) fn install(lua: &Lua, watch: Rc<Watch>, limits: Limits) -> mlua::Result<()> {
    let string: Table = lua.globals().get("string")?;

    {
        let watch = Rc::clone(&watch);
        let f = lua.create_function(move |lua, args: MultiValue| {
            str_find_aux(lua, &watch, limits, args, true)
        })?;
        string.raw_set("find", f)?;
    }

    {
        let watch = Rc::clone(&watch);
        let f = lua.create_function(move |lua, args: MultiValue| {
            str_find_aux(lua, &watch, limits, args, false)
        })?;
        string.raw_set("match", f)?;
    }

    {
        let watch = Rc::clone(&watch);
        let f = lua
            .create_function(move |lua, args: MultiValue| str_gmatch(lua, &watch, limits, args))?;
        string.raw_set("gmatch", f)?;
    }

    {
        let f =
            lua.create_function(move |lua, args: MultiValue| str_gsub(lua, &watch, limits, args))?;
        string.raw_set("gsub", f)?;
    }

    Ok(())
}

/// Counts matcher work and polls the run's deadline every [`STEP_CHECK`]
/// steps.
struct Ticker<'a> {
    watch: &'a Watch,
    time: Duration,
    steps: u32,
}

impl<'a> Ticker<'a> {
    fn new(watch: &'a Watch, time: Duration) -> mlua::Result<Self> {
        watch.check_deadline(time)?;
        Ok(Ticker {
            watch,
            time,
            steps: 0,
        })
    }

    #[inline]
    fn tick(&mut self) -> mlua::Result<()> {
        self.steps = self.steps.wrapping_add(1);
        if self.steps & (STEP_CHECK - 1) == 0 {
            self.watch.check_deadline(self.time)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CapLen {
    Unfinished,
    Position,
    Slice(usize),
}

#[derive(Clone, Copy)]
struct Capture {
    init: usize,
    len: CapLen,
}

impl Default for Capture {
    fn default() -> Self {
        Capture {
            init: 0,
            len: CapLen::Unfinished,
        }
    }
}

/// Resolved capture value before turning it into a Lua value or replacement
/// slice.
enum ResolvedCapture<'a> {
    Bytes(&'a [u8]),
    /// 1-based byte offset for `()`.
    Position(i64),
}

struct MatchState<'a, 't> {
    src: &'a [u8],
    pat: &'a [u8],
    ticker: &'t mut Ticker<'a>,
    matchdepth: usize,
    level: usize,
    captures: [Capture; LUA_MAXCAPTURES],
}

impl<'a, 't> MatchState<'a, 't> {
    fn new(src: &'a [u8], pat: &'a [u8], ticker: &'t mut Ticker<'a>) -> Self {
        MatchState {
            src,
            pat,
            ticker,
            matchdepth: MAXCCALLS,
            level: 0,
            captures: [Capture::default(); LUA_MAXCAPTURES],
        }
    }

    fn reset(&mut self) {
        self.matchdepth = MAXCCALLS;
        self.level = 0;
    }

    fn check_capture(&self, ch: u8) -> mlua::Result<usize> {
        if ch < b'1' {
            let idx = i32::from(ch) - i32::from(b'1') + 1;
            return Err(runtime_err(format!("invalid capture index %{idx}")));
        }
        let idx = usize::from(ch - b'1');
        if idx >= self.level || self.captures[idx].len == CapLen::Unfinished {
            return Err(runtime_err(format!("invalid capture index %{}", idx + 1)));
        }
        Ok(idx)
    }

    fn capture_to_close(&self) -> mlua::Result<usize> {
        for idx in (0..self.level).rev() {
            if self.captures[idx].len == CapLen::Unfinished {
                return Ok(idx);
            }
        }
        Err(runtime_err("invalid pattern capture"))
    }

    fn class_end(&self, idx: usize) -> mlua::Result<usize> {
        let mut cur = idx + 1;
        match self.pat[idx] {
            L_ESC => {
                if cur == self.pat.len() {
                    return Err(runtime_err("malformed pattern (ends with '%')"));
                }
                Ok(cur + 1)
            }
            b'[' => {
                if self.pat.get(cur) == Some(&b'^') {
                    cur += 1;
                }
                loop {
                    if cur == self.pat.len() {
                        return Err(runtime_err("malformed pattern (missing ']')"));
                    }
                    let ch = self.pat[cur];
                    cur += 1;
                    if ch == L_ESC && cur < self.pat.len() {
                        cur += 1;
                    }
                    if self.pat.get(cur) == Some(&b']') {
                        return Ok(cur + 1);
                    }
                }
            }
            _ => Ok(cur),
        }
    }

    fn single_match(&self, s: usize, p: usize, ep: usize) -> bool {
        let Some(&c) = self.src.get(s) else {
            return false;
        };
        match self.pat[p] {
            b'.' => true,
            L_ESC => match_class(c, self.pat[p + 1]),
            b'[' => match_bracket_class(c, self.pat, p, ep - 1),
            lit => lit == c,
        }
    }

    fn match_balance(&mut self, s: usize, p: usize) -> mlua::Result<Option<usize>> {
        if p + 2 > self.pat.len() {
            return Err(runtime_err("malformed pattern (missing arguments to '%b')"));
        }
        let b = self.pat[p];
        let e = self.pat[p + 1];
        if self.src.get(s) != Some(&b) {
            return Ok(None);
        }
        let mut cont: usize = 1;
        let mut cur = s + 1;
        while cur < self.src.len() {
            self.ticker.tick()?;
            if self.src[cur] == e {
                cont -= 1;
                if cont == 0 {
                    return Ok(Some(cur + 1));
                }
            } else if self.src[cur] == b {
                cont += 1;
            }
            cur += 1;
        }
        Ok(None)
    }

    fn max_expand(&mut self, s: usize, p: usize, ep: usize) -> mlua::Result<Option<usize>> {
        let mut count = 0usize;
        while self.single_match(s + count, p, ep) {
            self.ticker.tick()?;
            count += 1;
        }
        loop {
            self.ticker.tick()?;
            if let Some(res) = self.match_at(s + count, ep + 1)? {
                return Ok(Some(res));
            }
            if count == 0 {
                return Ok(None);
            }
            count -= 1;
        }
    }

    fn min_expand(&mut self, mut s: usize, p: usize, ep: usize) -> mlua::Result<Option<usize>> {
        loop {
            self.ticker.tick()?;
            if let Some(res) = self.match_at(s, ep + 1)? {
                return Ok(Some(res));
            }
            if self.single_match(s, p, ep) {
                s += 1;
            } else {
                return Ok(None);
            }
        }
    }

    fn start_capture(&mut self, s: usize, p: usize, what: CapLen) -> mlua::Result<Option<usize>> {
        let level = self.level;
        if level >= LUA_MAXCAPTURES {
            return Err(runtime_err("too many captures"));
        }
        self.captures[level] = Capture { init: s, len: what };
        self.level = level + 1;
        let res = self.match_at(s, p)?;
        if res.is_none() {
            self.level -= 1;
        }
        Ok(res)
    }

    fn end_capture(&mut self, s: usize, p: usize) -> mlua::Result<Option<usize>> {
        let idx = self.capture_to_close()?;
        self.captures[idx].len = CapLen::Slice(s - self.captures[idx].init);
        let res = self.match_at(s, p)?;
        if res.is_none() {
            self.captures[idx].len = CapLen::Unfinished;
        }
        Ok(res)
    }

    fn match_capture(&self, s: usize, ch: u8) -> mlua::Result<Option<usize>> {
        let idx = self.check_capture(ch)?;
        let cap = self.captures[idx];
        match cap.len {
            CapLen::Unfinished => Err(runtime_err(format!("invalid capture index %{}", idx + 1))),
            // In C `lstrlib.c`, `CAP_POSITION` (-2) cast to `size_t` exceeds
            // remaining input length, so a backreference to `()` never matches.
            CapLen::Position => Ok(None),
            CapLen::Slice(len) => {
                if self.src.len() - s >= len
                    && self.src[cap.init..cap.init + len] == self.src[s..s + len]
                {
                    Ok(Some(s + len))
                } else {
                    Ok(None)
                }
            }
        }
    }

    fn match_at(&mut self, s: usize, p: usize) -> mlua::Result<Option<usize>> {
        if self.matchdepth == 0 {
            return Err(runtime_err("pattern too complex"));
        }
        self.matchdepth -= 1;
        let res = self.match_loop(s, p);
        self.matchdepth += 1;
        res
    }

    fn match_loop(&mut self, mut s: usize, mut p: usize) -> mlua::Result<Option<usize>> {
        loop {
            self.ticker.tick()?;
            if p == self.pat.len() {
                return Ok(Some(s));
            }
            match self.pat[p] {
                b'(' => {
                    if self.pat.get(p + 1) == Some(&b')') {
                        return self.start_capture(s, p + 2, CapLen::Position);
                    }
                    return self.start_capture(s, p + 1, CapLen::Unfinished);
                }
                b')' => {
                    return self.end_capture(s, p + 1);
                }
                b'$' if p + 1 == self.pat.len() => {
                    return Ok((s == self.src.len()).then_some(s));
                }
                L_ESC => match self.pat.get(p + 1) {
                    Some(b'b') => match self.match_balance(s, p + 2)? {
                        Some(next_s) => {
                            s = next_s;
                            p += 4;
                            continue;
                        }
                        None => return Ok(None),
                    },
                    Some(b'f') => {
                        p += 2;
                        if self.pat.get(p) != Some(&b'[') {
                            return Err(runtime_err("missing '[' after '%f' in pattern"));
                        }
                        let ep = self.class_end(p)?;
                        let prev = if s == 0 { 0 } else { self.src[s - 1] };
                        let curr = self.src.get(s).copied().unwrap_or(0);
                        if !match_bracket_class(prev, self.pat, p, ep - 1)
                            && match_bracket_class(curr, self.pat, p, ep - 1)
                        {
                            p = ep;
                            continue;
                        }
                        return Ok(None);
                    }
                    Some(d @ b'0'..=b'9') => match self.match_capture(s, *d)? {
                        Some(next_s) => {
                            s = next_s;
                            p += 2;
                            continue;
                        }
                        None => return Ok(None),
                    },
                    _ => {}
                },
                _ => {}
            }

            let ep = self.class_end(p)?;
            let suffix = self.pat.get(ep).copied();
            if !self.single_match(s, p, ep) {
                if matches!(suffix, Some(b'*' | b'?' | b'-')) {
                    p = ep + 1;
                    continue;
                }
                return Ok(None);
            }
            match suffix {
                Some(b'?') => {
                    if let Some(res) = self.match_at(s + 1, ep + 1)? {
                        return Ok(Some(res));
                    }
                    p = ep + 1;
                }
                Some(b'+') => {
                    return self.max_expand(s + 1, p, ep);
                }
                Some(b'*') => {
                    return self.max_expand(s, p, ep);
                }
                Some(b'-') => {
                    return self.min_expand(s, p, ep);
                }
                _ => {
                    s += 1;
                    p = ep;
                }
            }
        }
    }

    fn one_capture(
        &self,
        idx: usize,
        whole: Option<(usize, usize)>,
    ) -> mlua::Result<ResolvedCapture<'a>> {
        if idx >= self.level {
            if idx != 0 {
                return Err(runtime_err(format!("invalid capture index %{}", idx + 1)));
            }
            let (s, e) = whole.unwrap_or((0, 0));
            return Ok(ResolvedCapture::Bytes(&self.src[s..e]));
        }
        let cap = self.captures[idx];
        match cap.len {
            CapLen::Unfinished => Err(runtime_err("unfinished capture")),
            CapLen::Position => {
                let pos = i64::try_from(cap.init)
                    .ok()
                    .and_then(|i| i.checked_add(1))
                    .unwrap_or(i64::MAX);
                Ok(ResolvedCapture::Position(pos))
            }
            CapLen::Slice(len) => Ok(ResolvedCapture::Bytes(&self.src[cap.init..cap.init + len])),
        }
    }

    fn one_capture_value(
        &self,
        lua: &Lua,
        idx: usize,
        whole: Option<(usize, usize)>,
    ) -> mlua::Result<Value> {
        match self.one_capture(idx, whole)? {
            ResolvedCapture::Bytes(bytes) => Ok(Value::String(lua.create_string(bytes)?)),
            ResolvedCapture::Position(pos) => Ok(Value::Integer(pos)),
        }
    }

    fn push_captures(&self, lua: &Lua, whole: Option<(usize, usize)>) -> mlua::Result<Vec<Value>> {
        let nlevels = if self.level == 0 && whole.is_some() {
            1
        } else {
            self.level
        };
        let mut out = Vec::with_capacity(nlevels);
        for idx in 0..nlevels {
            out.push(self.one_capture_value(lua, idx, whole)?);
        }
        Ok(out)
    }
}

/// C `"C"`-locale single-byte character classes (`match_class` in `lstrlib.c`).
fn match_class(c: u8, cl: u8) -> bool {
    let lower = cl.to_ascii_lowercase();
    let res = match lower {
        b'a' => c.is_ascii_alphabetic(),
        b'c' => c.is_ascii_control(),
        b'd' => c.is_ascii_digit(),
        b'g' => c.is_ascii_graphic(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        // C `isspace` includes `\v` (0x0b), unlike `u8::is_ascii_whitespace`.
        b's' => matches!(c, b' ' | b'\t'..=b'\r'),
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        b'z' => c == 0,
        _ => return cl == c,
    };
    if cl.is_ascii_lowercase() {
        res
    } else {
        !res
    }
}

/// Bracketed character set `[...]` / `[^...]` (`pat[start] == b'['`,
/// `pat[ec] == b']'`).
fn match_bracket_class(c: u8, pat: &[u8], start: usize, ec: usize) -> bool {
    let mut sig = true;
    let mut i = start;
    if pat.get(i + 1) == Some(&b'^') {
        sig = false;
        i += 1;
    }
    loop {
        i += 1;
        if i >= ec {
            break;
        }
        if pat[i] == L_ESC {
            i += 1;
            if i < ec && match_class(c, pat[i]) {
                return sig;
            }
        } else if pat.get(i + 1) == Some(&b'-') && i + 2 < ec {
            i += 2;
            if pat[i - 2] <= c && c <= pat[i] {
                return sig;
            }
        } else if pat[i] == c {
            return sig;
        }
    }
    !sig
}

fn no_specials(pat: &[u8]) -> bool {
    !pat.iter().any(|b| SPECIALS.contains(b))
}

fn find_plain(
    haystack: &[u8],
    needle: &[u8],
    ticker: &mut Ticker<'_>,
) -> mlua::Result<Option<usize>> {
    if needle.is_empty() {
        return Ok(Some(0));
    }
    if needle.len() > haystack.len() {
        return Ok(None);
    }
    let first = needle[0];
    let rest = &needle[1..];
    let last_start = haystack.len() - needle.len();
    let mut pos = 0usize;
    while pos <= last_start {
        ticker.tick()?;
        let Some(rel) = haystack[pos..=last_start].iter().position(|&b| b == first) else {
            return Ok(None);
        };
        let hit = pos + rel;
        if haystack[hit + 1..hit + 1 + rest.len()] == *rest {
            return Ok(Some(hit));
        }
        pos = hit + 1;
    }
    Ok(None)
}

/// 0-based start offset corresponding to `posrelatI(pos, len) - 1` in
/// `lstrlib.c`. May exceed `len` when `pos > len + 1`.
fn start_offset(pos: i64, len: usize) -> usize {
    if pos > 0 {
        usize::try_from(pos - 1).unwrap_or(usize::MAX)
    } else if pos == 0 {
        0
    } else {
        let len_i64 = i64::try_from(len).unwrap_or(i64::MAX);
        if pos < -len_i64 {
            0
        } else {
            usize::try_from(len_i64 + pos).unwrap_or(0)
        }
    }
}

fn str_find_aux(
    lua: &Lua,
    watch: &Watch,
    limits: Limits,
    args: MultiValue,
    is_find: bool,
) -> mlua::Result<MultiValue> {
    let fname = if is_find { "find" } else { "match" };
    let args: Vec<Value> = args.into_iter().collect();
    let s_str = check_string(lua, &args, 0, fname)?;
    let p_str = check_string(lua, &args, 1, fname)?;
    let init_arg = opt_integer(lua, &args, 2, 1, fname)?;
    let plain = is_find && args.get(3).is_some_and(lua_truthy);

    let mut ticker = Ticker::new(watch, limits.time)?;
    let s_bytes = s_str.as_bytes();
    let p_bytes = p_str.as_bytes();
    let init = start_offset(init_arg, s_bytes.len());
    if init > s_bytes.len() {
        return Ok(MultiValue::from_vec(vec![Value::Nil]));
    }

    if is_find && (plain || no_specials(&p_bytes)) {
        if let Some(rel) = find_plain(&s_bytes[init..], &p_bytes, &mut ticker)? {
            let start = to_lua_idx(init + rel) + 1;
            let end = to_lua_idx(init + rel + p_bytes.len());
            return Ok(MultiValue::from_vec(vec![
                Value::Integer(start),
                Value::Integer(end),
            ]));
        }
        return Ok(MultiValue::from_vec(vec![Value::Nil]));
    }

    let (anchor, pat) = match p_bytes.strip_prefix(b"^") {
        Some(rest) => (true, rest),
        None => (false, &p_bytes[..]),
    };
    let mut ms = MatchState::new(&s_bytes, pat, &mut ticker);
    let mut s1 = init;
    loop {
        ms.ticker.tick()?;
        ms.reset();
        if let Some(res) = ms.match_at(s1, 0)? {
            if is_find {
                let mut out = Vec::with_capacity(ms.level + 2);
                out.push(Value::Integer(to_lua_idx(s1) + 1));
                out.push(Value::Integer(to_lua_idx(res)));
                out.extend(ms.push_captures(lua, None)?);
                return Ok(MultiValue::from_vec(out));
            }
            let caps = ms.push_captures(lua, Some((s1, res)))?;
            return Ok(MultiValue::from_vec(caps));
        }
        if anchor || s1 >= s_bytes.len() {
            break;
        }
        s1 += 1;
    }

    Ok(MultiValue::from_vec(vec![Value::Nil]))
}

fn str_gmatch(
    lua: &Lua,
    watch: &Rc<Watch>,
    limits: Limits,
    args: MultiValue,
) -> mlua::Result<Function> {
    let args: Vec<Value> = args.into_iter().collect();
    let s_str = check_string(lua, &args, 0, "gmatch")?;
    let p_str = check_string(lua, &args, 1, "gmatch")?;
    let init_arg = opt_integer(lua, &args, 2, 1, "gmatch")?;
    watch.check_deadline(limits.time)?;

    let len = s_str.as_bytes().len();
    let init = start_offset(init_arg, len);
    let mut cur = if init > len { len + 1 } else { init };
    let mut lastmatch: Option<usize> = None;
    let watch = Rc::clone(watch);

    lua.create_function_mut(move |lua, (): ()| {
        let mut ticker = Ticker::new(&watch, limits.time)?;
        let s_bytes = s_str.as_bytes();
        let p_bytes = p_str.as_bytes();
        let mut ms = MatchState::new(&s_bytes, &p_bytes, &mut ticker);
        while cur <= s_bytes.len() {
            ms.ticker.tick()?;
            ms.reset();
            let matched = ms.match_at(cur, 0)?;
            if let Some(e) = matched.filter(|&e| Some(e) != lastmatch) {
                let start = cur;
                cur = e;
                lastmatch = Some(e);
                let caps = ms.push_captures(lua, Some((start, e)))?;
                return Ok(MultiValue::from_vec(caps));
            }
            cur += 1;
        }
        Ok(MultiValue::new())
    })
}

enum Repl {
    Bytes(LuaString),
    Function(Function),
    Table(Table),
}

struct GsubOut<'a> {
    lua: &'a Lua,
    watch: &'a Watch,
    memory_limit: usize,
    src: &'a [u8],
    buf: Vec<u8>,
}

impl<'a> GsubOut<'a> {
    fn push(&mut self, chunk: &[u8]) -> mlua::Result<()> {
        if chunk.is_empty() {
            return Ok(());
        }
        let needed = self
            .buf
            .len()
            .checked_add(chunk.len())
            .and_then(|n| n.checked_add(self.lua.used_memory()));
        if needed.is_none_or(|total| total > self.memory_limit) {
            self.watch.mark_out_of_memory();
            return Err(mlua::Error::MemoryError(String::new()));
        }
        self.buf.try_reserve(chunk.len()).map_err(|_| {
            self.watch.mark_out_of_memory();
            mlua::Error::MemoryError(String::new())
        })?;
        self.buf.extend_from_slice(chunk);
        Ok(())
    }

    fn add_string_repl(
        &mut self,
        ms: &MatchState<'_, '_>,
        s: usize,
        e: usize,
        news: &[u8],
    ) -> mlua::Result<()> {
        let mut rest = news;
        while let Some(esc) = rest.iter().position(|&b| b == L_ESC) {
            self.push(&rest[..esc])?;
            let Some(&tag) = rest.get(esc + 1) else {
                return Err(runtime_err("invalid use of '%' in replacement string"));
            };
            if tag == L_ESC {
                self.push(&[L_ESC])?;
            } else if tag == b'0' {
                self.push(&self.src[s..e])?;
            } else if tag.is_ascii_digit() {
                match ms.one_capture(usize::from(tag - b'1'), Some((s, e)))? {
                    ResolvedCapture::Bytes(bytes) => self.push(bytes)?,
                    ResolvedCapture::Position(pos) => {
                        let text = pos.to_string();
                        self.push(text.as_bytes())?;
                    }
                }
            } else {
                return Err(runtime_err("invalid use of '%' in replacement string"));
            }
            rest = &rest[esc + 2..];
        }
        self.push(rest)
    }

    fn apply_repl(
        &mut self,
        ms: &MatchState<'_, '_>,
        s: usize,
        e: usize,
        repl: &Repl,
    ) -> mlua::Result<bool> {
        let val = match repl {
            Repl::Bytes(news) => {
                self.add_string_repl(ms, s, e, &news.as_bytes())?;
                return Ok(true);
            }
            Repl::Function(func) => {
                let caps = ms.push_captures(self.lua, Some((s, e)))?;
                func.call::<Value>(MultiValue::from_vec(caps))?
            }
            Repl::Table(table) => {
                let key = ms.one_capture_value(self.lua, 0, Some((s, e)))?;
                table.get::<Value>(key)?
            }
        };
        match val {
            Value::Nil | Value::Boolean(false) => {
                self.push(&self.src[s..e])?;
                Ok(false)
            }
            Value::String(s_val) => {
                self.push(&s_val.as_bytes())?;
                Ok(true)
            }
            num @ (Value::Integer(_) | Value::Number(_)) => {
                let coerced = self
                    .lua
                    .coerce_string(num)?
                    .ok_or_else(|| runtime_err("invalid replacement value (a number)"))?;
                self.push(&coerced.as_bytes())?;
                Ok(true)
            }
            other => Err(runtime_err(format!(
                "invalid replacement value (a {})",
                lua_type_name(&other)
            ))),
        }
    }
}

fn str_gsub(
    lua: &Lua,
    watch: &Watch,
    limits: Limits,
    args: MultiValue,
) -> mlua::Result<(LuaString, i64)> {
    let args: Vec<Value> = args.into_iter().collect();
    let src_str = check_string(lua, &args, 0, "gsub")?;
    let pat_str = check_string(lua, &args, 1, "gsub")?;
    let repl = check_repl(lua, &args, 2)?;
    let srcl = src_str.as_bytes().len();
    let default_max = i64::try_from(srcl)
        .ok()
        .and_then(|n| n.checked_add(1))
        .unwrap_or(i64::MAX);
    let max_s = opt_integer(lua, &args, 3, default_max, "gsub")?;

    let mut ticker = Ticker::new(watch, limits.time)?;
    let src_bytes = src_str.as_bytes();
    let pat_bytes = pat_str.as_bytes();
    let (anchor, pat) = match pat_bytes.strip_prefix(b"^") {
        Some(rest) => (true, rest),
        None => (false, &pat_bytes[..]),
    };

    let mut out = GsubOut {
        lua,
        watch,
        memory_limit: limits.memory,
        src: &src_bytes,
        buf: Vec::new(),
    };

    let mut src_pos = 0usize;
    let mut copied_up_to = 0usize;
    let mut lastmatch: Option<usize> = None;
    let mut n: i64 = 0;
    let mut changed = false;

    while n < max_s {
        ticker.tick()?;
        let matched = {
            let mut ms = MatchState::new(&src_bytes, pat, &mut ticker);
            let res = ms.match_at(src_pos, 0)?;
            match res.filter(|&e| Some(e) != lastmatch) {
                Some(e) => {
                    n += 1;
                    out.push(&src_bytes[copied_up_to..src_pos])?;
                    changed |= out.apply_repl(&ms, src_pos, e, &repl)?;
                    Some(e)
                }
                None => None,
            }
        };
        // Re-check right after any Lua callback/metamethod inside `apply_repl`.
        watch.check_deadline(limits.time)?;
        if let Some(e) = matched {
            src_pos = e;
            copied_up_to = e;
            lastmatch = Some(e);
        } else if src_pos < src_bytes.len() {
            src_pos += 1;
        } else {
            break;
        }
        if anchor {
            break;
        }
    }

    if !changed {
        drop(out);
        drop(src_bytes);
        return Ok((src_str, n));
    }

    out.push(&src_bytes[copied_up_to..])?;
    let buf = out.buf;
    drop(src_bytes);
    let result = lua.create_string(&buf).inspect_err(|e| {
        if matches!(e, mlua::Error::MemoryError(_)) {
            watch.mark_out_of_memory();
        }
    })?;
    Ok((result, n))
}

fn check_string(lua: &Lua, args: &[Value], idx: usize, fname: &str) -> mlua::Result<LuaString> {
    let Some(val) = args.get(idx) else {
        return Err(arg_err(idx + 1, fname, "string expected, got no value"));
    };
    match val {
        Value::String(s) => Ok(s.clone()),
        Value::Integer(_) | Value::Number(_) => lua
            .coerce_string(val.clone())?
            .ok_or_else(|| arg_err(idx + 1, fname, "string expected, got number")),
        other => Err(arg_err(
            idx + 1,
            fname,
            &format!("string expected, got {}", lua_type_name(other)),
        )),
    }
}

fn opt_integer(
    lua: &Lua,
    args: &[Value],
    idx: usize,
    default: i64,
    fname: &str,
) -> mlua::Result<i64> {
    let Some(val) = args.get(idx) else {
        return Ok(default);
    };
    if matches!(val, Value::Nil) {
        return Ok(default);
    }
    if let Some(i) = lua.coerce_integer(val.clone())? {
        return Ok(i);
    }
    if lua.coerce_number(val.clone())?.is_some() {
        Err(arg_err(
            idx + 1,
            fname,
            "number has no integer representation",
        ))
    } else {
        Err(arg_err(
            idx + 1,
            fname,
            &format!("number expected, got {}", lua_type_name(val)),
        ))
    }
}

fn check_repl(lua: &Lua, args: &[Value], idx: usize) -> mlua::Result<Repl> {
    let Some(val) = args.get(idx) else {
        return Err(arg_err(
            idx + 1,
            "gsub",
            "string/function/table expected, got no value",
        ));
    };
    match val {
        Value::String(s) => Ok(Repl::Bytes(s.clone())),
        Value::Integer(_) | Value::Number(_) => {
            let s = lua.coerce_string(val.clone())?.ok_or_else(|| {
                arg_err(
                    idx + 1,
                    "gsub",
                    "string/function/table expected, got number",
                )
            })?;
            Ok(Repl::Bytes(s))
        }
        Value::Function(f) => Ok(Repl::Function(f.clone())),
        Value::Table(t) => Ok(Repl::Table(t.clone())),
        other => Err(arg_err(
            idx + 1,
            "gsub",
            &format!(
                "string/function/table expected, got {}",
                lua_type_name(other)
            ),
        )),
    }
}

fn lua_truthy(val: &Value) -> bool {
    !matches!(val, Value::Nil | Value::Boolean(false))
}

fn lua_type_name(val: &Value) -> &'static str {
    match val {
        Value::Nil => "nil",
        Value::Boolean(_) => "boolean",
        Value::LightUserData(_) => "light userdata",
        Value::Integer(_) | Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Table(_) => "table",
        Value::Function(_) => "function",
        Value::Thread(_) => "thread",
        Value::UserData(_) => "userdata",
        Value::Error(_) => "error",
        Value::Other(_) => "other",
    }
}

fn to_lua_idx(idx: usize) -> i64 {
    i64::try_from(idx).unwrap_or(i64::MAX)
}

fn runtime_err(msg: impl Into<String>) -> mlua::Error {
    mlua::Error::RuntimeError(msg.into())
}

fn arg_err(arg: usize, fname: &str, extra: &str) -> mlua::Error {
    mlua::Error::RuntimeError(format!("bad argument #{arg} to '{fname}' ({extra})"))
}

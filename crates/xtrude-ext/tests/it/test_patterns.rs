// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! Differential tests comparing `Runtime`'s deadline-checked Lua 5.4 pattern
//! matcher against Lua 5.4's built-in C `string` library.

use mlua::{Lua, LuaOptions, MultiValue, StdLib, Value};
use xtrude_ext::Runtime;

#[derive(Debug, PartialEq)]
enum NormVal {
    Nil,
    Bool(bool),
    Int(i64),
    Num(u64),
    Bytes(Vec<u8>),
    Other(String),
}

fn normalize(vals: MultiValue) -> Vec<NormVal> {
    vals.into_iter()
        .map(|v| match v {
            Value::Nil => NormVal::Nil,
            Value::Boolean(b) => NormVal::Bool(b),
            Value::Integer(i) => NormVal::Int(i),
            Value::Number(n) => NormVal::Num(n.to_bits()),
            Value::String(s) => NormVal::Bytes(s.as_bytes().to_vec()),
            other => NormVal::Other(format!("{other:?}")),
        })
        .collect()
}

/// Strips any leading `chunk:line: ` prefix so the core error text of C Lua
/// and Rust callbacks can be compared directly.
fn core_error(msg: &str) -> &str {
    let first_line = msg.lines().next().unwrap_or(msg).trim();
    if let Some((_, rest)) = first_line.split_once(".lua:") {
        if let Some((_, tail)) = rest.split_once(": ") {
            return tail;
        }
    }
    first_line
}

struct Harness {
    rt: Runtime,
    raw: Lua,
}

impl Harness {
    fn new() -> Self {
        let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8;
        Harness {
            rt: Runtime::new().expect("sandboxed runtime"),
            raw: Lua::new_with(libs, LuaOptions::default()).expect("reference Lua 5.4"),
        }
    }

    fn check_all(&self, cases: &[&str]) {
        for &src in cases {
            self.check(src);
        }
    }

    fn check(&self, src: &str) {
        let got = self.rt.run_chunk::<MultiValue>(src, "diff.lua");
        let want = self
            .raw
            .load(src)
            .set_name("@diff.lua")
            .call::<MultiValue>(());
        match (got, want) {
            (Ok(g), Ok(w)) => {
                assert_eq!(normalize(g), normalize(w), "value mismatch for:\n{src}");
            }
            (Err(ge), Err(we)) => {
                let we_str = we.to_string();
                let g_core = core_error(&ge.message);
                let w_core = core_error(&we_str);
                assert_eq!(
                    g_core, w_core,
                    "error mismatch for:\n{src}\n  got:  {}\n  want: {}",
                    ge.message, we_str
                );
            }
            (Ok(g), Err(we)) => {
                panic!(
                    "expected error for:\n{src}\n  got Ok({:?})\n  want Err({we})",
                    normalize(g)
                );
            }
            (Err(ge), Ok(w)) => {
                panic!(
                    "unexpected error for:\n{src}\n  got Err({})\n  want Ok({:?})",
                    ge.message,
                    normalize(w)
                );
            }
        }
    }
}

#[test]
fn character_classes_match_c_lua_across_all_256_bytes() {
    let h = Harness::new();
    let build_all_bytes = "local t = {} for i = 0, 255 do t[i + 1] = string.char(i) end local all = table.concat(t)\n";
    for cl in [
        "a", "c", "d", "g", "l", "p", "s", "u", "w", "x", "z", "A", "C", "D", "G", "L", "P", "S",
        "U", "W", "X", "Z",
    ] {
        let code = format!(
            "{build_all_bytes}\
             local out = {{}}\n\
             for pos in all:gmatch('()%{cl}') do out[#out + 1] = pos end\n\
             local replaced, n = all:gsub('%{cl}', '#')\n\
             return table.concat(out, ','), replaced, n"
        );
        h.check(&code);
    }
    // Explicit vertical-tab (0x0b) check for `%s` / `%S`.
    h.check("return ('a\\x0bb'):find('%s'), ('a\\x0bb'):find('%S', 2)");
    // Non-magic escaped letters match themselves literally.
    h.check("return ('qQ_%-'):find('%q%Q%_%-'), ('[b][f][1]'):match('[%b][%f][%1]')");
}

#[test]
fn bracket_sets_and_quantifiers_match_c_lua() {
    let h = Harness::new();
    h.check_all(&[
        "return ('abc_123-XYZ'):match('^[a-z0-9_%-]+$')",
        "return ('hello123'):match('^[^0-9]+'), ('hello123'):find('[^a-z]+')",
        "return (']a['):match('([]a]+)'), ('b]a'):match('([^]a]+)')",
        "return (']'):find('[]]'), ('x'):find('[^]]'), (']'):find('[^]]')",
        "return ('a-b'):match('([a-]+)'), ('-ab'):match('([-a]+)')",
        "return ('a-5'):match('([%a-%d]+)'), ('a%d'):match('([a-%d]+)')",
        "return (']%'):match('([%]%%]+)')",
        // Greedy vs shortest quantifiers and `?` / `+`.
        "return ('abcbcb'):match('(a.*b)'), ('abcbcb'):match('(a.-b)')",
        "return ('aaab'):match('^a+b$'), ('b'):match('^a+b$'), ('b'):match('^a*b$')",
        "return ('ab'):match('^a?b$'), ('b'):match('^a?b$'), ('aab'):match('^a?a?b$')",
        "return ('ab'):find('x*'), ('ab'):find('x-'), ('ab'):find('x?')",
        // Anchors `^` and `$`, plus mid-pattern non-special `^` and `$`.
        "return ('abc'):find('^bc'), ('abc'):find('^ab'), ('abc'):find('bc$'), ('abc'):find('ab$')",
        "return ('a$b'):find('a$b'), ('$$$a'):match('^$*a$'), ('a^b'):find('a^b')",
        // In `gmatch`, a leading `^` is literal, not an anchor.
        "local t = {} for m in ('^a ^b c'):gmatch('^%a') do t[#t + 1] = m end return table.concat(t, ',')",
    ]);
}

#[test]
fn captures_positions_and_backreferences_match_c_lua() {
    let h = Harness::new();
    h.check_all(&[
        "return ('2026-12-15'):find('(%d+)-(%d+)-(%d+)')",
        "return ('2026-12-15'):match('(%d+)-(%d+)-(%d+)')",
        "return ('((abc))'):match('(((a)(b)(c)))')",
        // Backreferences `%1`..`%9`.
        "return ([[x = 'hello', y = \"world\"]]):match([[(['\"])(.-)%1]])",
        "local t = {} for q, s in ([[a='1' b=\"2\" c='3']]):gmatch([[(['\"])(.-)%1]]) do t[#t + 1] = q .. s end return table.concat(t, ';')",
        "return ('abab'):match('^(..)%1$'), ('abac'):match('^(..)%1$')",
        // Position captures `()` across find, match, gmatch, gsub.
        "return ('abc'):find('()b()')",
        "return ('abc'):match('()b()'), (''):match('()')",
        "local t = {} for p in ('abc'):gmatch('()') do t[#t + 1] = p end return table.concat(t, ',')",
        "local t = {} for p in (''):gmatch('()') do t[#t + 1] = p end return table.concat(t, ',')",
        "return ('abc'):gsub('()b()', '[%1-%2]')",
        "return ('abc'):gsub('()', { [1] = '^', [4] = '$' })",
        "return ('abc'):gsub('()%a()', function(a, b) return tostring(a) .. ':' .. tostring(b) end)",
        // Backreferencing a position capture never matches and does not error.
        "return ('11abc'):match('()%1')",
        // Up to 32 captures succeed; 33rd capture errors.
        "local pat = ('(.)'):rep(32) return (#{ ('a'):rep(32):match(pat) })",
        "local pat = ('(.)'):rep(33) return ('a'):rep(33):match(pat)",
    ]);
}

#[test]
fn balanced_and_frontier_patterns_match_c_lua() {
    let h = Harness::new();
    h.check_all(&[
        "return ('f(a + (b * (c - 1))) + 2'):match('(%b())')",
        "return ('{a{b}c'):match('%b{}')",
        // Same open and close character in `%b`.
        "return ('say \"hello\" and \"world\"'):match('%b\"\"')",
        "local t = {} for s in ('|a| |b| |c|'):gmatch('%b||') do t[#t + 1] = s end return table.concat(t, ',')",
        // Frontier `%f[set]` at start (virtual `\\0`), middle, end (virtual `\\0`), and real `\\0`.
        "local t = {} for w in ('THE (QUICK) br0wn_fox'):gmatch('%f[%w]%w+%f[%W]') do t[#t + 1] = w end return table.concat(t, ',')",
        "return ('abc'):gsub('%f[%z]', '!'), (''):gsub('%f[%z]', '!')",
        "return ('abc'):gsub('%f[%a]', '<'), ('abc'):gsub('%f[^%a]', '>')",
        "return ('a\\0bc\\0'):gsub('%f[%z]', '|'), ('\\0abc'):gsub('%f[^%z]', '|')",
    ]);
}

#[test]
fn embedded_nul_bytes_and_init_offsets_match_c_lua() {
    let h = Harness::new();
    h.check_all(&[
        "return ('ab\\0cd\\0ef'):find('\\0cd\\0')",
        "return ('ab\\0cd\\0ef'):find('\\0cd\\0', 1, true)",
        "return ('ab\\0cd\\0ef'):find('%zcd%z')",
        "return ('ab\\0cd\\0ef'):match('(..)%z(..)%z(..)'), ('\\0\\0'):gsub('%z', 'Z')",
        "return ('a\\0b\\0c'):gsub('\\0', '-')",
        "return ('\\0a\\0'):match('%b\\0\\0')",
        // Plain search ignoring pattern specials and malformed patterns.
        "return ('a^$*+?.([%-b'):find('^$*+?.([%-', 1, true)",
        "return ('100% [ok'):find('% [', 1, true)",
        "return ('abc'):find('b', 1, 0), ('abc'):find('b', 1, ''), ('abc'):find('b', 1, false)",
    ]);

    // Exhaustive `init` sweep (-6..=7) across empty and non-empty subjects/patterns.
    for subj in ["''", "'abc'"] {
        for pat in ["''", "'b'", "'a*'", "'()'"] {
            for init in -6..=7 {
                h.check(&format!("return ({subj}):find({pat}, {init})"));
                h.check(&format!("return ({subj}):match({pat}, {init})"));
                h.check(&format!(
                    "local t = {{}} for x in ({subj}):gmatch({pat}, {init}) do t[#t + 1] = tostring(x) end return table.concat(t, ',')"
                ));
            }
        }
    }
}

#[test]
fn gmatch_and_gsub_modes_and_coercions_match_c_lua() {
    let h = Harness::new();
    h.check_all(&[
        // Empty-match stepping in gmatch and gsub.
        "local t = {} for x in ('abc'):gmatch('a*') do t[#t + 1] = '[' .. x .. ']' end return table.concat(t, ',')",
        "return ('abc'):gsub('a*', 'X'), (''):gsub('a*', 'X'), ('ab'):gsub('', '/')",
        // String replacement escapes (`%0`, `%1` with 0 captures, `%%`, `n` limit).
        "return ('hello world'):gsub('%w+', '%0-%0', 1)",
        "return ('hello world'):gsub('%w+', '[%1]')",
        "return ('a+b'):gsub('+', '%%'), ('abc'):gsub('.', 'x', 0), ('abc'):gsub('.', 'x', 2), ('abc'):gsub('.', 'x', -1)",
        // Table replacements (nil, false, numbers, strings, `__index` metamethod).
        "return ('a b c'):gsub('%a', { a = 'A', b = false, c = 99 })",
        "return ('a b'):gsub('%a', { a = false, b = nil })",
        "local mt = setmetatable({}, { __index = function(_, k) return k:upper() end }) return ('hi'):gsub('%a', mt)",
        // Function replacements (nil, false, numbers, multiple captures, errors).
        "return ('10 20 30'):gsub('(%d+)', function(s) local n = tonumber(s) if n > 15 then return n * 2 end return false end)",
        "return ('x=1, y=2'):gsub('(%a+)=(%d+)', function(k, v) return k .. ':' .. v end)",
        "return ('abc'):gsub('.', function() error('stop inside callback') end)",
        // Number-to-string argument coercion and method syntax.
        "return (12345):find(23), string.find(12345, '34', '2')",
        "return string.match(100200, '20+'), string.gsub(12321, 2, 9)",
        "local t = {} for d in string.gmatch(1234, '%d') do t[#t + 1] = d end return table.concat(t, '-')",
        // Re-entrant `gsub` (a callback invoking `gsub`/`match` with `%b{}` as in Lua's `pm.lua`).
        "local function tex2xml(s)\n\
           return (s:gsub('\\\\(%a+)(%b{})', function(tag, body)\n\
             return string.format('<%s>%s</%s>', tag, tex2xml(body:sub(2, -2)), tag)\n\
           end))\n\
         end\n\
         return tex2xml('a \\\\bold{hello \\\\em{world}} b')",
        // Mixed position and slice captures in `gmatch`.
        "local t = {} for i, w, j in ('one two'):gmatch('()(%w+)()') do t[#t + 1] = i .. ':' .. w .. ':' .. j end return table.concat(t, ';')",
    ]);
}

#[test]
fn malformed_patterns_and_complexity_cap_match_c_lua() {
    let h = Harness::new();
    h.check_all(&[
        "return ('abc'):find('%')",
        "return ('abc'):find('abc%')",
        "return ('abc'):find('[abc')",
        "return ('abc'):find('[abc%]')",
        "return ('abc'):find('[%')",
        "return ('abc'):find('%b')",
        "return ('abc'):find('%b(')",
        "return ('abc'):find('%f')",
        "return ('abc'):find('%fa')",
        "return ('abc'):find('%0')",
        "return ('abc'):find('%1')",
        "return ('abc'):find('(a)%2')",
        "return ('abc'):find('(a%1)')",
        "return ('abc'):find('a)b')",
        // Unfinished capture: errors when matched and read, returns nil when unmatched,
        // and succeeds in `gsub` when the replacement string never reads capture 1.
        "return ('a'):find('(a')",
        "return ('b'):find('(a')",
        "return ('a'):gsub('(a', 'x')",
        "return ('a'):gsub('(a', '%1')",
        "return ('a'):gsub('(a', {})",
        // Invalid `gsub` replacements.
        "return ('a'):gsub('a', '%')",
        "return ('a'):gsub('a', '%x')",
        "return ('a'):gsub('a', '%2')",
        "return ('a'):gsub('a', function() return true end)",
        "return ('a'):gsub('a', function() return {} end)",
        "return ('a'):gsub('a', { a = {} })",
        // `MAXCCALLS = 200` recursion boundary: 199 succeeds, 200 raises `pattern too complex`.
        "return ('a'):rep(200):find(('a?'):rep(199))",
        "return ('a'):rep(200):find(('a?'):rep(200))",
        // Argument type and arity errors on `string.*`.
        "return string.find()",
        "return string.find('a')",
        "return string.find(true, 'a')",
        "return string.find('a', 'a', 'bad')",
        "return string.find('a', 'a', 1.5)",
        "return string.gmatch('a', {})",
        "return string.gsub('a', 'a')",
        "return string.gsub('a', 'a', true)",
    ]);
}

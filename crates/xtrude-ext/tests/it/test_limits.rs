// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! The time and memory limits end a run with an error.

use xtrude_ext::ErrorKind;

use crate::common;

#[test]
fn endless_loop_hits_the_time_limit() {
    let rt = common::tight_runtime();
    let err = rt
        .run_chunk::<()>("while true do end", "loop.lua")
        .expect_err("the loop must be stopped");
    assert_eq!(err.kind, ErrorKind::TimeLimit);
    assert!(err.message.contains("time limit"), "{}", err.message);
}

#[test]
fn pcall_cannot_swallow_the_time_limit() {
    let rt = common::tight_runtime();
    let err = rt
        .run_chunk::<()>(
            "while true do pcall(function() while true do end end) end",
            "loop.lua",
        )
        .expect_err("the loop must be stopped");
    assert_eq!(err.kind, ErrorKind::TimeLimit);
    let err = rt
        .run_chunk::<()>(
            "while true do xpcall(function() while true do end end, function() end) end",
            "loop.lua",
        )
        .expect_err("the loop must be stopped");
    assert_eq!(err.kind, ErrorKind::TimeLimit);
}

#[test]
fn the_time_limit_is_per_run() {
    let rt = common::tight_runtime();
    assert!(rt.run_chunk::<()>("while true do end", "loop.lua").is_err());
    let n: i64 = rt
        .run_chunk(
            "local n = 0 for i = 1, 1000 do n = n + i end return n",
            "sum.lua",
        )
        .expect("a short run after an aborted one");
    assert_eq!(n, 500_500);
}

#[test]
fn huge_allocation_hits_the_memory_limit() {
    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>("local s = string.rep('x', 1 << 30)", "big.lua")
        .expect_err("the allocation must fail");
    assert_eq!(err.kind, ErrorKind::Memory);
    assert!(err.message.contains("16 MiB"), "{}", err.message);
}

#[test]
fn growing_table_hits_the_memory_limit() {
    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>("local t = {} while true do t[#t + 1] = {} end", "grow.lua")
        .expect_err("the table must stop growing");
    assert_eq!(err.kind, ErrorKind::Memory);
}

#[test]
fn pcall_cannot_swallow_the_memory_limit() {
    let want = "The script went over its memory limit (16 MiB).";

    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>(
            "pcall(function() return string.rep('x', 1 << 30) end)\nerror('kept running')",
            "pcall_big.lua",
        )
        .expect_err("pcall must not catch a memory error");
    assert_eq!(err.kind, ErrorKind::Memory);
    assert_eq!(err.message, want);

    // Zero-headroom growth where the outer loop itself allocates nothing.
    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>(
            "local t = {}\nlocal function grow() t[#t + 1] = {} end\nwhile true do pcall(grow) end",
            "pcall_grow.lua",
        )
        .expect_err("pcall loop must stop at the memory limit");
    assert_eq!(err.kind, ErrorKind::Memory);
    assert_eq!(err.message, want);

    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>(
            "local t = {} while true do pcall(function() t[#t + 1] = {} end) end",
            "pcall_closure_grow.lua",
        )
        .expect_err("pcall closure loop must stop at the memory limit");
    assert_eq!(err.kind, ErrorKind::Memory);
    assert_eq!(err.message, want);

    // Memory error raised inside a Rust callback (`xtrude.vec`) wrapped by `pcall`.
    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>(
            "local t = {}\n\
             local vec = xtrude.vec\n\
             while true do pcall(function() t[#t + 1] = vec(1, 2, 3) end) end",
            "pcall_rust_cb.lua",
        )
        .expect_err("pcall around a Rust callback must stop at the memory limit");
    assert_eq!(err.kind, ErrorKind::Memory);
    assert_eq!(err.message, want);
}

#[test]
fn xpcall_cannot_swallow_the_memory_limit() {
    let want = "The script went over its memory limit (16 MiB).";

    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>(
            "handler_ran = false\n\
             xpcall(\n\
               function() return string.rep('x', 1 << 30) end,\n\
               function(err) handler_ran = true return 'handled' end\n\
             )\n\
             error('kept running')",
            "xpcall_big.lua",
        )
        .expect_err("xpcall must not catch a memory error");
    assert_eq!(err.kind, ErrorKind::Memory);
    assert_eq!(err.message, want);
    let handler_ran: bool = rt
        .run_chunk("return handler_ran", "check.lua")
        .expect("a short run after an aborted one");
    assert!(
        !handler_ran,
        "xpcall message handler must not run on a memory error"
    );

    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>(
            "local t = {}\n\
             local function grow() t[#t + 1] = string.rep('x', 1024) end\n\
             local function handle() return 'handled' end\n\
             while true do xpcall(grow, handle) end",
            "xpcall_grow.lua",
        )
        .expect_err("xpcall loop must stop at the memory limit");
    assert_eq!(err.kind, ErrorKind::Memory);
    assert_eq!(err.message, want);

    // An allocation failure inside xpcall's message handler also aborts outer pcall.
    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>(
            "pcall(function()\n\
               xpcall(\n\
                 function() error('boom') end,\n\
                 function() return string.rep('x', 1 << 30) end\n\
               )\n\
             end)",
            "xpcall_handler_oom.lua",
        )
        .expect_err("memory error in xpcall handler must abort");
    assert_eq!(err.kind, ErrorKind::Memory);
    assert_eq!(err.message, want);
}

#[test]
fn pcall_and_xpcall_still_catch_ordinary_errors() {
    let rt = common::memory_runtime();
    let (ok1, code, ok2, transformed, ok3, nested_err): (bool, i64, bool, i64, bool, String) = rt
        .run_chunk(
            "local ok1, e1 = pcall(function() error({ code = 42 }) end)\n\
             local ok2, e2 = xpcall(\n\
               function(a, b) error({ sum = a + b }) end,\n\
               function(e) return e.sum * 2 end,\n\
               10, 11\n\
             )\n\
             local ok3, e3 = xpcall(\n\
               function() error('first') end,\n\
               function() error('second') end\n\
             )\n\
             return ok1, e1.code, ok2, e2, ok3, e3",
            "ordinary.lua",
        )
        .expect("ordinary protected calls still work");
    assert!(!ok1);
    assert_eq!(code, 42);
    assert!(!ok2);
    assert_eq!(transformed, 42);
    assert!(!ok3);
    assert_eq!(nested_err, "error in error handling");
}

#[test]
fn pattern_backtracking_hits_the_time_limit() {
    // 20 greedy `a*` items on a 30-byte subject explore C(51, 21) ~ 2.5e13
    // states (~35 hours in unmodified C Lua); the 200 ms deadline stops each
    // pattern function promptly.
    let cases = [
        (
            "find",
            "return string.find(('a'):rep(30), ('a*'):rep(20) .. 'b')",
        ),
        (
            "method_find",
            "return ('a'):rep(30):find(('a*'):rep(20) .. 'b')",
        ),
        (
            "match",
            "return string.match(('a'):rep(30), ('a*'):rep(20) .. 'b')",
        ),
        (
            "gmatch",
            "for _ in string.gmatch(('a'):rep(30), ('a*'):rep(20) .. 'b') do end",
        ),
        (
            "gsub",
            "return string.gsub(('a'):rep(30), ('a*'):rep(20) .. 'b', '')",
        ),
    ];
    for (name, src) in cases {
        let rt = common::tight_runtime();
        let t0 = std::time::Instant::now();
        let err = rt
            .run_chunk::<mlua::MultiValue>(src, name)
            .expect_err("backtracking pattern must hit the time limit");
        let elapsed = t0.elapsed();
        assert_eq!(err.kind, ErrorKind::TimeLimit, "{name}: {}", err.message);
        assert!(
            err.message.contains("time limit"),
            "{name}: {}",
            err.message
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "{name} took {elapsed:?}"
        );
    }
}

#[test]
fn pcall_and_xpcall_cannot_swallow_pattern_time_limit() {
    let rt = common::tight_runtime();
    let err = rt
        .run_chunk::<()>(
            "pcall(function() return ('a'):rep(30):find(('a*'):rep(20) .. 'b') end)\n\
             error('kept running')",
            "pcall_pat.lua",
        )
        .expect_err("pcall must not catch a pattern time-limit error");
    assert_eq!(err.kind, ErrorKind::TimeLimit);

    let rt = common::tight_runtime();
    let err = rt
        .run_chunk::<()>(
            "handler_ran = false\n\
             xpcall(\n\
               function() return ('a'):rep(30):gsub(('a*'):rep(20) .. 'b', '') end,\n\
               function() handler_ran = true return 'handled' end\n\
             )\n\
             error('kept running')",
            "xpcall_pat.lua",
        )
        .expect_err("xpcall must not catch a pattern time-limit error");
    assert_eq!(err.kind, ErrorKind::TimeLimit);
    let handler_ran: bool = rt
        .run_chunk("return handler_ran", "check.lua")
        .expect("a short run after an aborted one");
    assert!(
        !handler_ran,
        "xpcall message handler must not run on a pattern timeout"
    );
}

#[test]
fn gsub_output_respects_the_memory_limit() {
    let want = "The script went over its memory limit (16 MiB).";
    let rt = common::memory_runtime();
    let err = rt
        .run_chunk::<()>(
            "pcall(function() return ('a'):rep(16384):gsub('a', ('b'):rep(2048)) end)\n\
             error('kept running')",
            "gsub_oom.lua",
        )
        .expect_err("oversized gsub output must hit the memory limit");
    assert_eq!(err.kind, ErrorKind::Memory);
    assert_eq!(err.message, want);
}

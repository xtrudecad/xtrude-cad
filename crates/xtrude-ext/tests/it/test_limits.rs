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

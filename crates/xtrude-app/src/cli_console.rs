// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! Parent console attachment for `--version` and `--check` on Windows.
//!
//! Release builds on Windows use the `windows` subsystem so launching the
//! editor never opens a console window. That also leaves stdout and stderr
//! detached when run from `cmd.exe` or PowerShell without redirection.
//!
//! Only commands that print and exit (`--version`, `--check`) attach to the
//! parent console. The GUI window must never attach: a process attached to a
//! terminal receives its Ctrl+C and is killed when the terminal closes, which
//! would lose the user's unsaved work.

/// Returns whether the command-line arguments (excluding argv[0]) select a
/// mode that prints to stdout/stderr and exits without opening a window.
pub fn prints_and_exits<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter()
        .any(|a| matches!(a.as_ref(), "--version" | "--check"))
}

/// Attaches to the parent process's console on Windows and binds any missing
/// standard output or standard error handle to `CONOUT$`.
///
/// Handles that are already valid (such as pipes or file redirections) are
/// saved before attaching and restored afterwards, because `AttachConsole`
/// overwrites the process's standard handles. If there is no parent console
/// (for example when started from Explorer), this silently does nothing.
#[cfg(windows)]
pub fn attach_parent_console() {
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE,
    };

    fn is_missing(handle: HANDLE) -> bool {
        handle.is_null() || handle == INVALID_HANDLE_VALUE
    }

    // Read both handles before attaching: AttachConsole replaces the process's
    // standard handles (even a redirected pipe or file), so any valid handle
    // must be restored afterwards.
    // SAFETY: GetStdHandle only reads the process's standard handle table.
    let orig_stdout = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    // SAFETY: GetStdHandle only reads the process's standard handle table.
    let orig_stderr = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    let need_stdout = is_missing(orig_stdout);
    let need_stderr = is_missing(orig_stderr);
    if !need_stdout && !need_stderr {
        return;
    }

    // SAFETY: AttachConsole attaches to the parent console if one exists and
    // returns 0 without side effects when there is no parent console.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return;
    }

    // Restore already-valid handles immediately so redirections survive even
    // if opening CONOUT$ below fails.
    if !need_stdout {
        // SAFETY: orig_stdout was a valid handle returned by GetStdHandle.
        unsafe {
            SetStdHandle(STD_OUTPUT_HANDLE, orig_stdout);
        }
    }
    if !need_stderr {
        // SAFETY: orig_stderr was a valid handle returned by GetStdHandle.
        unsafe {
            SetStdHandle(STD_ERROR_HANDLE, orig_stderr);
        }
    }

    // UTF-16 NUL-terminated "CONOUT$".
    const CONOUT: [u16; 8] = [
        b'C' as u16,
        b'O' as u16,
        b'N' as u16,
        b'O' as u16,
        b'U' as u16,
        b'T' as u16,
        b'$' as u16,
        0,
    ];

    // SAFETY: CONOUT is a valid NUL-terminated UTF-16 string; null pointers
    // are explicitly permitted for lpSecurityAttributes and hTemplateFile.
    let conout = unsafe {
        CreateFileW(
            CONOUT.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            core::ptr::null(),
            OPEN_EXISTING,
            0,
            core::ptr::null_mut(),
        )
    };
    if is_missing(conout) {
        return;
    }

    if need_stdout {
        // SAFETY: conout is a valid console output handle returned by CreateFileW.
        // It stays open for the lifetime of this short-lived CLI invocation.
        unsafe {
            SetStdHandle(STD_OUTPUT_HANDLE, conout);
        }
    }
    if need_stderr {
        // SAFETY: conout is a valid console output handle returned by CreateFileW.
        // It stays open for the lifetime of this short-lived CLI invocation.
        unsafe {
            SetStdHandle(STD_ERROR_HANDLE, conout);
        }
    }
}

/// No-op on non-Windows platforms, where terminals inherit stdout/stderr.
#[cfg(not(windows))]
pub fn attach_parent_console() {}

#[cfg(test)]
mod tests {
    use super::prints_and_exits;

    #[test]
    fn recognizes_print_and_exit_flags() {
        assert!(prints_and_exits(["--version"]));
        assert!(prints_and_exits(["--check"]));
        assert!(prints_and_exits(["part.xtrude", "--version"]));
        assert!(!prints_and_exits(["part.xtrude"]));
        assert!(!prints_and_exits::<[&str; 0], _>([]));
        assert!(!prints_and_exits(["--unknown"]));
    }
}

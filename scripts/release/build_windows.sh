#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
#
# Builds the 64-bit Windows portable zip and per-user Inno Setup installer,
# run with Git Bash on Windows:
#
#   xtrude-cad-X.Y.Z-x86_64-windows.zip
#     xtrude-cad-X.Y.Z-x86_64-windows/
#       xtrude.exe
#       xtrude-step.exe        the STEP helper, built with OpenCascade
#       msvcp140.dll           Visual C++ runtime DLLs (from VC\Redist\MSVC)
#       vcruntime140.dll
#       vcruntime140_1.dll
#       LICENSE   README.md   AUTHORS
#
#   xtrude-cad-X.Y.Z-x86_64-windows-setup.exe
#     the same files packaged with packaging/windows/xtrude-cad.iss
#
# The runtime DLLs are discovered from `dumpbin /dependents` on both
# executables and transitively on the copied DLLs themselves. Any
# dependency that is neither shipped nor a Windows 10/11 system DLL fails
# the build so an unshipped runtime dependency cannot slip into a release.
#
# Usage: scripts/release/build_windows.sh [output dir]
#   default output dir: target/release-dist/
# Cargo's target directory is $CARGO_TARGET_DIR when set, else target/.
set -euo pipefail

if [[ $# -gt 1 || "${1:-}" == -* ]]; then
    echo "usage: $0 [output dir]" >&2
    exit 2
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
OUT="${1:-target/release-dist}"
TARGET_DIR="${CARGO_TARGET_DIR:-target}"

for tool in cargo cygpath powershell.exe; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "error: required tool '$tool' not found on PATH" >&2
        exit 1
    fi
done

# Windows' built-in bsdtar writes ZIP archives with forward-slash entry paths
# (unlike PowerShell's Compress-Archive, which writes backslashes).
WIN_TAR="$(cygpath -u "${SYSTEMROOT:-C:\\Windows}")/System32/tar.exe"
if [[ ! -x "$WIN_TAR" ]]; then
    echo "error: Windows tar.exe not found at $WIN_TAR" >&2
    exit 1
fi

# Locate Visual Studio (for dumpbin.exe and the x64 VC++ CRT redist DLLs).
VSWHERE="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
if [[ ! -x "$VSWHERE" ]]; then
    if command -v vswhere.exe >/dev/null 2>&1; then
        VSWHERE="$(command -v vswhere.exe)"
    else
        echo "error: vswhere.exe not found (Visual Studio 2022 Build Tools required)" >&2
        exit 1
    fi
fi

VS_WIN="$(MSYS_NO_PATHCONV=1 "$VSWHERE" -latest -products '*' \
    -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 \
    -property installationPath | tr -d '\r')"
if [[ -z "$VS_WIN" ]]; then
    echo "error: Visual Studio with C++ x64 build tools not found via vswhere" >&2
    exit 1
fi
VS_DIR="$(cygpath -u "$VS_WIN")"

MSVC_VER_FILE="$VS_DIR/VC/Auxiliary/Build/Microsoft.VCToolsVersion.default.txt"
if [[ ! -f "$MSVC_VER_FILE" ]]; then
    echo "error: $MSVC_VER_FILE not found" >&2
    exit 1
fi
MSVC_VER="$(tr -d '\r\n' <"$MSVC_VER_FILE")"
DUMPBIN="$VS_DIR/VC/Tools/MSVC/$MSVC_VER/bin/Hostx64/x64/dumpbin.exe"
if [[ ! -x "$DUMPBIN" ]]; then
    echo "error: dumpbin.exe not found at $DUMPBIN" >&2
    exit 1
fi

REDIST_VER_FILE="$VS_DIR/VC/Auxiliary/Build/Microsoft.VCRedistVersion.default.txt"
if [[ ! -f "$REDIST_VER_FILE" ]]; then
    echo "error: $REDIST_VER_FILE not found" >&2
    exit 1
fi
REDIST_VER="$(tr -d '\r\n' <"$REDIST_VER_FILE")"
CRT_DIR=""
for d in "$VS_DIR/VC/Redist/MSVC/$REDIST_VER"/x64/Microsoft.VC*.CRT; do
    if [[ -d "$d" ]]; then
        CRT_DIR="$d"
        break
    fi
done
if [[ -z "$CRT_DIR" ]]; then
    echo "error: x64 VC++ CRT redist folder not found under $VS_DIR/VC/Redist/MSVC/$REDIST_VER/x64" >&2
    exit 1
fi

# Locate Inno Setup 6 (per-user and machine-wide install folders, or PATH).
ISCC=""
iscc_candidates=()
if [[ -n "${LOCALAPPDATA:-}" ]]; then
    iscc_candidates+=("$(cygpath -u "$LOCALAPPDATA")/Programs/Inno Setup 6/ISCC.exe")
fi
iscc_candidates+=(
    "/c/Program Files (x86)/Inno Setup 6/ISCC.exe"
    "/c/Program Files/Inno Setup 6/ISCC.exe"
)
for candidate in "${iscc_candidates[@]}"; do
    if [[ -x "$candidate" ]]; then
        ISCC="$candidate"
        break
    fi
done
if [[ -z "$ISCC" ]] && command -v ISCC.exe >/dev/null 2>&1; then
    ISCC="$(command -v ISCC.exe)"
fi
if [[ -z "$ISCC" ]]; then
    echo "error: ISCC.exe (Inno Setup 6) not found in per-user or machine-wide install folders" >&2
    exit 1
fi

# `cargo metadata` prints each package as {"name":…,"version":…,…}.
VERSION="$(cargo metadata --no-deps --format-version 1 --locked |
    sed -nE 's/.*"name":"xtrude-app","version":"([^"]+)".*/\1/p')"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+ ]]; then
    echo "error: could not read the workspace version from cargo metadata" >&2
    exit 1
fi
# Windows PE VersionInfoVersion requires numeric Major.Minor.Patch.Build
# (e.g. 0.2.0-rc.1 -> 0.2.0.0).
NUMERIC_VERSION="${VERSION%%[-+]*}".0
if [[ ! "$NUMERIC_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.0$ ]]; then
    echo "error: could not derive numeric Windows version from '$VERSION'" >&2
    exit 1
fi

NAME="xtrude-cad-$VERSION-x86_64-windows"

cargo build --release --locked -p xtrude-app
# OpenCascade's CMake files predate CMake 4, which refuses them without
# a policy minimum.
CMAKE_POLICY_VERSION_MINIMUM=3.5 \
    cargo build --release --locked -p xtrude-step --features occt

STAGE="$TARGET_DIR/release-dist-stage"
DIR="$STAGE/$NAME"
rm -rf "$STAGE"
mkdir -p "$DIR"

for bin in xtrude.exe xtrude-step.exe; do
    src="$TARGET_DIR/release/$bin"
    if [[ ! -f "$src" ]]; then
        echo "error: built binary missing: $src" >&2
        exit 1
    fi
    cp "$src" "$DIR/$bin"
done

for doc in LICENSE README.md AUTHORS; do
    cp "$doc" "$DIR/$doc"
done

# Extract DLL names listed under `Image has the following dependencies:`.
list_dependents() {
    local file_win
    file_win="$(cygpath -w "$1")"
    MSYS_NO_PATHCONV=1 "$DUMPBIN" /nologo /dependents "$file_win" |
        tr -d '\r' |
        awk '
            /Image has the following dependencies:/ { in_deps = 1; next }
            in_deps && /^[[:space:]]*Summary[[:space:]]*$/ { in_deps = 0 }
            in_deps && /^[[:space:]]+[^[:space:]]+\.(dll|DLL|drv|DRV)[[:space:]]*$/ {
                gsub(/^[[:space:]]+|[[:space:]]+$/, "")
                print
            }
        '
}

# DLLs shipped with Windows 10 and 11 (including the Universal CRT API sets).
is_windows_system_dll() {
    case "$1" in
        api-ms-win-*.dll | ext-ms-win-*.dll) return 0 ;;
        advapi32.dll | bcrypt.dll | bcryptprimitives.dll | cfgmgr32.dll | \
        combase.dll | comctl32.dll | comdlg32.dll | crypt32.dll | \
        d3d11.dll | d3d12.dll | d3dcompiler_47.dll | dbghelp.dll | \
        dwmapi.dll | dxgi.dll | gdi32.dll | imm32.dll | iphlpapi.dll | \
        kernel32.dll | kernelbase.dll | mpr.dll | ncrypt.dll | netapi32.dll | \
        ntdll.dll | ole32.dll | oleaut32.dll | opengl32.dll | powrprof.dll | \
        propsys.dll | psapi.dll | rpcrt4.dll | secur32.dll | setupapi.dll | \
        shcore.dll | shell32.dll | shlwapi.dll | ucrtbase.dll | \
        uiautomationcore.dll | user32.dll | userenv.dll | uxtheme.dll | \
        version.dll | winmm.dll | winspool.drv | ws2_32.dll | wsock32.dll | \
        wtsapi32.dll)
            return 0
            ;;
        *) return 1 ;;
    esac
}

# Find a DLL in the VC++ CRT redist folder, matching case-insensitively.
find_crt_dll() {
    local want_lc="$1"
    local f base
    for f in "$CRT_DIR"/*.dll "$CRT_DIR"/*.DLL; do
        [[ -f "$f" ]] || continue
        base="$(basename "$f")"
        if [[ "${base,,}" == "$want_lc" ]]; then
            echo "$f"
            return 0
        fi
    done
    return 1
}

declare -A shipped_dlls=()
queue=("$DIR/xtrude.exe" "$DIR/xtrude-step.exe")
unexpected=()
idx=0

while (( idx < ${#queue[@]} )); do
    target="${queue[$idx]}"
    idx=$((idx + 1))

    mapfile -t deps < <(list_dependents "$target")
    if (( ${#deps[@]} == 0 )); then
        echo "error: dumpbin reported no dependencies for $target" >&2
        exit 1
    fi

    for dll in "${deps[@]}"; do
        dll_lc="${dll,,}"
        if [[ -n "${shipped_dlls[$dll_lc]:-}" ]]; then
            continue
        fi
        if crt_src="$(find_crt_dll "$dll_lc")"; then
            crt_name="$(basename "$crt_src")"
            cp "$crt_src" "$DIR/$crt_name"
            shipped_dlls[$dll_lc]="$crt_name"
            queue+=("$DIR/$crt_name")
        elif is_windows_system_dll "$dll_lc"; then
            continue
        else
            unexpected+=("$(basename "$target") -> $dll")
        fi
    done
done

if (( ${#unexpected[@]} > 0 )); then
    echo "error: unshipped non-Windows DLL dependencies detected:" >&2
    for entry in "${unexpected[@]}"; do
        echo "  $entry" >&2
    done
    exit 1
fi

mkdir -p "$OUT"
OUT_ABS="$(cd "$OUT" && pwd)"

ZIP="$OUT/$NAME.zip"
rm -f "$ZIP"
DIR_WIN="$(cygpath -wa "$DIR")"
STAGE_WIN="$(cygpath -wa "$STAGE")"
ZIP_WIN="$(cygpath -wa "$OUT_ABS/$NAME.zip")"
MSYS_NO_PATHCONV=1 "$WIN_TAR" -a -c -f "$ZIP_WIN" -C "$STAGE_WIN" "$NAME"
if [[ ! -f "$ZIP" ]]; then
    echo "error: failed to create $ZIP" >&2
    exit 1
fi
bad_entries="$(powershell.exe -NoProfile -NonInteractive -Command \
    "\$ErrorActionPreference = 'Stop'; Add-Type -AssemblyName System.IO.Compression.FileSystem; \$z = [System.IO.Compression.ZipFile]::OpenRead('$ZIP_WIN'); try { \$z.Entries | Where-Object { \$_.FullName.Contains('\') } | ForEach-Object { \$_.FullName } } finally { \$z.Dispose() }" |
    tr -d '\r')"
if [[ -n "$bad_entries" ]]; then
    echo "error: zip archive contains backslash entry paths:" >&2
    echo "$bad_entries" >&2
    exit 1
fi

SETUP_BASE="$NAME-setup"
SETUP="$OUT/$SETUP_BASE.exe"
rm -f "$SETUP"
MSYS_NO_PATHCONV=1 "$ISCC" \
    "/DAppVersion=$VERSION" \
    "/DAppNumericVersion=$NUMERIC_VERSION" \
    "/DStageDir=$DIR_WIN" \
    "/DOutDir=$(cygpath -wa "$OUT_ABS")" \
    "/DOutputBase=$SETUP_BASE" \
    "$(cygpath -wa "$ROOT/packaging/windows/xtrude-cad.iss")"
if [[ ! -f "$SETUP" ]]; then
    echo "error: failed to create $SETUP" >&2
    exit 1
fi

rm -rf "$STAGE"

echo "$ZIP"
echo "$SETUP"

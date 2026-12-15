#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
#
# Tests the Debian package's scripts without a release build:
# deb_version.sh (the package version for a workspace version, and its
# order under dpkg), then build_deb.sh --no-build on stand-in binaries
# (copies of a system program, so dpkg-shlibdeps has real ELF files to
# read): the package's name, its control fields, its files with their
# modes and owner, no maintainer script, and the same bytes from a
# second run. scripts/check.sh runs it. The package part needs dpkg-deb
# and dpkg-shlibdeps and is skipped, with a note, where they are missing
# (CI has them).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
APP_ID=org.xtrudecad.XtrudeCAD
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

failed=0
fail() {
    echo "FAIL: $*" >&2
    failed=1
}
finish() {
    if [[ $failed -ne 0 ]]; then
        echo "Debian package tests failed" >&2
        exit 1
    fi
    echo "Debian package tests passed$1"
    exit 0
}

# deb_version.sh: what it prints for a version, and its exit status.
expect_version() {
    local want_status="$1" want="$2" version="$3" release="$4" got=0 out
    out="$("$HERE/deb_version.sh" "$version" "$release" 2>"$TMP/err")" || got=$?
    if [[ "$got" != "$want_status" ]]; then
        fail "deb_version.sh '$version' '$release' exited $got, expected $want_status: $out $(cat "$TMP/err")"
    elif [[ "$out" != "$want" ]]; then
        fail "deb_version.sh '$version' '$release' printed '$out', expected '$want'"
    fi
}
expect_version 0 '0.1.1-1~deb13' 0.1.1 13
expect_version 0 '1.22.333-1~deb14' 1.22.333 14
expect_version 0 '0.2.0~rc.1-1~deb13' 0.2.0-rc.1 13
expect_version 0 '0.2.0~alpha-1~deb13' 0.2.0-alpha 13
expect_version 2 "" 0.1 13
expect_version 2 "" v0.1.0 13
expect_version 2 "" 0.1.0- 13
expect_version 2 "" 0.1.0-rc..1 13
expect_version 2 "" 0.1.0-rc-1 13
expect_version 2 "" 0.1.0 ""
expect_version 2 "" 0.1.0 trixie
expect_version 2 "" 0.1.0 013
if "$HERE/deb_version.sh" 0.1.0 >/dev/null 2>&1; then
    fail "deb_version.sh accepted no Debian release"
fi

if ! command -v dpkg >/dev/null; then
    finish " (no dpkg: the version order and the package build were skipped)"
fi

# The order dpkg gives the versions: a candidate before its release, a
# release before the same version in Debian itself and before this
# project's build for the next Debian release, and before the next
# version.
expect_older() {
    local a b
    a="$("$HERE/deb_version.sh" "$1" "$2")"
    b="${4:+$("$HERE/deb_version.sh" "$3" "$4")}"
    b="${b:-$3}"
    dpkg --compare-versions "$a" lt "$b" || fail "dpkg does not sort $a before $b"
}
expect_older 0.2.0-rc.1 13 0.2.0 13
expect_older 0.2.0-rc.1 13 0.2.0-rc.2 13
expect_older 0.1.9 13 0.2.0-rc.1 13
expect_older 0.2.0 13 0.2.0 14
expect_older 0.2.0 13 0.2.0-1
expect_older 0.2.0 14 0.2.1 13

for tool in dpkg-deb dpkg-shlibdeps; do
    if ! command -v "$tool" >/dev/null; then
        finish " (no $tool: the package build was skipped)"
    fi
done

# build_deb.sh --no-build, on a target directory holding stand-ins for
# the two binaries.
export CARGO_TARGET_DIR="$TMP/target"
mkdir -p "$CARGO_TARGET_DIR/release"
for bin in xtrude xtrude-step; do
    cp "$(type -P true)" "$CARGO_TARGET_DIR/release/$bin"
done
VERSION="$(sed -nE 's/^version = "([^"]+)"/\1/p' "$ROOT/Cargo.toml" | head -n1)"
ARCH="$(dpkg --print-architecture)"
if ! out="$("$HERE/build_deb.sh" --no-build "$TMP/out" 2>&1)"; then
    fail "build_deb.sh --no-build failed: $out"
    finish ""
fi
DEB="$(tail -n1 <<<"$out")"
want="$TMP/out/xtrude-cad-$VERSION-debian13-$ARCH.deb"
[[ "$DEB" == "$want" ]] || fail "build_deb.sh printed '$DEB', expected '$want'"
if [[ ! -f "$DEB" ]]; then
    fail "build_deb.sh made no package at $DEB"
    finish ""
fi
[[ ! -e "$CARGO_TARGET_DIR/deb-stage" ]] || fail "build_deb.sh left its staging folder"

# The control fields.
field() { dpkg-deb -f "$DEB" "$1"; }
expect_field() {
    local got
    got="$(field "$1")"
    [[ "$got" == "$2" ]] || fail "control field $1 is '$got', expected '$2'"
}
expect_field Package xtrude-cad
expect_field Version "$("$HERE/deb_version.sh" "$VERSION" 13)"
expect_field Architecture "$ARCH"
expect_field Section graphics
expect_field Priority optional
expect_field Homepage https://xtrudecad.org
[[ "$(field Installed-Size)" =~ ^[1-9][0-9]*$ ]] || fail "Installed-Size is '$(field Installed-Size)'"
[[ "$(field Maintainer)" =~ ^[^\<]+\ \<[^@\>]+@[^\>]+\>$ ]] || fail "Maintainer is '$(field Maintainer)'"
# Depends: what dpkg-shlibdeps computed for the binaries, then the
# libraries loaded at run time, which control.in lists.
# One line, as a binary package's control file wants its fields.
[[ "$(field Depends | wc -l)" == 1 ]] || fail "Depends is on several lines: $(field Depends)"
depends="$(field Depends | sed 's/, */\n/g')"
grep -qE '^libc6 \(>= [0-9.]+\)$' <<<"$depends" || fail "Depends has no computed libc6: $depends"
for dep in libdbus-1-3 libwayland-client0 libx11-6 libxkbcommon0 'libvulkan1 | libegl1'; do
    grep -qxF "$dep" <<<"$depends" || fail "Depends lacks '$dep': $depends"
done
control="$(dpkg-deb -I "$DEB" control)"
! grep -qE '^#|@[A-Z_]+@' <<<"$control" ||
    fail "the control file kept a comment or an unfilled field"
# The description says what the app is, on its own terms (two paragraphs).
grep -qx ' \.' <<<"$(field Description)" || fail "Description has no second paragraph"

# No maintainer script: the control archive holds control and md5sums.
control_files="$(dpkg-deb --ctrl-tarfile "$DEB" | tar -t | sed 's|^\./||' | grep -v '^$' | LC_ALL=C sort | tr '\n' ' ')"
[[ "$control_files" == "control md5sums " ]] || fail "control archive holds: $control_files"

# The files: the binaries, the desktop integration files of
# packaging/linux/ and the icons, each byte for byte, and the two
# documentation files; all owned by root, programs 755, the rest 644.
dpkg-deb -x "$DEB" "$TMP/root"
want_files="$(
    {
        echo usr/bin/xtrude
        echo usr/bin/xtrude-step
        echo "usr/share/applications/$APP_ID.desktop"
        echo "usr/share/metainfo/$APP_ID.metainfo.xml"
        echo "usr/share/mime/packages/$APP_ID.xml"
        echo usr/share/doc/xtrude-cad/copyright
        echo usr/share/doc/xtrude-cad/changelog.Debian.gz
        (cd "$ROOT/resources/icons" && find hicolor -type f -name "$APP_ID.*" | sed 's|^|usr/share/icons/|')
    } | LC_ALL=C sort
)"
got_files="$(cd "$TMP/root" && find . -type f | sed 's|^\./||' | LC_ALL=C sort)"
[[ "$got_files" == "$want_files" ]] ||
    fail "the package's files differ: $(diff <(echo "$want_files") <(echo "$got_files") | tr '\n' ' ')"
same() { cmp -s "$ROOT/$1" "$TMP/root/$2" || fail "$2 differs from $1"; }
same "packaging/linux/$APP_ID.desktop" "usr/share/applications/$APP_ID.desktop"
same "packaging/linux/$APP_ID.metainfo.xml" "usr/share/metainfo/$APP_ID.metainfo.xml"
same "packaging/linux/$APP_ID.mime.xml" "usr/share/mime/packages/$APP_ID.xml"
same packaging/debian/copyright usr/share/doc/xtrude-cad/copyright
while IFS= read -r icon; do
    same "resources/icons/$icon" "usr/share/icons/$icon"
done < <(cd "$ROOT/resources/icons" && find hicolor -type f -name "$APP_ID.*")
"$TMP/root/usr/bin/xtrude" || fail "the packaged usr/bin/xtrude does not run"
# The listing's lines: mode, owner/group, size, date, time, path.
while read -r mode owner _ _ _ path; do
    [[ "$owner" == root/root ]] || fail "$path is owned by $owner"
    case "$mode:$path" in
        drwxr-xr-x:*/ | -rwxr-xr-x:./usr/bin/* | -rw-r--r--:./usr/share/*) ;;
        *) fail "$path has mode $mode" ;;
    esac
done < <(dpkg-deb -c "$DEB")
(cd "$TMP/root" && dpkg-deb --ctrl-tarfile "$DEB" | tar -xO ./md5sums | md5sum -c --quiet) ||
    fail "md5sums does not match the files"

# The changelog names the package's version and the Debian release.
changelog="$(gzip -dc "$TMP/root/usr/share/doc/xtrude-cad/changelog.Debian.gz")"
[[ "${changelog%%$'\n'*}" == "xtrude-cad ($(field Version)) trixie; urgency=medium" ]] ||
    fail "the changelog's first line is: ${changelog%%$'\n'*}"

# Same tree, same package.
cp "$DEB" "$TMP/first.deb"
"$HERE/build_deb.sh" --no-build "$TMP/out" >/dev/null 2>&1 || fail "the second build_deb.sh run failed"
cmp -s "$DEB" "$TMP/first.deb" || fail "two runs made different packages"

# A build (without --no-build) refuses any system but Debian 13, before
# it compiles anything; unknown options are refused too.
if ! (. /etc/os-release && [[ "${ID:-}${VERSION_ID:-}" == debian13 ]]); then
    got=0
    "$HERE/build_deb.sh" "$TMP/out2" >"$TMP/log" 2>&1 || got=$?
    { [[ "$got" == 1 ]] && grep -q 'built on Debian 13' "$TMP/log"; } ||
        fail "build_deb.sh built on another system than Debian 13 (exit $got): $(cat "$TMP/log")"
fi
got=0
"$HERE/build_deb.sh" --unknown >/dev/null 2>&1 || got=$?
[[ "$got" == 2 ]] || fail "build_deb.sh --unknown exited $got, expected 2"

finish ""

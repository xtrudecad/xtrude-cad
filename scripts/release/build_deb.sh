#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
#
# Builds the Debian package for Debian 13 (trixie), amd64,
# xtrude-cad-X.Y.Z-debian13-amd64.deb:
#
#   /usr/bin/xtrude
#   /usr/bin/xtrude-step     the STEP helper, built with OpenCascade
#   /usr/share/applications/org.xtrudecad.XtrudeCAD.desktop
#   /usr/share/metainfo/org.xtrudecad.XtrudeCAD.metainfo.xml
#   /usr/share/mime/packages/org.xtrudecad.XtrudeCAD.xml
#   /usr/share/icons/hicolor/<size>/apps/org.xtrudecad.XtrudeCAD.{svg,png}
#   /usr/share/doc/xtrude-cad/{copyright,changelog.Debian.gz}
#
# The package is `xtrude-cad`, its version the workspace version (read
# with `cargo metadata`, not the tag) as deb_version.sh writes it:
# `X.Y.Z-1~deb13`. The file is not named `xtrude-cad_X.Y.Z-1~deb13_amd64.deb`
# as dpkg would name it, because a GitHub release renames a file whose
# name has a tilde.
#
# The package has no maintainer scripts: dpkg's triggers refresh the
# desktop, MIME and icon caches. Its control file is
# packaging/debian/control.in, which says where each dependency comes
# from; the binaries' own (libc6, libstdc++6…) are computed by
# dpkg-shlibdeps and carry the versions of the system that built them,
# so the build must run on Debian 13: a package built on a newer system
# would not install there.
#
# Usage: scripts/release/build_deb.sh [--no-build] [output dir]
#   --no-build   package the binaries already in the target directory's
#                release/ instead of building them, on any system with
#                dpkg (test_build_deb.sh does, with stand-in binaries)
#   default output dir: target/release-dist/
# Cargo's target directory is $CARGO_TARGET_DIR when set, else target/.
# The last line printed is the package's path.
#
# The release build, reproduced locally in the same container (the
# separate target directory keeps the container's objects apart from the
# host's; keep it on disk, not on a tmpfs /tmp; the first build of
# OpenCascade takes about 20 minutes):
#
#   podman run --rm -v "$PWD":/src:z -w /src \
#       -e CARGO_TARGET_DIR=/src/target/debian13 \
#       -e CARGO_HOME=/src/target/debian13-cargo \
#       -e RUSTUP_HOME=/src/target/debian13-rustup \
#       debian:13 bash -c '
#         apt-get update -q && apt-get install -y -q --no-install-recommends \
#             build-essential cmake perl git curl ca-certificates dpkg-dev &&
#         curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal \
#             --default-toolchain none --no-modify-path &&
#         export PATH="$CARGO_HOME/bin:$PATH" &&
#         scripts/release/build_deb.sh'
#
# rustup installs the toolchain that rust-toolchain.toml pins.
set -euo pipefail

APP_ID=org.xtrudecad.XtrudeCAD
PACKAGE=xtrude-cad
# The Debian release the package is for.
DEBIAN_RELEASE=13
DEBIAN_CODENAME=trixie
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

BUILD=yes
if [[ "${1:-}" == --no-build ]]; then
    BUILD=no
    shift
fi
if [[ $# -gt 1 || "${1:-}" == -* ]]; then
    echo "usage: $0 [--no-build] [output dir]" >&2
    exit 2
fi
OUT="${1:-target/release-dist}"
TARGET_DIR="${CARGO_TARGET_DIR:-target}"

for tool in dpkg-deb dpkg-shlibdeps; do
    if ! command -v "$tool" >/dev/null; then
        echo "error: $tool not found (Debian packages dpkg and dpkg-dev)" >&2
        exit 1
    fi
done

# `cargo metadata` prints each package as {"name":…,"version":…,…}.
VERSION="$(cargo metadata --no-deps --format-version 1 --locked |
    sed -nE 's/.*"name":"xtrude-app","version":"([^"]+)".*/\1/p')"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+ ]]; then
    echo "error: could not read the workspace version from cargo metadata" >&2
    exit 1
fi
DEB_VERSION="$(scripts/release/deb_version.sh "$VERSION" "$DEBIAN_RELEASE")"
ARCH="$(dpkg --print-architecture)"
NAME="$PACKAGE-$VERSION-debian$DEBIAN_RELEASE-$ARCH"

if [[ "$BUILD" == yes ]]; then
    # The dependencies' versions are the build system's (see the header).
    system="$(. /etc/os-release && echo "${ID:-}${VERSION_ID:-}")"
    if [[ "$system" != "debian$DEBIAN_RELEASE" ]]; then
        echo "error: the package is built on Debian $DEBIAN_RELEASE; this system is '$system'" >&2
        echo "       (see the container command in this script's header)" >&2
        exit 1
    fi
    cargo build --release --locked -p xtrude-app
    # OpenCascade's CMake files predate CMake 4, which refuses them
    # without a policy minimum.
    CMAKE_POLICY_VERSION_MINIMUM=3.5 \
        cargo build --release --locked -p xtrude-step --features occt
fi

# An absolute path: dpkg-shlibdeps runs from another folder below.
STAGE="$(mkdir -p "$TARGET_DIR" && cd "$TARGET_DIR" && pwd)/deb-stage"
PKG="$STAGE/$NAME"
rm -rf "$STAGE"
mkdir -p "$PKG/DEBIAN" "$PKG/usr/bin"

for bin in xtrude xtrude-step; do
    install -m755 "$TARGET_DIR/release/$bin" "$PKG/usr/bin/$bin"
    # As dh_strip does: plain `strip` keeps these two sections.
    strip --remove-section=.comment --remove-section=.note "$PKG/usr/bin/$bin"
done

install -Dm644 "packaging/linux/$APP_ID.desktop" \
    "$PKG/usr/share/applications/$APP_ID.desktop"
install -Dm644 "packaging/linux/$APP_ID.metainfo.xml" \
    "$PKG/usr/share/metainfo/$APP_ID.metainfo.xml"
install -Dm644 "packaging/linux/$APP_ID.mime.xml" \
    "$PKG/usr/share/mime/packages/$APP_ID.xml"
for icon in resources/icons/hicolor/*/apps/"$APP_ID".*; do
    size="$(basename "$(dirname "$(dirname "$icon")")")"
    install -Dm644 "$icon" \
        "$PKG/usr/share/icons/hicolor/$size/apps/$(basename "$icon")"
done

# Same tree, same package: every file dated by the last commit.
MTIME="$(git log -1 --format=%ct 2>/dev/null || date +%s)"

DOC="$PKG/usr/share/doc/$PACKAGE"
install -Dm644 packaging/debian/copyright "$DOC/copyright"
# The Debian changelog names the package's version; what changed is in
# the metainfo's release notes.
MAINTAINER="$(sed -n 's/^Maintainer: //p' packaging/debian/control.in)"
gzip -n -9 >"$DOC/changelog.Debian.gz" <<EOF
$PACKAGE ($DEB_VERSION) $DEBIAN_CODENAME; urgency=medium

  * Xtrude CAD $VERSION, built for Debian $DEBIAN_RELEASE. The release notes
    are at https://github.com/xtrudecad/xtrude-cad/releases

 -- $MAINTAINER  $(LC_ALL=C date -u -R -d "@$MTIME")
EOF
chmod 644 "$DOC/changelog.Debian.gz"

# dpkg-shlibdeps reads debian/control in its working directory, and
# prints `shlibs:Depends=…` with -O.
mkdir -p "$STAGE/shlibdeps/debian"
touch "$STAGE/shlibdeps/debian/control"
SHLIBS="$(cd "$STAGE/shlibdeps" &&
    dpkg-shlibdeps -O -e"$PKG/usr/bin/xtrude" -e"$PKG/usr/bin/xtrude-step" |
    sed -n 's/^shlibs:Depends=//p')"
if [[ -z "$SHLIBS" ]]; then
    echo "error: dpkg-shlibdeps found no dependency for the binaries" >&2
    exit 1
fi
rm -rf "$STAGE/shlibdeps"

# The template without its comments, each @NAME@ filled in, and every
# field but the description on one line: a binary package's control file
# does not fold its dependency fields as the template does.
INSTALLED_SIZE="$(du -k -s --apparent-size "$PKG/usr" | cut -f1)"
sed -e '/^#/d' \
    -e "s|@VERSION@|$DEB_VERSION|" \
    -e "s|@ARCH@|$ARCH|" \
    -e "s|@INSTALLED_SIZE@|$INSTALLED_SIZE|" \
    -e "s|@SHLIBS@|$SHLIBS|" \
    packaging/debian/control.in |
    awk '
        /^[^ ]/ { if (line != "") print line; line = $0; folded = !/^Description:/; next }
        folded { sub(/^ +/, " "); line = line $0; next }
        { if (line != "") print line; line = $0 }
        END { if (line != "") print line }
    ' >"$PKG/DEBIAN/control"
if grep -q '@[A-Z_]*@' "$PKG/DEBIAN/control"; then
    echo "error: packaging/debian/control.in has a field this script does not fill:" >&2
    grep '@[A-Z_]*@' "$PKG/DEBIAN/control" >&2
    exit 1
fi
(cd "$PKG" && find usr -type f -exec md5sum {} + | LC_ALL=C sort -k2) >"$PKG/DEBIAN/md5sums"
chmod 644 "$PKG/DEBIAN/control" "$PKG/DEBIAN/md5sums"
find "$PKG" -type d -exec chmod 755 {} +

mkdir -p "$OUT"
DEB="$OUT/$NAME.deb"
# dpkg-deb dates the archive's members by SOURCE_DATE_EPOCH, and caps
# the files' dates to it.
find "$PKG" -exec touch -h -d "@$MTIME" {} +
SOURCE_DATE_EPOCH="$MTIME" dpkg-deb --root-owner-group -Zxz --build "$PKG" "$DEB" >/dev/null
rm -rf "$STAGE"

echo "$DEB"

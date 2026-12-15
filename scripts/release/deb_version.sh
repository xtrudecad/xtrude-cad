#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
#
# Prints the Debian package version for an Xtrude CAD version and a
# Debian release: `0.1.1` for Debian 13 is `0.1.1-1~deb13`.
#
# - A pre-release part takes a tilde, which dpkg sorts before the
#   release: `0.2.0-rc.1` is `0.2.0~rc.1-1~deb13`, older than
#   `0.2.0-1~deb13`. With its hyphen kept, dpkg would read `rc.1` as the
#   revision and sort the candidate after the release.
# - `-1~deb<N>` is the revision: a package of the same version in Debian
#   itself (`-1`) replaces this one, and so does this project's build
#   for the next Debian release (`-1~deb14`) after an upgrade.
#
# Usage: scripts/release/deb_version.sh <version> <Debian release number>
set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "usage: $0 <version, e.g. 0.1.1> <Debian release, e.g. 13>" >&2
    exit 2
fi
VERSION="$1"
RELEASE="$2"
# SemVer, with an optional pre-release part of dot-separated identifiers.
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?$ ]]; then
    echo "error: '$VERSION' is not a version (X.Y.Z or X.Y.Z-rc.N)" >&2
    exit 2
fi
if [[ ! "$RELEASE" =~ ^[1-9][0-9]*$ ]]; then
    echo "error: '$RELEASE' is not a Debian release number" >&2
    exit 2
fi
echo "${VERSION/-/\~}-1~deb$RELEASE"

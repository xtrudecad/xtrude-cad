#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
#
# Adds a file's SHA-256 to a release's SHA256SUMS, for a file added to a
# release after it was made (deb-existing-release.yml). The lines stay
# sorted by file name, as the release workflow writes them, and every
# other line is kept as it is. A file the list already names is refused:
# a published file is never replaced.
#
# Usage: scripts/release/add_checksum.sh <SHA256SUMS> <file>
set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "usage: $0 <SHA256SUMS> <file>" >&2
    exit 2
fi
SUMS="$1"
FILE="$2"
if [[ ! -f "$SUMS" || ! -f "$FILE" ]]; then
    echo "error: '$SUMS' or '$FILE' is not a file" >&2
    exit 2
fi
NAME="$(basename "$FILE")"

# Each line is the checksum, two spaces (or a space and `*`), the name.
if ! grep -qE '^[0-9a-f]{64} [ *][^/]+$' "$SUMS" ||
    grep -qvE '^[0-9a-f]{64} [ *][^/]+$' "$SUMS"; then
    echo "error: '$SUMS' is not a list of SHA-256 checksums" >&2
    exit 1
fi
if grep -qxF -- "$NAME" < <(cut -c67- "$SUMS"); then
    echo "error: '$SUMS' already names $NAME" >&2
    exit 1
fi

SUM="$(sha256sum -- "$FILE" | cut -c1-64)"
NEW="$(mktemp)"
trap 'rm -f "$NEW"' EXIT
{
    cat "$SUMS"
    echo "$SUM  $NAME"
} | LC_ALL=C sort -k1.67 >"$NEW"
cat "$NEW" >"$SUMS"

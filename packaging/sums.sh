#!/bin/sh
# Rewrites dist/SHA256SUMS over every release file of a version found in dist/: `sums.sh <version>`.
set -eu
version=${1:?usage: sums.sh <version>}
cd "$(dirname "$0")/../dist"
set -- rmlx-"$version"-*
for f; do [ -f "$f" ] && printf '%s\n' "$f"; done | grep -v -e '\.minisig$' | LC_ALL=C sort | xargs sha256sum --text > SHA256SUMS
cat SHA256SUMS

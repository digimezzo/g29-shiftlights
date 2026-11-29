#!/usr/bin/env bash
# Downloads Chart.js once and saves it as vendor/chart.umd.min.js, so that viewer.html
# works offline and no longer depends on a CDN. Commit the downloaded file to your repo.
#
#   ./get-chartjs.sh          latest Chart.js 4.x
#   ./get-chartjs.sh 4.4.8    a specific version
#
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

VERSION="${1:-4}"
URL="https://cdn.jsdelivr.net/npm/chart.js@${VERSION}/dist/chart.umd.min.js"
TARGET="vendor/chart.umd.min.js"

die() { printf 'error: %s\n' "$*" >&2; exit 1; }

mkdir -p vendor
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

echo "Downloading $URL"
if command -v curl >/dev/null 2>&1; then
    curl -fsSL -o "$tmp" "$URL" || die "download failed (check your connection and the version number)"
elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$tmp" "$URL" || die "download failed (check your connection and the version number)"
else
    die "neither curl nor wget found. Install one (sudo pacman -S curl) or download the URL above by hand and save it as $TARGET"
fi

# Chart.js is ~200 KB; anything much smaller is an error page, not the library.
[ "$(wc -c < "$tmp")" -gt 50000 ] || die "the downloaded file is too small to be Chart.js"
grep -q "Chart" "$tmp" || die "the downloaded file does not look like Chart.js"

mv "$tmp" "$TARGET"
trap - EXIT

found="$(head -c 400 "$TARGET" | grep -o 'Chart\.js v[0-9][0-9.]*' | head -n 1 || true)"
echo "Saved $TARGET (${found:-version unknown}, $(wc -c < "$TARGET") bytes)"
echo "Commit it to your repository so the viewer keeps working offline."

#!/usr/bin/env bash
# Builds g29-shiftlights (command line) and g29-shiftlights-gui (window) in release mode.
#
#   ./build.sh            build everything
#   ./build.sh --no-gui   command-line version only (no GTK needed)
#   ./build.sh --test     run the tests before building
#
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

BUILD_GUI=1
RUN_TESTS=0

usage() {
    cat <<'EOF'
Usage: ./build.sh [OPTIONS]

  --no-gui    build only the command-line version (no GTK needed)
  --test      run the tests before building
  -h, --help  show this help
EOF
}

for arg in "$@"; do
    case "$arg" in
        --no-gui) BUILD_GUI=0 ;;
        --test) RUN_TESTS=1 ;;
        -h | --help) usage; exit 0 ;;
        *) echo "unknown option: $arg" >&2; usage >&2; exit 2 ;;
    esac
done

say() { printf '\n==> %s\n' "$*"; }
die() { printf '\nerror: %s\n' "$*" >&2; exit 1; }

# --- prerequisites -----------------------------------------------------------

command -v cargo >/dev/null 2>&1 \
    || die "cargo not found. Install Rust with: sudo pacman -S --needed base-devel rustup && rustup default stable"
cargo --version >/dev/null 2>&1 \
    || die "cargo is installed but has no toolchain. Run: rustup default stable"

if [ "$BUILD_GUI" = 1 ]; then
    command -v pkg-config >/dev/null 2>&1 \
        || die "pkg-config not found. Install it with: sudo pacman -S --needed base-devel (or use --no-gui)"
    pkg-config --exists gtk4 libadwaita-1 \
        || die "GTK 4 / libadwaita not found. Install them with: sudo pacman -S --needed gtk4 libadwaita (or use --no-gui)"
fi

# --- command line version ----------------------------------------------------

if [ "$RUN_TESTS" = 1 ]; then
    say "Running tests"
    cargo test
fi

say "Building g29-shiftlights (command line)"
cargo build --release

# --- window ------------------------------------------------------------------

if [ "$BUILD_GUI" = 1 ]; then
    # The GTK crates are added with `cargo add` on first use, so you get versions that
    # match each other. Already-present dependencies are left alone.
    add_dep() { # add_dep <name in Cargo.toml> <cargo add arguments...>
        local key=$1
        shift
        if ! grep -Eq "^${key}[[:space:]]*=" gui/Cargo.toml; then
            say "Adding dependency: $*"
            (cd gui && cargo add "$@")
        fi
    }
    add_dep gtk gtk4 --rename gtk
    add_dep adw libadwaita --rename adw
    add_dep async-channel async-channel

    say "Building g29-shiftlights-gui (window)"
    (cd gui && cargo build --release)
fi

# --- done --------------------------------------------------------------------

say "Done"
echo "  ./target/release/g29-shiftlights"
if [ "$BUILD_GUI" = 1 ]; then
    echo "  ./gui/target/release/g29-shiftlights-gui"
fi

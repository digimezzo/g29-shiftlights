#!/usr/bin/env bash
# Builds g29-shiftlights (command line) and g29-shiftlights-gui (window) in release mode.
#
#   ./build.sh            build everything, always from the current source files
#   ./build.sh --no-gui   command-line version only (no GTK needed)
#   ./build.sh --test     run the tests before building
#   ./build.sh --fast     skip the cleanup of old build files (see below)
#
# Cargo decides what to rebuild from file timestamps. Files copied or unzipped into the
# project can look older than the last build, so Cargo may silently keep an old program.
# To rule that out, this script first removes the old build files of this project's own
# crates (the GTK and other dependencies stay cached, so it is still quick).
#
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

BUILD_GUI=1
RUN_TESTS=0
CLEAN=1

usage() {
    cat <<'EOF'
Usage: ./build.sh [OPTIONS]

  --no-gui    build only the command-line version (no GTK needed)
  --test      run the tests before building
  --fast      don't clear this project's old build files first (quicker, but Cargo
              may keep an old program if files were copied in with old timestamps)
  -h, --help  show this help
EOF
}

for arg in "$@"; do
    case "$arg" in
        --no-gui) BUILD_GUI=0 ;;
        --test) RUN_TESTS=1 ;;
        --fast) CLEAN=0 ;;
        -h | --help) usage; exit 0 ;;
        *) echo "unknown option: $arg" >&2; usage >&2; exit 2 ;;
    esac
done

say() { printf '\n==> %s\n' "$*"; }
die() { printf '\nerror: %s\n' "$*" >&2; exit 1; }

# --- project layout ----------------------------------------------------------
# Catches a half-updated project (a file copied to the wrong place, or only some of the
# files copied) with a clear message, instead of dozens of compiler errors.

check_layout() {
    [ -f src/lib.rs ] && [ -f src/main.rs ] \
        || die "src/lib.rs or src/main.rs is missing. Unzip the whole project again."

    if grep -qE '\b(adw|gtk)::' src/main.rs; then
        die "src/main.rs contains the WINDOW code, but it must be the command-line program.
       The window code belongs in gui/src/main.rs.
       Fix: move this file to gui/src/main.rs, then restore src/main.rs from the zip."
    fi

    local files=(src/main.rs)
    if [ "$BUILD_GUI" = 1 ]; then
        [ -f gui/src/main.rs ] || die "gui/src/main.rs is missing. Unzip the whole project again."
        grep -qE '\badw::' gui/src/main.rs \
            || die "gui/src/main.rs is not the window code (it should start with '//! Libadwaita window').
       Fix: restore gui/src/main.rs from the zip."
        files+=(gui/src/main.rs)
    fi

    # Every library module the programs use must be declared in src/lib.rs and exist.
    local used module
    used="$(grep -ohE 'g29_shiftlights::[a-z_0-9]+' "${files[@]}" | sed 's/.*:://' | sort -u || true)"
    for module in $used; do
        grep -qE "^pub mod ${module};" src/lib.rs \
            || die "src/lib.rs does not declare the module '$module', which the programs use.
       Your library files are from an older version. Fix: copy src/lib.rs and src/${module}.rs
       (and the other src/*.rs files) from the latest zip."
        [ -f "src/${module}.rs" ] || die "src/${module}.rs is missing. Copy it from the latest zip."
    done
}

check_layout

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

if [ "$CLEAN" = 1 ]; then
    say "Clearing old build files of this project (dependencies stay cached)"
    # A failure here is harmless: the build below reports any real problem.
    # (--release is needed: without it `cargo clean -p` only clears debug builds.)
    cargo clean --release -p g29-shiftlights >/dev/null 2>&1 || true
fi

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

    if [ "$CLEAN" = 1 ]; then
        # The window builds its own copy of the core library, so clear both.
        (cd gui && cargo clean --release -p g29-shiftlights -p g29-shiftlights-gui >/dev/null 2>&1) || true
    fi

    say "Building g29-shiftlights-gui (window)"
    (cd gui && cargo build --release)
fi

# --- done --------------------------------------------------------------------

built_at() { date -r "$1" '+%H:%M:%S' 2>/dev/null || echo "?"; }

say "Done"
echo "  ./target/release/g29-shiftlights   (built $(built_at target/release/g29-shiftlights))"
if [ "$BUILD_GUI" = 1 ]; then
    echo "  ./gui/target/release/g29-shiftlights-gui   (built $(built_at gui/target/release/g29-shiftlights-gui))"
fi
echo "  now: $(date '+%H:%M:%S')"

# g29-shiftlights

F1 22 / F1 25 UDP telemetry -> Logitech G29 rev LEDs. Rust port of the Node.js version.

There are two ways to use it: a command-line program (`g29-shiftlights`) and a Libadwaita
window (`g29-shiftlights-gui`, in `gui/`). Both use the same core.

## Installation (Arch Linux, CachyOS, Manjaro, EndeavourOS)

### 1. Packages

Command-line version:

```bash
sudo pacman -S --needed base-devel rustup libpulse curl
rustup default stable
```

| Package | Why |
|---|---|
| `base-devel` | C compiler and linker, needed by Rust. Also includes `pkgconf`, which is used to find GTK when building the window |
| `rustup` | Rust toolchain (`cargo`, `rustc`). Instead of `rustup` you can install `rust`, but not both |
| `libpulse` | provides `paplay`, used for the shift beep (only needed for `--beep` / the beep switch; with PipeWire also install `pipewire-pulse` if you don't have it) |
| `curl` | used by `viewer/get-chartjs.sh` to download Chart.js (`wget` works too). Usually already installed |

Window version, additionally:

```bash
sudo pacman -S --needed gtk4 libadwaita
```

| Package | Why |
|---|---|
| `gtk4` | the GTK 4 toolkit, linked dynamically (it must also be installed to run the window) |
| `libadwaita` | the GNOME widget library the window is built with (also needed at runtime) |

For the lap viewer you also need a web browser (any one will do); `viewer/viewer.html` is
an ordinary HTML page.

No `hidapi` package is needed: the wheel is accessed directly through `/dev/hidrawN`.

Check that Rust works:

```bash
cargo --version
```

### 2. Wheel permissions (udev rule)

The app writes to `/dev/hidrawN`, which is root-only by default. Create
`/etc/udev/rules.d/99-g29.rules` with this content:

```
KERNEL=="hidraw*", ATTRS{idVendor}=="046d", ATTRS{idProduct}=="c24f", MODE="0666", TAG+="uaccess"
```

Then reload the rules and **unplug and replug the wheel**:

```bash
sudo udevadm control --reload && sudo udevadm trigger
```

The wheel must be in native (PS3/PC) mode so that it shows up as `046d:c24f`.
Without this step the app reports "permission denied" and points back here.

### 3. Build

The quick way, which builds both the command-line app and the window:

```bash
unzip g29-shiftlights.zip
cd g29-shiftlights
./build.sh
```

```bash
./build.sh --no-gui     # command line only (no GTK needed)
./build.sh --test       # run the tests first, then build
```

`build.sh` checks that Rust and GTK are installed (and tells you the package to install if
not), adds the window's GTK crates on the first run, and prints where the programs ended up:
`./target/release/g29-shiftlights` and `./gui/target/release/g29-shiftlights-gui`.

The rest of this section is the same thing step by step.

Command line version:

```bash
cargo build --release
```

Optional: run the tests (no wheel or game needed):

```bash
cargo test
```

### 4. Build the window by hand (optional)

The window is a separate crate; its GTK dependencies are added with `cargo add` so that
you get versions that match each other and your system (`build.sh` does this for you):

```bash
cd gui
cargo add gtk4 --rename gtk
cargo add libadwaita --rename adw
cargo add async-channel
cargo build --release
cd ..
```

If the compiler reports errors in `gui/src/main.rs`, they are most likely small API
differences between gtk-rs versions; they are quick to fix.

## Starting the app

### In the game

Settings -> Telemetry -> UDP Telemetry **On**, IP `127.0.0.1`, port `20777`
(F1 22 and F1 25 are detected automatically).

### Command line

From the project folder:

```bash
./target/release/g29-shiftlights                 # LEDs only
./target/release/g29-shiftlights --beep          # + beep at the shift point
./target/release/g29-shiftlights --telemetry     # + save each lap to laps/*.csv
./target/release/g29-shiftlights --dry-run       # no wheel: print what the LEDs would do
./target/release/g29-shiftlights --help
```

(`cargo run --release -- --beep` does the same and builds first if needed.)
Stop with Ctrl-C: the LEDs are turned off and the current lap is saved.

### Window

```bash
./gui/target/release/g29-shiftlights-gui
```

(or `cd gui && cargo run --release`). The window shows the five LEDs live, RPM, gear and
speed, the wheel / game / telemetry status, and switches for the beep and lap recording.
Closing the window turns the LEDs off.

### Notes

- Start order doesn't matter: the wheel can be plugged in, and the game started, before or
  after the app. The app looks for the wheel every 2 seconds and reconnects if it is unplugged.
- Only one instance can run at a time (they share UDP port 20777).
- Lap CSVs are saved in a `laps` folder in the directory you started the app from. The format
  is unchanged, so `viewer.html` still works.

### Install it so it can be started from anywhere (optional)

```bash
cargo install --path .          # installs `g29-shiftlights` to ~/.cargo/bin
cargo install --path gui        # installs `g29-shiftlights-gui`
```

Make sure `~/.cargo/bin` is in your `PATH`.

## Lap viewer

Laps recorded with `--telemetry` (or the "Record laps" switch) can be compared in a browser.
The viewer uses a local copy of Chart.js, so it works offline and doesn't depend on a CDN.
Download that copy once:

```bash
cd viewer
./get-chartjs.sh            # saves vendor/chart.umd.min.js (add a version to pin it: ./get-chartjs.sh 4.4.8)
```

Commit `viewer/vendor/chart.umd.min.js` to your repository, then open `viewer/viewer.html`
in a browser and drop one or more lap CSV files onto it. Several laps are drawn on top of
each other, per distance, for speed, RPM, throttle/brake, gear and steering.

## Layout

| File | Purpose |
|---|---|
| `src/game.rs` | per-game packet offsets (F1 22, F1 25) |
| `src/parser.rs` | UDP bytes -> telemetry / lap events |
| `src/leds.rs` | LED mask, flash hysteresis, beep arming, startup animation |
| `src/laps.rs` | lap recording + CSV |
| `src/engine.rs` | UDP + timers loop, wheel reconnect, `Control` switches, `EngineEvent`s |
| `src/wheel.rs` | G29 LED output via hidraw |
| `src/beep.rs` | generated WAV + `paplay` |
| `build.sh` | builds the command-line app and the window |
| `src/main.rs` | command-line front end |
| `tests/engine.rs` | end-to-end tests over loopback UDP |
| `viewer/` | lap viewer (`viewer.html`) and `get-chartjs.sh`, which downloads Chart.js locally |
| `gui/` | Libadwaita window (separate crate) |

`cargo test` (in the project root) runs everything except the window.

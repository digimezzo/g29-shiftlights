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
./build.sh --fast       # skip clearing old build files (see below)
```

`build.sh` checks that Rust and GTK are installed (and tells you the package to install if
not), adds the window's GTK crates on the first run, and prints where the programs ended up
and when they were built: `./target/release/g29-shiftlights` and
`./gui/target/release/g29-shiftlights-gui`.

Before building, it clears the old build files of this project's own crates (the GTK and
other dependencies stay cached, so this is quick). Cargo decides what to rebuild from file
timestamps, and files that were unzipped or copied into the project can look older than the
last build, so a plain `cargo build` may silently keep an old program. `--fast` skips this
cleanup if you know that isn't the case.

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
./target/release/g29-shiftlights --telemetry     # + save each lap as a CSV file (see "Where laps go")
./target/release/g29-shiftlights --laps-dir ~/f1  # save laps in another folder
./target/release/g29-shiftlights --dry-run       # no wheel: print what the LEDs would do
./target/release/g29-shiftlights --help
```

(`cargo run --release -- --beep` does the same and builds first if needed.)
Stop with Ctrl-C: the LEDs are turned off and the current lap is saved.

### Window

```bash
./gui/target/release/g29-shiftlights-gui
```

(or `cd gui && cargo run --release`). The window has two tabs, switched from the header bar:

**Live**
- the five LEDs live, RPM, gear and speed
- the wheel / game / telemetry status
- the **Shift beep** switch

**Laps**
- the **Record laps** switch and the laps folder (an **Open** button shows it in your file manager)
- a list of your 15 most recent laps (newest first). Tick one or more and press
  **Open in viewer** to compare them in your browser

Both switches are saved and come back the way you left them the next time you start the app.

Closing the window turns the LEDs off.

### Where laps and settings go

| What | Where |
|---|---|
| Laps (CSV) | `~/.local/share/g29-shiftlights/laps/` |
| Settings | `~/.config/g29-shiftlights/settings.conf` |

(`$XDG_DATA_HOME` and `$XDG_CONFIG_HOME` are respected if you have set them.) Lap files are
named `<UTC timestamp>_lap_NN.csv`, for example `2026-12-02T07-10-33_lap_04.csv`.

The settings file is plain text and is shared by the window and the command line:

```
beep=true
record_laps=false
laps_dir=~/Documents/f1-laps
```

Only `laps_dir` needs editing by hand (leave it out for the default folder; `~` is allowed).
The command line uses `laps_dir` too, but never takes `beep` or `record_laps` from the file:
there, `--beep` and `--telemetry` are always explicit. `--laps-dir` overrides the file.

Laps recorded with an earlier version are in a `laps` folder in the directory you started
the app from; move them to the new folder if you want them in the list.

### Notes

- Start order doesn't matter: the wheel can be plugged in, and the game started, before or
  after the app. The app looks for the wheel every 2 seconds and reconnects if it is unplugged.
- Only one instance can run at a time (they share UDP port 20777).
- The lap CSV format is unchanged, so the old and new viewers read all your laps.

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

Commit `viewer/vendor/chart.umd.min.js` to your repository. There are two ways to use the viewer:

- **From the window:** tick laps in "Recent laps" and press **Open in viewer**. The app writes
  a page with those laps already loaded to `~/.local/share/g29-shiftlights/viewer-page.html`
  and opens it in your default browser.
- **By hand:** open `viewer/viewer.html` in a browser and drop one or more lap CSV files
  onto it.

Several laps are drawn on top of each other, per distance, for speed, RPM, throttle/brake,
gear and steering.

**Where the app looks for Chart.js** (first match wins):

1. `$G29_VIEWER_DIR/vendor/chart.umd.min.js`
2. `~/.local/share/g29-shiftlights/vendor/chart.umd.min.js`
3. the project's `viewer/vendor/` folder, found from the built program
   (`target/release/` or `gui/target/release/`) or from the folder you start the app in

So if you run the app from the project folder, nothing else is needed. If you installed it with
`cargo install` (or copied the program elsewhere), copy Chart.js to option 2 once:

```bash
mkdir -p ~/.local/share/g29-shiftlights/vendor
cp viewer/vendor/chart.umd.min.js ~/.local/share/g29-shiftlights/vendor/
```

If Chart.js can't be found, the window says so in a message.

## Updating the project

Update by unzipping the **whole** zip over the project folder, then build with `./build.sh`
(not with a plain `cargo build`). Two details matter:

- There are two files called `main.rs`: `src/main.rs` is the command-line program and
  `gui/src/main.rs` is the window. Keep each in its own place.
- The zip's `gui/Cargo.toml` has no GTK dependencies. `build.sh` adds them again with
  `cargo add` (so it needs a network connection the first time after an update); a plain
  `cargo build` in `gui/` would fail with "cannot find crate `adw` / `gtk` / `async_channel`".

`build.sh` checks the layout first and says what is wrong if files are misplaced or only
partly updated. It also clears the old build files of this project's own crates, so a
changed file with an old timestamp can't be missed.

## Layout

| File | Purpose |
|---|---|
| `src/game.rs` | per-game packet offsets (F1 22, F1 25) |
| `src/parser.rs` | UDP bytes -> telemetry / lap events |
| `src/leds.rs` | LED mask, flash hysteresis, beep arming, startup animation |
| `src/laps.rs` | lap recording + CSV |
| `src/lapfiles.rs` | lists the saved lap files (for the window's lap list) |
| `src/paths.rs` | config and data folders (XDG), default laps folder |
| `src/settings.rs` | saved settings file |
| `src/viewer_page.rs` | builds the viewer page with chosen laps loaded |
| `src/engine.rs` | UDP + timers loop, wheel reconnect, `Control` switches, `EngineEvent`s |
| `src/wheel.rs` | G29 LED output via hidraw |
| `src/beep.rs` | generated WAV + `paplay` |
| `build.sh` | builds the command-line app and the window |
| `src/main.rs` | command-line front end |
| `tests/engine.rs` | end-to-end tests over loopback UDP |
| `viewer/` | lap viewer (`viewer.html`) and `get-chartjs.sh`, which downloads Chart.js locally |
| `gui/` | Libadwaita window (separate crate) |

`cargo test` (in the project root) runs everything except the window.

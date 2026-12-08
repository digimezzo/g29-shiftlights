//! Command-line front end: the Rust equivalent of `node main.js [--beep] [--telemetry]`.

use std::net::UdpSocket;
use std::path::PathBuf;
use std::process::exit;

use g29_shiftlights::beep::Beeper;
use g29_shiftlights::engine::{self, Config, Control, EngineEvent, LedSink, NullSink};
use g29_shiftlights::paths;
use g29_shiftlights::settings::Settings;
use g29_shiftlights::wheel::Wheel;

const UDP_PORT: u16 = 20777;

const USAGE: &str = "\
Usage: g29-shiftlights [OPTIONS]

  --beep            play a beep at the shift point (needs `paplay`)
  --telemetry       save each lap as a CSV file
  --laps-dir PATH   where laps are saved (default: the `laps_dir` setting, else
                    ~/.local/share/g29-shiftlights/laps)
  --dry-run         don't use the wheel, just print what the LEDs would do
  -h, --help        show this help

The wheel may be plugged in at any time; the app keeps looking for it.
";

// Ctrl-C / `kill` should turn the LEDs off, so we need a signal handler. The std library
// has none, so this declares libc's `signal` directly (std already links libc). The handler
// only does an atomic store, which is async-signal-safe. The `ctrlc` crate is the usual
// alternative if you'd rather avoid `unsafe`.
static CONTROL: Control = Control::new();

extern "C" fn on_signal(_signum: i32) {
    CONTROL.request_stop();
}

extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
}

fn install_signal_handlers() {
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    unsafe {
        signal(SIGINT, on_signal);
        signal(SIGTERM, on_signal);
    }
}

fn main() -> std::io::Result<()> {
    // The laps folder comes from the settings file (shared with the window); --laps-dir wins.
    // --beep and --telemetry are only ever set explicitly on the command line.
    let mut cfg = Config::default();
    if let Some(dir) = Settings::load(&paths::settings_file()).laps_dir {
        cfg.laps_dir = dir;
    }
    let mut dry_run = false;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--beep" => CONTROL.set_beep(true),
            "--telemetry" => CONTROL.set_record_laps(true),
            "--laps-dir" => match args.next() {
                Some(dir) => cfg.laps_dir = PathBuf::from(dir),
                None => {
                    eprintln!("--laps-dir needs a folder\n\n{USAGE}");
                    exit(2);
                }
            },
            "--dry-run" => dry_run = true,
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            other => {
                eprintln!("unknown argument: {other}\n\n{USAGE}");
                exit(2);
            }
        }
    }

    let mut sink: Box<dyn LedSink> = if dry_run {
        println!("🧪 Dry run: the wheel is not used");
        Box::new(NullSink)
    } else {
        Box::new(Wheel::new())
    };

    let beeper = if CONTROL.beep() {
        match Beeper::new() {
            Ok(b) => Some(b),
            Err(e) => {
                eprintln!("❌ cannot prepare beep sound: {e}");
                exit(1);
            }
        }
    } else {
        None
    };
    let mut beep = || {
        if let Some(b) = &beeper {
            if let Err(e) = b.play() {
                eprintln!("🔊 Beep error: {e}");
            }
        }
    };

    if CONTROL.record_laps() {
        println!("📁 Telemetry logging to: {}", cfg.laps_dir.display());
    }

    let socket = UdpSocket::bind(("0.0.0.0", UDP_PORT))?;
    println!("📡 Listening on UDP {UDP_PORT}");

    install_signal_handlers();

    let mut on_event = |event: EngineEvent| match event {
        EngineEvent::WheelConnected { description } => {
            println!("✅ G29 connected ({description})")
        }
        EngineEvent::WheelDisconnected { reason: None } => {
            println!("🔌 G29 not found, waiting for it…")
        }
        EngineEvent::WheelDisconnected { reason: Some(reason) } => {
            eprintln!("⚠️  G29 unavailable: {reason}")
        }
        EngineEvent::GameDetected { name, packet_format } => {
            println!("🎮 Detected: {name} (format {packet_format})")
        }
        EngineEvent::Leds { mask, rpm, rev_percent } => {
            println!("RPM: {rpm} | rev: {rev_percent}% | mask: {mask:05b}")
        }
        EngineEvent::Mask(_) | EngineEvent::Telemetry(_) => {}
        EngineEvent::LapSaved { path, samples } => {
            println!("💾 Saved {} ({samples} samples)", path.display())
        }
        EngineEvent::TelemetryLost => println!("💤 No telemetry — LEDs off"),
        EngineEvent::Error(msg) => eprintln!("⚠️  {msg}"),
    };

    engine::run(&socket, sink.as_mut(), &mut beep, &cfg, &CONTROL, &mut on_event)?;

    println!("\n🛑 LEDs off — exiting");
    Ok(())
}

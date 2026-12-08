//! The runtime loop: UDP in, LEDs out, with the timers the JS version got from
//! `setInterval`/`setTimeout` (flashing, startup animation, telemetry watchdog)
//! plus wheel reconnection.
//!
//! It is a single thread driven by deadlines: the UDP read timeout is set to the
//! time until the next due timer, so nothing needs locks. A GUI can run [`run`]
//! on a worker thread, flip switches through [`Control`] and receive
//! [`EngineEvent`]s through a channel.

use std::fs;
use std::io;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::laps::{Lap, LapRecorder};
use crate::leds::{
    self, ShiftLights, FLASH_INTERVAL, STARTUP_INITIAL_DELAY, STARTUP_STEP_DELAY,
    TELEMETRY_TIMEOUT,
};
use crate::parser::{CarTelemetry, Event, Parser};
use crate::timestamp;

/// Upper bound for one wait, so the stop flag is noticed promptly.
const MAX_WAIT: Duration = Duration::from_millis(100);
/// `set_read_timeout` rejects zero, and 1 ms is plenty fine-grained.
const MIN_WAIT: Duration = Duration::from_millis(1);

/// How often to look for the wheel while it is missing or unplugged.
pub const WHEEL_RETRY_INTERVAL: Duration = Duration::from_secs(2);

/// Where LED masks go (the wheel, or a fake in tests).
///
/// The default connection methods describe a device that is always there.
pub trait LedSink {
    /// Fails if the device is gone; the engine then treats the wheel as disconnected.
    fn write_mask(&mut self, mask: u8) -> io::Result<()>;

    fn is_connected(&self) -> bool {
        true
    }

    /// Called periodically while disconnected. `Ok(true)` = connected now,
    /// `Ok(false)` = not there yet (not an error), `Err` = there but unusable
    /// (e.g. permission denied); the message is shown to the user.
    fn try_connect(&mut self) -> io::Result<bool> {
        Ok(true)
    }

    /// Short description for the "connected" event, e.g. the device path.
    fn describe(&self) -> String {
        String::new()
    }
}

/// A sink that does nothing (for `--dry-run`).
pub struct NullSink;

impl LedSink for NullSink {
    fn write_mask(&mut self, _mask: u8) -> io::Result<()> {
        Ok(())
    }

    fn describe(&self) -> String {
        "dry run".to_string()
    }
}

/// Switches that can change while the engine runs (from a signal handler or a GUI thread).
pub struct Control {
    stop: AtomicBool,
    beep: AtomicBool,
    record_laps: AtomicBool,
}

impl Control {
    pub const fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            beep: AtomicBool::new(false),
            record_laps: AtomicBool::new(false),
        }
    }

    /// Ask [`run`] to return. Async-signal-safe (a single atomic store).
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Play the shift beep (the beep callback is only called while this is on).
    pub fn set_beep(&self, on: bool) {
        self.beep.store(on, Ordering::Relaxed);
    }

    pub fn beep(&self) -> bool {
        self.beep.load(Ordering::Relaxed)
    }

    /// Record laps to CSV files. Turning it off saves the lap in progress.
    pub fn set_record_laps(&self, on: bool) {
        self.record_laps.store(on, Ordering::Relaxed);
    }

    pub fn record_laps(&self) -> bool {
        self.record_laps.load(Ordering::Relaxed)
    }
}

impl Default for Control {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub laps_dir: PathBuf,
    pub startup_animation: bool,
    pub flash_interval: Duration,
    pub telemetry_timeout: Duration,
    pub wheel_retry_interval: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            laps_dir: crate::paths::default_laps_dir(),
            startup_animation: true,
            flash_interval: FLASH_INTERVAL,
            telemetry_timeout: TELEMETRY_TIMEOUT,
            wheel_retry_interval: WHEEL_RETRY_INTERVAL,
        }
    }
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    /// The wheel is connected (at start, or after it came back).
    WheelConnected { description: String },
    /// The wheel is missing or went away. `reason` is `None` when it simply
    /// isn't there; an error message (permission denied, write failed) otherwise.
    /// A repeated identical reason is reported only once.
    WheelDisconnected { reason: Option<String> },
    /// First packet of a session with a known format.
    GameDetected { name: &'static str, packet_format: u16 },
    /// Every LED mask the engine sets, including flash toggles and the startup
    /// animation, even while the wheel is disconnected (so a UI can mirror the lights).
    Mask(u8),
    /// A new LED mask was chosen because of telemetry.
    Leds { mask: u8, rpm: u16, rev_percent: u8 },
    /// Every valid telemetry sample (for a live UI).
    Telemetry(CarTelemetry),
    LapSaved { path: PathBuf, samples: usize },
    /// No telemetry for `telemetry_timeout`; LEDs were turned off.
    TelemetryLost,
    /// Non-fatal problem (e.g. a lap file couldn't be written).
    Error(String),
}

struct Startup {
    frames: Vec<u8>,
    next_index: usize,
    next_at: Instant,
}

struct Engine<'a> {
    cfg: &'a Config,
    control: &'a Control,
    sink: &'a mut dyn LedSink,
    beep: &'a mut dyn FnMut(),
    on_event: &'a mut dyn FnMut(EngineEvent),

    parser: Parser,
    lights: ShiftLights,
    recorder: LapRecorder,
    was_recording: bool,

    next_flash: Option<Instant>,
    watchdog: Option<Instant>,
    startup: Option<Startup>,

    wheel_connected: bool,
    next_wheel_retry: Option<Instant>,
    last_wheel_error: Option<String>,
}

/// Runs until [`Control::request_stop`] (or a socket error). Turns the LEDs off and saves
/// the in-progress lap before returning.
pub fn run(
    socket: &UdpSocket,
    sink: &mut dyn LedSink,
    beep: &mut dyn FnMut(),
    cfg: &Config,
    control: &Control,
    on_event: &mut dyn FnMut(EngineEvent),
) -> io::Result<()> {
    let mut engine = Engine {
        cfg,
        control,
        sink,
        beep,
        on_event,
        parser: Parser::new(),
        lights: ShiftLights::new(),
        recorder: LapRecorder::new(),
        was_recording: false,
        next_flash: None,
        watchdog: None,
        startup: None,
        wheel_connected: false,
        next_wheel_retry: None,
        last_wheel_error: None,
    };
    engine.init_wheel(Instant::now());

    let mut buf = [0u8; 2048];
    while !control.should_stop() {
        let now = Instant::now();
        let wait = engine
            .next_deadline()
            .map(|d| d.saturating_duration_since(now))
            .unwrap_or(MAX_WAIT)
            .clamp(MIN_WAIT, MAX_WAIT);
        socket.set_read_timeout(Some(wait))?;

        match socket.recv_from(&mut buf) {
            Ok((len, _)) => engine.handle_packet(&buf[..len], Instant::now()),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
        engine.handle_timers(Instant::now());
    }

    engine.shutdown();
    Ok(())
}

impl Engine<'_> {
    fn emit(&mut self, event: EngineEvent) {
        (self.on_event)(event);
    }

    /// Sets the LEDs. The UI always hears about it; the wheel only if connected.
    /// A failed write means the wheel went away.
    fn write(&mut self, mask: u8) {
        self.emit(EngineEvent::Mask(mask));
        if !self.wheel_connected {
            return;
        }
        if let Err(e) = self.sink.write_mask(mask) {
            self.lose_wheel(Instant::now(), Some(e.to_string()));
        }
    }

    fn init_wheel(&mut self, now: Instant) {
        if self.sink.is_connected() {
            self.wheel_connected = true;
            let description = self.sink.describe();
            self.emit(EngineEvent::WheelConnected { description });
            self.begin_startup(now);
            return;
        }

        // Look right away so problems like "permission denied" show up immediately.
        self.try_reconnect(now);
        if !self.wheel_connected && self.last_wheel_error.is_none() {
            self.emit(EngineEvent::WheelDisconnected { reason: None });
        }
    }

    fn lose_wheel(&mut self, now: Instant, reason: Option<String>) {
        self.wheel_connected = false;
        self.startup = None;
        self.next_wheel_retry = Some(now + self.cfg.wheel_retry_interval);
        self.last_wheel_error = reason.clone();
        self.emit(EngineEvent::WheelDisconnected { reason });
    }

    fn try_reconnect(&mut self, now: Instant) {
        match self.sink.try_connect() {
            Ok(true) => {
                self.wheel_connected = true;
                self.next_wheel_retry = None;
                self.last_wheel_error = None;
                // The LEDs are in an unknown state: make the next telemetry write again.
                self.lights.invalidate();
                let description = self.sink.describe();
                self.emit(EngineEvent::WheelConnected { description });
                self.begin_startup(now);
            }
            Ok(false) => {
                self.next_wheel_retry = Some(now + self.cfg.wheel_retry_interval);
            }
            Err(e) => {
                let message = e.to_string();
                if self.last_wheel_error.as_deref() != Some(message.as_str()) {
                    self.last_wheel_error = Some(message.clone());
                    self.emit(EngineEvent::WheelDisconnected { reason: Some(message) });
                }
                self.next_wheel_retry = Some(now + self.cfg.wheel_retry_interval);
            }
        }
    }

    fn begin_startup(&mut self, now: Instant) {
        if self.cfg.startup_animation {
            self.startup = Some(Startup {
                frames: leds::startup_animation(),
                next_index: 0,
                next_at: now + STARTUP_INITIAL_DELAY,
            });
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        [
            self.next_flash,
            self.watchdog,
            self.next_wheel_retry,
            self.startup.as_ref().map(|s| s.next_at),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Applies the "record laps" switch: turning it on starts fresh, turning it off
    /// saves the lap in progress.
    fn sync_recording(&mut self) -> bool {
        let recording = self.control.record_laps();
        if recording != self.was_recording {
            if recording {
                self.recorder = LapRecorder::new();
            } else if let Some(lap) = self.recorder.finish() {
                self.save_lap(&lap);
            }
            self.was_recording = recording;
        }
        recording
    }

    fn handle_packet(&mut self, msg: &[u8], now: Instant) {
        let recording = self.sync_recording();

        let had_game = self.parser.game().is_some();
        let event = self.parser.parse(msg);
        if !had_game {
            if let Some(game) = self.parser.game() {
                self.emit(EngineEvent::GameDetected {
                    name: game.name,
                    packet_format: game.packet_format,
                });
            }
        }

        match event {
            Some(Event::Lap(lap)) => {
                if recording {
                    if let Some(finished) = self.recorder.on_lap_data(lap.lap_number, lap.distance)
                    {
                        self.save_lap(&finished);
                    }
                }
            }
            Some(Event::Telemetry(t)) => {
                if recording {
                    self.recorder.on_telemetry(&t);
                }

                let update = self.lights.update(t.gear, t.rev_lights_percent);
                if let Some(mask) = update.write {
                    self.write(mask);
                    self.emit(EngineEvent::Leds {
                        mask,
                        rpm: t.rpm,
                        rev_percent: t.rev_lights_percent,
                    });
                }
                if update.beep && self.control.beep() {
                    (self.beep)();
                }

                if !self.lights.is_flashing() {
                    self.next_flash = None;
                } else if self.next_flash.is_none() {
                    self.next_flash = Some(now + self.cfg.flash_interval);
                }

                self.watchdog = Some(now + self.cfg.telemetry_timeout);
                self.emit(EngineEvent::Telemetry(t));
            }
            None => {}
        }
    }

    fn handle_timers(&mut self, now: Instant) {
        // Wheel (re)connection
        if self.next_wheel_retry.is_some_and(|t| t <= now) {
            self.try_reconnect(now);
        }

        // Startup animation
        let frame = match self.startup.as_mut() {
            Some(s) if s.next_at <= now => {
                let mask = s.frames[s.next_index];
                s.next_index += 1;
                s.next_at = now + STARTUP_STEP_DELAY;
                Some((mask, s.next_index >= s.frames.len()))
            }
            _ => None,
        };
        if let Some((mask, done)) = frame {
            self.write(mask);
            if done {
                self.startup = None;
                // The animation touched the LEDs, so the next telemetry must write again.
                self.lights.invalidate();
            }
        }

        // Flashing
        if self.next_flash.is_some_and(|t| t <= now) {
            match self.lights.flash_tick() {
                Some(mask) => {
                    self.write(mask);
                    self.next_flash = Some(now + self.cfg.flash_interval);
                }
                None => self.next_flash = None,
            }
        }

        // Telemetry watchdog
        if self.watchdog.is_some_and(|t| t <= now) {
            self.watchdog = None;
            self.next_flash = None;
            let mask = self.lights.reset();
            self.write(mask);
            self.parser.reset(); // re-detect the game next session
            self.emit(EngineEvent::TelemetryLost);
        }
    }

    fn save_lap(&mut self, lap: &Lap) {
        match write_lap_file(&self.cfg.laps_dir, lap) {
            Ok(path) => self.emit(EngineEvent::LapSaved {
                path,
                samples: lap.samples.len(),
            }),
            Err(e) => self.emit(EngineEvent::Error(format!(
                "could not save lap {}: {e}",
                lap.number
            ))),
        }
    }

    fn shutdown(&mut self) {
        if let Some(lap) = self.recorder.finish() {
            self.save_lap(&lap);
        }
        self.next_flash = None;
        self.startup = None;
        let mask = self.lights.reset();
        self.write(mask);
    }
}

fn write_lap_file(dir: &Path, lap: &Lap) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(lap.file_name(&timestamp::now()));
    fs::write(&path, lap.to_csv())?;
    Ok(path)
}

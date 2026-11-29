//! End-to-end tests: real UDP sockets on loopback, a recording fake instead of the wheel.

use std::fs;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use g29_shiftlights::engine::{self, Config, Control, EngineEvent, LedSink};
use g29_shiftlights::game::F1_25;
use g29_shiftlights::leds::{self, LED_ALL, LED_OFF};

/// Fake wheel. `plugged` plays the role of the USB cable.
#[derive(Clone)]
struct RecordingSink {
    writes: Arc<Mutex<Vec<u8>>>,
    plugged: Arc<AtomicBool>,
}

impl Default for RecordingSink {
    fn default() -> Self {
        Self { writes: Arc::default(), plugged: Arc::new(AtomicBool::new(true)) }
    }
}

impl RecordingSink {
    fn unplugged() -> Self {
        let sink = Self::default();
        sink.set_plugged(false);
        sink
    }

    fn writes(&self) -> Vec<u8> {
        self.writes.lock().unwrap().clone()
    }

    fn set_plugged(&self, plugged: bool) {
        self.plugged.store(plugged, Ordering::Relaxed);
    }
}

impl LedSink for RecordingSink {
    fn write_mask(&mut self, mask: u8) -> io::Result<()> {
        if !self.plugged.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "unplugged"));
        }
        self.writes.lock().unwrap().push(mask);
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.plugged.load(Ordering::Relaxed)
    }

    fn try_connect(&mut self) -> io::Result<bool> {
        Ok(self.plugged.load(Ordering::Relaxed))
    }

    fn describe(&self) -> String {
        "fake wheel".to_string()
    }
}

type Events = Arc<Mutex<Vec<EngineEvent>>>;

fn has_event(events: &Events, pred: impl Fn(&EngineEvent) -> bool) -> bool {
    events.lock().unwrap().iter().any(pred)
}

fn count_events(events: &Events, pred: impl Fn(&EngineEvent) -> bool) -> usize {
    events.lock().unwrap().iter().filter(|e| pred(e)).count()
}

fn telemetry_packet(gear: i8, rpm: u16, rev_percent: u8) -> Vec<u8> {
    let g = &F1_25;
    let mut p = vec![0u8; 1500];
    p[0..2].copy_from_slice(&g.packet_format.to_le_bytes());
    p[g.header.packet_id] = 6;
    p[g.header.player_index] = 0;
    let base = g.header.size;
    p[base + g.telemetry.speed..][..2].copy_from_slice(&250u16.to_le_bytes());
    p[base + g.telemetry.gear] = gear as u8;
    p[base + g.telemetry.rpm..][..2].copy_from_slice(&rpm.to_le_bytes());
    p[base + g.telemetry.rev_lights] = rev_percent;
    p
}

fn lap_packet(lap: u8, distance: f32) -> Vec<u8> {
    let g = &F1_25;
    let mut p = vec![0u8; 1500];
    p[0..2].copy_from_slice(&g.packet_format.to_le_bytes());
    p[g.header.packet_id] = 2;
    p[g.header.player_index] = 0;
    let base = g.header.size;
    p[base + g.lap_data.lap_distance..][..4].copy_from_slice(&distance.to_le_bytes());
    p[base + g.lap_data.current_lap_num] = lap;
    p
}

fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if cond() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    cond()
}

fn fast_config() -> Config {
    Config {
        startup_animation: false,
        flash_interval: Duration::from_millis(20),
        telemetry_timeout: Duration::from_millis(300),
        wheel_retry_interval: Duration::from_millis(30),
        ..Config::default()
    }
}

/// Runs the engine on a thread, hands the test a sender + handles, then stops it.
fn with_engine_sink(
    cfg: Config,
    sink: RecordingSink,
    test: impl FnOnce(&UdpSocket, SocketAddr, &RecordingSink, &Events, &Control),
) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap();
    let sender = UdpSocket::bind("127.0.0.1:0").unwrap();

    let events: Events = Arc::default();
    let control = Control::new();

    thread::scope(|s| {
        let mut engine_sink = sink.clone();
        let events_for_engine = events.clone();
        let (socket, cfg, control) = (&socket, &cfg, &control);
        let handle = s.spawn(move || {
            let mut on_event = |e: EngineEvent| events_for_engine.lock().unwrap().push(e);
            engine::run(socket, &mut engine_sink, &mut || {}, cfg, control, &mut on_event)
        });

        test(&sender, addr, &sink, &events, control);

        control.request_stop();
        handle.join().unwrap().unwrap();
    });
}

fn with_engine(
    cfg: Config,
    test: impl FnOnce(&UdpSocket, SocketAddr, &RecordingSink, &Events, &Control),
) {
    with_engine_sink(cfg, RecordingSink::default(), test);
}

fn send(sender: &UdpSocket, addr: SocketAddr, packet: &[u8]) {
    sender.send_to(packet, addr).unwrap();
    thread::sleep(Duration::from_millis(15));
}

#[test]
fn progressive_leds_follow_rev_percent_and_only_write_changes() {
    with_engine(fast_config(), |tx, addr, sink, events, _| {
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        send(tx, addr, &telemetry_packet(3, 9100, 61)); // same mask: no write
        send(tx, addr, &telemetry_packet(3, 10000, 80));
        assert!(wait_until(Duration::from_secs(1), || sink.writes().len() >= 2));
        assert_eq!(sink.writes(), vec![0b00111, 0b01111]);

        assert!(has_event(events, |e| matches!(
            e,
            EngineEvent::WheelConnected { description } if description == "fake wheel"
        )));
        assert!(has_event(events, |e| matches!(
            e,
            EngineEvent::GameDetected { name: "F1 25", packet_format: 2025 }
        )));

        // The UI sees exactly what the wheel got.
        let masks: Vec<u8> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| if let EngineEvent::Mask(m) = e { Some(*m) } else { None })
            .collect();
        assert_eq!(masks, sink.writes());
        assert_eq!(count_events(events, |e| matches!(e, EngineEvent::Telemetry(_))), 3);
    });
}

#[test]
fn flashes_at_the_shift_point_and_stops_cleanly() {
    with_engine(fast_config(), |tx, addr, sink, _, _| {
        send(tx, addr, &telemetry_packet(3, 12000, 96));
        thread::sleep(Duration::from_millis(250)); // ~12 flash intervals

        let flashing = sink.writes();
        assert_eq!(flashing[0], LED_ALL, "all on immediately");
        assert!(flashing.iter().filter(|&&m| m == LED_OFF).count() >= 3, "{flashing:?}");
        assert!(flashing.iter().filter(|&&m| m == LED_ALL).count() >= 3, "{flashing:?}");
        assert!(flashing.iter().all(|&m| m == LED_ALL || m == LED_OFF));

        // Rev drops: flashing stops with a forced write of the progressive mask.
        send(tx, addr, &telemetry_packet(3, 8000, 10));
        assert!(wait_until(Duration::from_secs(1), || sink.writes().last() == Some(&0b00001)));
        let settled = sink.writes().len();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(sink.writes().len(), settled, "no more flash writes after stopping");
    });
}

#[test]
fn leds_go_off_when_telemetry_stops() {
    with_engine(fast_config(), |tx, addr, sink, events, _| {
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        assert!(wait_until(Duration::from_secs(1), || !sink.writes().is_empty()));

        assert!(wait_until(Duration::from_secs(2), || sink.writes().last() == Some(&LED_OFF)));
        assert!(wait_until(Duration::from_secs(1), || {
            has_event(events, |e| matches!(e, EngineEvent::TelemetryLost))
        }));

        // A new session is detected and written again.
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        assert!(wait_until(Duration::from_secs(1), || sink.writes().last() == Some(&0b00111)));
        let detections =
            count_events(events, |e| matches!(e, EngineEvent::GameDetected { .. }));
        assert_eq!(detections, 2);
    });
}

#[test]
fn startup_animation_plays_before_telemetry() {
    let cfg = Config { startup_animation: true, ..fast_config() };
    with_engine(cfg, |_, _, sink, _, _| {
        let frames = leds::startup_animation();
        assert!(wait_until(Duration::from_secs(3), || sink.writes().len() >= frames.len()));
        assert_eq!(sink.writes(), frames);
    });
}

#[test]
fn startup_animation_does_not_swallow_the_first_telemetry_write() {
    // Telemetry arrives mid-animation; after the animation ends the LEDs must be
    // brought back in line with the current rev percentage.
    let cfg = Config {
        startup_animation: true,
        telemetry_timeout: Duration::from_secs(10),
        ..fast_config()
    };
    with_engine(cfg, |tx, addr, sink, _, _| {
        thread::sleep(Duration::from_millis(350)); // animation has started
        send(tx, addr, &telemetry_packet(3, 9000, 60)); // writes 0b00111 mid-animation
        let total = leds::startup_animation().len() + 1;
        assert!(wait_until(Duration::from_secs(3), || sink.writes().len() >= total));
        thread::sleep(Duration::from_millis(100));

        // Next sample with the same percentage must write again (mask was invalidated).
        let before = sink.writes().len();
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        assert!(wait_until(Duration::from_secs(1), || sink.writes().len() > before));
        assert_eq!(sink.writes().last(), Some(&0b00111));
    });
}

#[test]
fn beep_callback_fires_once_per_shift_only_while_enabled() {
    for enabled in [true, false] {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap();
        let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
        let cfg = fast_config();
        let control = Control::new();
        control.set_beep(enabled);
        let beeps = Arc::new(Mutex::new(0u32));

        thread::scope(|s| {
            let beeps_in_engine = beeps.clone();
            let (socket, cfg, control) = (&socket, &cfg, &control);
            let handle = s.spawn(move || {
                let mut sink = RecordingSink::default();
                let mut beep = || *beeps_in_engine.lock().unwrap() += 1;
                engine::run(socket, &mut sink, &mut beep, cfg, control, &mut |_| {})
            });

            send(&tx, addr, &telemetry_packet(3, 9000, 50));
            send(&tx, addr, &telemetry_packet(4, 9000, 50)); // upshift arms the beep
            send(&tx, addr, &telemetry_packet(4, 12000, 96));
            send(&tx, addr, &telemetry_packet(4, 12000, 98));
            thread::sleep(Duration::from_millis(50));

            control.request_stop();
            handle.join().unwrap().unwrap();
        });

        assert_eq!(*beeps.lock().unwrap(), if enabled { 1 } else { 0 }, "enabled={enabled}");
    }
}

fn temp_laps_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("g29-laps-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn lap_files(dir: &PathBuf) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort_by_key(|p| p.file_name().unwrap().to_owned());
    files
}

fn find_lap<'a>(files: &'a [PathBuf], suffix: &str) -> &'a PathBuf {
    files.iter().find(|p| p.to_string_lossy().ends_with(suffix)).unwrap()
}

#[test]
fn saves_a_lap_file_when_the_lap_number_advances_and_the_last_lap_on_exit() {
    let dir = temp_laps_dir("laps");
    let cfg = Config {
        laps_dir: dir.clone(),
        telemetry_timeout: Duration::from_secs(10),
        ..fast_config()
    };

    with_engine(cfg, |tx, addr, _, events, control| {
        control.set_record_laps(true);
        send(tx, addr, &lap_packet(1, 100.0));
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        send(tx, addr, &lap_packet(1, 250.5));
        send(tx, addr, &telemetry_packet(3, 9500, 60));
        send(tx, addr, &lap_packet(2, 5.0)); // lap 1 is finished and saved
        assert!(wait_until(Duration::from_secs(1), || {
            has_event(events, |e| matches!(e, EngineEvent::LapSaved { .. }))
        }));
        send(tx, addr, &telemetry_packet(3, 9500, 60)); // belongs to lap 2, saved on shutdown
    });

    let files = lap_files(&dir);
    assert_eq!(files.len(), 2, "{files:?}");
    assert_eq!(
        fs::read_to_string(find_lap(&files, "_lap_01.csv")).unwrap(),
        "distance,speed,throttle,brake,steer,gear,rpm\n\
         100.0,250,0.000,0.000,0.000,3,9000\n\
         250.5,250,0.000,0.000,0.000,3,9500"
    );
    let lap2 = fs::read_to_string(find_lap(&files, "_lap_02.csv")).unwrap();
    assert_eq!(lap2.lines().count(), 2); // header + 1 sample

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nothing_is_recorded_while_the_switch_is_off() {
    let dir = temp_laps_dir("off");
    let cfg = Config { laps_dir: dir.clone(), ..fast_config() };
    with_engine(cfg, |tx, addr, _, _, _| {
        send(tx, addr, &lap_packet(1, 0.0));
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        send(tx, addr, &lap_packet(2, 0.0));
    });
    assert!(!dir.exists());
}

#[test]
fn recording_can_be_switched_off_and_on_while_running() {
    let dir = temp_laps_dir("toggle");
    let cfg = Config {
        laps_dir: dir.clone(),
        telemetry_timeout: Duration::from_secs(10),
        ..fast_config()
    };

    with_engine(cfg, |tx, addr, _, events, control| {
        control.set_record_laps(true);
        send(tx, addr, &lap_packet(1, 100.0));
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        send(tx, addr, &telemetry_packet(3, 9500, 60));

        // Switching off saves the lap in progress (noticed on the next packet) ...
        control.set_record_laps(false);
        send(tx, addr, &telemetry_packet(3, 9600, 60));
        assert!(wait_until(Duration::from_secs(1), || {
            count_events(events, |e| matches!(e, EngineEvent::LapSaved { .. })) == 1
        }));
        send(tx, addr, &telemetry_packet(3, 9700, 60)); // not recorded

        // ... and switching on again starts fresh.
        control.set_record_laps(true);
        send(tx, addr, &lap_packet(3, 0.0));
        send(tx, addr, &telemetry_packet(3, 9800, 60));
    });

    let files = lap_files(&dir);
    assert_eq!(files.len(), 2, "{files:?}");
    let lap1 = fs::read_to_string(find_lap(&files, "_lap_01.csv")).unwrap();
    assert_eq!(lap1.lines().count(), 3, "header + the two samples before switching off");
    let lap3 = fs::read_to_string(find_lap(&files, "_lap_03.csv")).unwrap();
    assert_eq!(lap3.lines().count(), 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn starts_without_a_wheel_and_connects_when_it_shows_up() {
    with_engine_sink(fast_config(), RecordingSink::unplugged(), |tx, addr, sink, events, _| {
        assert!(wait_until(Duration::from_secs(1), || {
            has_event(events, |e| matches!(e, EngineEvent::WheelDisconnected { reason: None }))
        }));

        // Telemetry still drives the on-screen LEDs, but nothing reaches the wheel.
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        thread::sleep(Duration::from_millis(60));
        assert!(sink.writes().is_empty());
        assert!(has_event(events, |e| matches!(e, EngineEvent::Mask(0b00111))));
        // "Not found" is reported once, not on every retry.
        assert_eq!(
            count_events(events, |e| matches!(e, EngineEvent::WheelDisconnected { .. })),
            1
        );

        sink.set_plugged(true);
        assert!(wait_until(Duration::from_secs(1), || {
            has_event(events, |e| matches!(e, EngineEvent::WheelConnected { .. }))
        }));

        // The state was invalidated, so the same rev percentage is written now.
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        assert!(wait_until(Duration::from_secs(1), || sink.writes().last() == Some(&0b00111)));
    });
}

#[test]
fn unplugging_is_reported_and_the_wheel_recovers() {
    with_engine(fast_config(), |tx, addr, sink, events, _| {
        send(tx, addr, &telemetry_packet(3, 9000, 60));
        assert!(wait_until(Duration::from_secs(1), || sink.writes() == vec![0b00111]));

        sink.set_plugged(false);
        send(tx, addr, &telemetry_packet(3, 10000, 80)); // this write fails
        assert!(wait_until(Duration::from_secs(1), || {
            has_event(events, |e| {
                matches!(e, EngineEvent::WheelDisconnected { reason: Some(_) })
            })
        }));

        // More samples while unplugged don't spam errors.
        send(tx, addr, &telemetry_packet(3, 10500, 85));
        thread::sleep(Duration::from_millis(100));
        assert_eq!(
            count_events(events, |e| matches!(e, EngineEvent::WheelDisconnected { .. })),
            1
        );

        sink.set_plugged(true);
        assert!(wait_until(Duration::from_secs(1), || {
            count_events(events, |e| matches!(e, EngineEvent::WheelConnected { .. })) == 2
        }));
        send(tx, addr, &telemetry_packet(3, 10500, 85));
        assert!(wait_until(Duration::from_secs(1), || sink.writes().last() == Some(&0b01111)));
    });
}

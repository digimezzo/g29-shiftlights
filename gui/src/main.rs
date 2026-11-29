//! Libadwaita window for g29-shiftlights.
//!
//! The engine from the core crate runs on a worker thread and sends `EngineEvent`s
//! through a channel; this file only shows them and flips the `Control` switches.
//! All GTK calls happen on the main thread.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::net::UdpSocket;
use std::rc::Rc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use adw::prelude::*;
use g29_shiftlights::beep::Beeper;
use g29_shiftlights::engine::{self, Config, Control, EngineEvent};
use g29_shiftlights::parser::CarTelemetry;
use g29_shiftlights::wheel::Wheel;
use gtk::glib;

const APP_ID: &str = "dev.example.G29ShiftLights";
const UDP_PORT: u16 = 20777;

/// Approximate LED colours, left to right.
const LED_COLORS: [(f64, f64, f64); 5] = [
    (0.20, 0.80, 0.30),
    (0.20, 0.80, 0.30),
    (0.95, 0.75, 0.10),
    (0.90, 0.25, 0.20),
    (0.90, 0.25, 0.20),
];

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}

fn build_ui(app: &adw::Application) {
    // A second launch just raises the existing window instead of starting a second engine.
    if let Some(window) = app.active_window() {
        window.present();
        return;
    }

    let control = Arc::new(Control::new());
    let (tx, rx) = async_channel::unbounded::<EngineEvent>();
    let worker = spawn_engine(tx, control.clone());

    let ui = Rc::new(Ui::new(&control));

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&adw::HeaderBar::new());
    root.append(&ui.toasts);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("G29 Shift Lights")
        .default_width(440)
        .default_height(660)
        .content(&root)
        .build();

    // Closing the window stops the engine first, so it can turn the LEDs off and
    // save the lap in progress. The engine notices within ~100 ms.
    let worker = RefCell::new(Some(worker));
    {
        let control = control.clone();
        window.connect_close_request(move |_| {
            control.request_stop();
            if let Some(handle) = worker.borrow_mut().take() {
                let _ = handle.join();
            }
            glib::Propagation::Proceed
        });
    }

    // Engine events arrive on the main loop.
    glib::spawn_future_local({
        let ui = ui.clone();
        async move {
            while let Ok(event) = rx.recv().await {
                ui.handle(event);
            }
        }
    });

    window.present();
}

/// Runs the engine on its own thread. Every event goes to the UI through `tx`.
fn spawn_engine(tx: async_channel::Sender<EngineEvent>, control: Arc<Control>) -> JoinHandle<()> {
    thread::spawn(move || {
        let send = |event: EngineEvent| {
            let _ = tx.send_blocking(event);
        };

        let socket = match UdpSocket::bind(("0.0.0.0", UDP_PORT)) {
            Ok(socket) => socket,
            Err(e) => {
                send(EngineEvent::Error(format!(
                    "Cannot listen on UDP port {UDP_PORT}: {e}. Is another instance running?"
                )));
                return;
            }
        };

        let mut wheel = Wheel::new();
        let beeper = Beeper::new().ok();
        let mut beep = || {
            if let Some(beeper) = &beeper {
                let _ = beeper.play();
            }
        };
        let mut on_event = |event: EngineEvent| send(event);

        if let Err(e) = engine::run(
            &socket,
            &mut wheel,
            &mut beep,
            &Config::default(),
            &control,
            &mut on_event,
        ) {
            send(EngineEvent::Error(format!("Engine stopped: {e}")));
        }
    })
}

/// All widgets that change while running, plus the toast overlay that is the window content.
struct Ui {
    toasts: adw::ToastOverlay,
    led_area: gtk::DrawingArea,
    mask: Rc<Cell<u8>>,
    rpm_label: gtk::Label,
    rev_bar: gtk::ProgressBar,
    gear_label: gtk::Label,
    speed_label: gtk::Label,
    wheel_row: adw::ActionRow,
    game_row: adw::ActionRow,
    telemetry_row: adw::ActionRow,
    receiving: Cell<bool>,
}

impl Ui {
    fn new(control: &Arc<Control>) -> Self {
        // --- live display ---
        let mask = Rc::new(Cell::new(0u8));
        let led_area = gtk::DrawingArea::builder()
            .content_width(300)
            .content_height(60)
            .halign(gtk::Align::Center)
            .build();
        led_area.set_draw_func({
            let mask = mask.clone();
            move |_, cr, width, height| draw_leds(cr, width, height, mask.get())
        });

        let rev_bar = gtk::ProgressBar::new();

        let rpm_label = gtk::Label::new(Some("– rpm"));
        rpm_label.add_css_class("title-2");

        let gear_label = gtk::Label::new(Some("–"));
        gear_label.add_css_class("title-1");
        let speed_label = gtk::Label::new(Some("– km/h"));
        speed_label.add_css_class("title-3");
        speed_label.add_css_class("dim-label");

        let gear_speed = gtk::Box::new(gtk::Orientation::Horizontal, 24);
        gear_speed.set_halign(gtk::Align::Center);
        gear_speed.append(&gtk::Label::new(Some("Gear")));
        gear_speed.append(&gear_label);
        gear_speed.append(&speed_label);

        // --- status ---
        let wheel_row = status_row("Wheel", "Looking for the G29…");
        let game_row = status_row("Game", "Not detected");
        let telemetry_row = status_row("Telemetry", "Waiting for the game");

        let status = adw::PreferencesGroup::builder().title("Status").build();
        status.add(&wheel_row);
        status.add(&game_row);
        status.add(&telemetry_row);

        // --- options ---
        let beep_row = switch_row("Shift beep", "Play a tone at the shift point", {
            let control = control.clone();
            move |on| control.set_beep(on)
        });
        let record_row = switch_row(
            "Record laps",
            "Save each lap as CSV in the “laps” folder of the working directory",
            {
                let control = control.clone();
                move |on| control.set_record_laps(on)
            },
        );

        let options = adw::PreferencesGroup::builder().title("Options").build();
        options.add(&beep_row);
        options.add(&record_row);

        // --- layout ---
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .margin_top(18)
            .margin_bottom(24)
            .margin_start(18)
            .margin_end(18)
            .build();
        content.append(&led_area);
        content.append(&rpm_label);
        content.append(&rev_bar);
        content.append(&gear_speed);
        content.append(&status);
        content.append(&options);

        let clamp = adw::Clamp::builder().maximum_size(480).child(&content).build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();

        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&scroller));

        Self {
            toasts,
            led_area,
            mask,
            rpm_label,
            rev_bar,
            gear_label,
            speed_label,
            wheel_row,
            game_row,
            telemetry_row,
            receiving: Cell::new(false),
        }
    }

    fn handle(&self, event: EngineEvent) {
        match event {
            EngineEvent::WheelConnected { description } => {
                let text = if description.is_empty() {
                    "Connected".to_string()
                } else {
                    format!("Connected · {description}")
                };
                self.wheel_row.set_subtitle(&text);
            }
            EngineEvent::WheelDisconnected { reason: None } => {
                self.wheel_row
                    .set_subtitle("Not found. It connects automatically when plugged in.");
            }
            EngineEvent::WheelDisconnected { reason: Some(reason) } => {
                self.wheel_row.set_subtitle(&format!("Unavailable: {reason}"));
                self.toast(&format!("Wheel: {reason}"));
            }
            EngineEvent::GameDetected { name, .. } => self.game_row.set_subtitle(name),
            EngineEvent::Mask(mask) => {
                self.mask.set(mask);
                self.led_area.queue_draw();
            }
            EngineEvent::Telemetry(t) => self.show_telemetry(&t),
            EngineEvent::TelemetryLost => self.show_idle(),
            EngineEvent::LapSaved { path, samples } => {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("lap");
                self.toast(&format!("Saved {name} ({samples} samples)"));
            }
            EngineEvent::Error(message) => self.toast(&message),
            EngineEvent::Leds { .. } => {}
        }
    }

    fn show_telemetry(&self, t: &CarTelemetry) {
        self.rpm_label.set_label(&format!("{} rpm", t.rpm));
        self.rev_bar
            .set_fraction(f64::from(t.rev_lights_percent.min(100)) / 100.0);
        self.gear_label.set_label(&gear_text(t.gear));
        self.speed_label.set_label(&format!("{} km/h", t.speed));
        // Only touch the row when the state changes (telemetry arrives ~60 times a second).
        if !self.receiving.replace(true) {
            self.telemetry_row.set_subtitle("Receiving");
        }
    }

    fn show_idle(&self) {
        self.rpm_label.set_label("– rpm");
        self.rev_bar.set_fraction(0.0);
        self.gear_label.set_label("–");
        self.speed_label.set_label("– km/h");
        self.receiving.set(false);
        self.telemetry_row.set_subtitle("Waiting for the game");
        self.game_row.set_subtitle("Not detected");
    }

    fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::new(text));
    }
}

fn status_row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder().title(title).subtitle(subtitle).build()
}

fn switch_row(title: &str, subtitle: &str, on_toggle: impl Fn(bool) + 'static) -> adw::ActionRow {
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .activatable_widget(&switch)
        .build();
    row.add_suffix(&switch);
    switch.connect_active_notify(move |switch| on_toggle(switch.is_active()));
    row
}

fn gear_text(gear: i8) -> String {
    match gear {
        -1 => "R".to_string(),
        0 => "N".to_string(),
        n => n.to_string(),
    }
}

/// Five circles, lit according to the mask (bit 0 = leftmost), like the wheel's LEDs.
fn draw_leds(cr: &gtk::cairo::Context, width: i32, height: i32, mask: u8) {
    let count = LED_COLORS.len() as f64;
    let (w, h) = (f64::from(width), f64::from(height));
    let radius = (h / 2.0 - 4.0).min(w / (count * 2.6));
    let spacing = radius * 2.6;
    let x0 = w / 2.0 - spacing * (count - 1.0) / 2.0;
    let y = h / 2.0;

    for (i, (r, g, b)) in LED_COLORS.iter().enumerate() {
        if mask & (1 << i) != 0 {
            cr.set_source_rgb(*r, *g, *b);
        } else {
            cr.set_source_rgba(0.5, 0.5, 0.5, 0.30);
        }
        cr.arc(x0 + spacing * i as f64, y, radius, 0.0, 2.0 * PI);
        let _ = cr.fill();
    }
}

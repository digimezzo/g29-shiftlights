//! Libadwaita window for g29-shiftlights.
//!
//! The engine from the core crate runs on a worker thread and sends `EngineEvent`s
//! through a channel; this file only shows them and flips the `Control` switches.
//! All GTK calls happen on the main thread. Settings, lap listing and the browser
//! viewer page come from the core crate (`settings`, `lapfiles`, `viewer_page`).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::f64::consts::PI;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use adw::prelude::*;
use g29_shiftlights::beep::Beeper;
use g29_shiftlights::engine::{self, Config, Control, EngineEvent};
use g29_shiftlights::lapfiles::{self, LapFile};
use g29_shiftlights::parser::CarTelemetry;
use g29_shiftlights::paths;
use g29_shiftlights::settings::Settings;
use g29_shiftlights::viewer_page;
use g29_shiftlights::wheel::Wheel;
use gtk::glib;

const APP_ID: &str = "dev.example.G29ShiftLights";
const UDP_PORT: u16 = 20777;

/// How many of the newest laps are listed in the window.
const LAP_LIST_LIMIT: usize = 15;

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

    // Saved settings: the switches start the way they were left, laps go to the saved folder.
    let settings_path = paths::settings_file();
    let settings = Settings::load(&settings_path);
    let laps_dir = settings.laps_dir_or_default();

    let control = Arc::new(Control::new());
    control.set_beep(settings.beep);
    control.set_record_laps(settings.record_laps);

    let (tx, rx) = async_channel::unbounded::<EngineEvent>();
    let cfg = Config { laps_dir: laps_dir.clone(), ..Config::default() };
    let worker = spawn_engine(tx, control.clone(), cfg);

    let ui = Rc::new(Ui::new(
        &control,
        Rc::new(RefCell::new(settings)),
        settings_path,
        laps_dir,
    ));
    ui.refresh_laps();

    // Two pages ("Live" and "Laps"), switched from the header bar, so neither gets tall.
    let switcher = adw::ViewSwitcher::builder()
        .stack(&ui.stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&switcher));

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&header);
    root.append(&ui.toasts);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("G29 Shift Lights")
        .default_width(440)
        .default_height(560)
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
fn spawn_engine(
    tx: async_channel::Sender<EngineEvent>,
    control: Arc<Control>,
    cfg: Config,
) -> JoinHandle<()> {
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

        if let Err(e) = engine::run(&socket, &mut wheel, &mut beep, &cfg, &control, &mut on_event) {
            send(EngineEvent::Error(format!("Engine stopped: {e}")));
        }
    })
}

/// All widgets that change while running, plus the toast overlay that is the window content.
struct Ui {
    toasts: adw::ToastOverlay,
    stack: adw::ViewStack,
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

    // recent laps
    laps_dir: PathBuf,
    laps_group: adw::PreferencesGroup,
    lap_rows: RefCell<Vec<adw::ActionRow>>,
    selected: Rc<RefCell<HashSet<PathBuf>>>,
    open_button: gtk::Button,
}

impl Ui {
    fn new(
        control: &Arc<Control>,
        settings: Rc<RefCell<Settings>>,
        settings_path: PathBuf,
        laps_dir: PathBuf,
    ) -> Self {
        let toasts = adw::ToastOverlay::new();

        // --- live display ---
        let mask = Rc::new(Cell::new(0u8));
        let led_area = gtk::DrawingArea::builder()
            .content_width(300)
            .content_height(52)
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

        // --- options (saved whenever they change) ---
        let (beep_on, record_on) = {
            let s = settings.borrow();
            (s.beep, s.record_laps)
        };
        let beep_row = switch_row("Shift beep", "Play a tone at the shift point", beep_on, {
            let (control, settings, path, toasts) = (
                control.clone(),
                settings.clone(),
                settings_path.clone(),
                toasts.clone(),
            );
            move |on| {
                control.set_beep(on);
                persist(&settings, &path, &toasts, |s| s.beep = on);
            }
        });
        let record_row = switch_row(
            "Record laps",
            "Save each lap as a CSV file in the laps folder",
            record_on,
            {
                let (control, settings, path, toasts) = (
                    control.clone(),
                    settings.clone(),
                    settings_path.clone(),
                    toasts.clone(),
                );
                move |on| {
                    control.set_record_laps(on);
                    persist(&settings, &path, &toasts, |s| s.record_laps = on);
                }
            },
        );

        // "Shift beep" is on the Live page; "Record laps" is on the Laps page (see below).
        let options = adw::PreferencesGroup::builder().title("Options").build();
        options.add(&beep_row);

        // --- recent laps ---
        let selected: Rc<RefCell<HashSet<PathBuf>>> = Rc::default();

        let open_button = gtk::Button::with_label("Open in viewer");
        open_button.set_valign(gtk::Align::Center);
        open_button.set_sensitive(false);
        open_button.set_tooltip_text(Some("Show the ticked laps in the browser, drawn on top of each other"));
        open_button.connect_clicked({
            let (selected, toasts) = (selected.clone(), toasts.clone());
            move |_| {
                // File names start with the timestamp, so sorting by name is chronological.
                let mut files: Vec<PathBuf> = selected.borrow().iter().cloned().collect();
                files.sort();
                match viewer_page::write_viewer_page(&files) {
                    Ok(page) => open_uri(&toasts, &gtk::gio::File::for_path(&page).uri()),
                    Err(e) => show_toast(&toasts, &e.to_string()),
                }
            }
        });

        let folder_button = gtk::Button::with_label("Open");
        folder_button.set_valign(gtk::Align::Center);
        folder_button.set_tooltip_text(Some("Open the laps folder in your file manager"));
        folder_button.connect_clicked({
            let (dir, toasts) = (laps_dir.clone(), toasts.clone());
            move |_| {
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    show_toast(&toasts, &format!("Cannot create {}: {e}", dir.display()));
                    return;
                }
                open_uri(&toasts, &gtk::gio::File::for_path(&dir).uri());
            }
        });

        // The buttons are rows inside the groups. (PreferencesGroup::set_header_suffix
        // would put them in the header, but it needs the libadwaita crate's `v1_1` feature,
        // which a plain `cargo add libadwaita` does not enable.)
        let folder_text = laps_dir.to_string_lossy().into_owned();
        let folder_row = adw::ActionRow::builder()
            .title("Laps folder")
            .subtitle(glib::markup_escape_text(folder_text.as_str()))
            .build();
        folder_row.add_suffix(&folder_button);

        let recording = adw::PreferencesGroup::builder().title("Recording").build();
        recording.add(&record_row);
        recording.add(&folder_row);

        let viewer_row = adw::ActionRow::builder()
            .title("Compare in browser")
            .subtitle("Tick laps below, then open them in the viewer")
            .build();
        viewer_row.add_suffix(&open_button);

        let laps_group = adw::PreferencesGroup::builder()
            .title("Recent laps")
            .description("Newest first")
            .build();
        laps_group.add(&viewer_row);

        // --- layout: two pages, "Live" and "Laps" ---
        let live = page_box();
        live.append(&led_area);
        live.append(&rpm_label);
        live.append(&rev_bar);
        live.append(&gear_speed);
        live.append(&status);
        live.append(&options);

        let laps = page_box();
        laps.append(&recording);
        laps.append(&laps_group);

        let stack = adw::ViewStack::new();
        let live_page = stack.add_titled(&scrolled_page(&live), Some("live"), "Live");
        live_page.set_icon_name(Some("utilities-system-monitor-symbolic"));
        let laps_page = stack.add_titled(&scrolled_page(&laps), Some("laps"), "Laps");
        laps_page.set_icon_name(Some("view-list-symbolic"));

        toasts.set_child(Some(&stack));

        Self {
            toasts,
            stack,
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
            laps_dir,
            laps_group,
            lap_rows: RefCell::new(Vec::new()),
            selected,
            open_button,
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
                self.refresh_laps();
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
        show_toast(&self.toasts, text);
    }

    /// Rebuilds the "Recent laps" list from the laps folder (newest first). Ticked laps
    /// stay ticked as long as their files still exist.
    fn refresh_laps(&self) {
        for row in self.lap_rows.borrow_mut().drain(..) {
            self.laps_group.remove(&row);
        }

        let laps = match lapfiles::list_laps(&self.laps_dir, LAP_LIST_LIMIT) {
            Ok(laps) => laps,
            Err(e) => {
                self.toast(&format!("Cannot read {}: {e}", self.laps_dir.display()));
                Vec::new()
            }
        };

        self.selected
            .borrow_mut()
            .retain(|path| laps.iter().any(|lap| &lap.path == path));
        self.open_button
            .set_sensitive(!self.selected.borrow().is_empty());

        let mut rows = self.lap_rows.borrow_mut();
        if laps.is_empty() {
            let row = adw::ActionRow::builder()
                .title("No laps yet")
                .subtitle("Turn on “Record laps” and finish a lap")
                .build();
            self.laps_group.add(&row);
            rows.push(row);
            return;
        }
        for lap in &laps {
            let row = self.lap_row(lap);
            self.laps_group.add(&row);
            rows.push(row);
        }
    }

    fn lap_row(&self, lap: &LapFile) -> adw::ActionRow {
        let check = gtk::CheckButton::new();
        check.set_valign(gtk::Align::Center);
        // Set before connecting the handler, so restoring the tick changes nothing.
        check.set_active(self.selected.borrow().contains(&lap.path));
        check.connect_toggled({
            let (selected, button, path) =
                (self.selected.clone(), self.open_button.clone(), lap.path.clone());
            move |check| {
                let mut selected = selected.borrow_mut();
                if check.is_active() {
                    selected.insert(path.clone());
                } else {
                    selected.remove(&path);
                }
                button.set_sensitive(!selected.is_empty());
            }
        });

        let row = adw::ActionRow::builder()
            .title(format!("Lap {}", lap.lap_number))
            .subtitle(format!("{} UTC · {} samples", lap.timestamp, lap.samples))
            .activatable_widget(&check)
            .build();
        row.add_prefix(&check);
        row
    }
}

/// The vertical box that holds one page's groups.
fn page_box() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build()
}

/// Wraps a page so it scrolls when the window is shorter than its content.
fn scrolled_page(content: &gtk::Box) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder().maximum_size(480).child(content).build();
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build()
}

fn show_toast(toasts: &adw::ToastOverlay, text: &str) {
    toasts.add_toast(adw::Toast::new(text));
}

/// Opens a `file://` URI with the default application (file manager, browser).
fn open_uri(toasts: &adw::ToastOverlay, uri: &str) {
    if let Err(e) =
        gtk::gio::AppInfo::launch_default_for_uri(uri, None::<&gtk::gio::AppLaunchContext>)
    {
        show_toast(toasts, &format!("Cannot open {uri}: {e}"));
    }
}

/// Applies a change to the settings and saves the file; a failed save is shown as a toast.
fn persist(
    settings: &Rc<RefCell<Settings>>,
    path: &Path,
    toasts: &adw::ToastOverlay,
    update: impl FnOnce(&mut Settings),
) {
    let mut settings = settings.borrow_mut();
    update(&mut *settings);
    if let Err(e) = settings.save(path) {
        show_toast(toasts, &format!("Could not save settings: {e}"));
    }
}

fn status_row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder().title(title).subtitle(subtitle).build()
}

fn switch_row(
    title: &str,
    subtitle: &str,
    initial: bool,
    on_toggle: impl Fn(bool) + 'static,
) -> adw::ActionRow {
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    // Set before connecting the handler, so showing the saved state doesn't save it again.
    switch.set_active(initial);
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

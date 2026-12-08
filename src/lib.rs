//! G29 shift lights for F1 22 / F1 25 telemetry.
//!
//! Pure logic (no I/O, easy to test):
//! * [`game`]   – per-game packet layouts (the old `GAMES` table)
//! * [`parser`] – UDP packet bytes -> [`parser::Event`]
//! * [`leds`]   – RPM/rev-light state machine (mask, flashing, beep, startup animation)
//! * [`laps`]   – per-lap telemetry recording and CSV text
//!
//! Runtime pieces:
//! * [`engine`] – UDP socket + timers loop that drives the above and emits [`engine::EngineEvent`]s
//! * [`wheel`]  – G29 LED output through Linux hidraw
//! * [`beep`]   – shift beep via `paplay`
//! * [`timestamp`] – UTC timestamps for lap file names
//!
//! Files and settings:
//! * [`paths`]       – config and data folders (XDG), default laps folder
//! * [`settings`]    – saved settings (beep, record laps, laps folder)
//! * [`lapfiles`]    – list the saved lap CSVs
//! * [`viewer_page`] – open chosen laps in the browser viewer

pub mod beep;
pub mod engine;
pub mod game;
pub mod lapfiles;
pub mod laps;
pub mod leds;
pub mod parser;
pub mod paths;
pub mod settings;
pub mod timestamp;
pub mod viewer_page;
pub mod wheel;

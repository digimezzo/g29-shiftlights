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

pub mod beep;
pub mod engine;
pub mod game;
pub mod laps;
pub mod leds;
pub mod parser;
pub mod timestamp;
pub mod wheel;

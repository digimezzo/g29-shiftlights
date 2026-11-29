//! Shift-light state machine. Port of `updateLEDs`, the flash logic, the beep
//! arming logic and the startup animation, with no timers or hardware access.
//!
//! The caller feeds it telemetry and acts on what it returns:
//!
//! * [`ShiftLights::update`] on every telemetry packet -> maybe write an LED mask, maybe beep.
//! * [`ShiftLights::flash_tick`] every [`FLASH_INTERVAL`] -> toggles while flashing.
//! * [`ShiftLights::reset`] when telemetry stops for [`TELEMETRY_TIMEOUT`].

use std::time::Duration;

pub const LED_OFF: u8 = 0x00;
pub const LED_ALL: u8 = 0x1f;

/// Time between on/off toggles while flashing.
pub const FLASH_INTERVAL: Duration = Duration::from_millis(50);
/// Turn the LEDs off after this long without a valid telemetry packet.
pub const TELEMETRY_TIMEOUT: Duration = Duration::from_millis(2000);

/// Start flashing at or above this rev light percentage...
pub const FLASH_START_PERCENT: u8 = 95;
/// ...and only stop below this one (hysteresis).
pub const FLASH_STOP_PERCENT: u8 = 85;

/// Wait this long before the startup animation (the HID device needs a moment).
pub const STARTUP_INITIAL_DELAY: Duration = Duration::from_millis(300);
/// Delay between startup animation frames.
pub const STARTUP_STEP_DELAY: Duration = Duration::from_millis(80);

/// A LED turns on when the rev percentage is strictly above its threshold.
const LED_THRESHOLDS: [u8; 5] = [5, 25, 50, 75, 90];

/// The progressive LED mask for a rev light percentage (bit 0 = first LED).
pub fn mask_for(rev_percent: u8) -> u8 {
    LED_THRESHOLDS
        .iter()
        .enumerate()
        .filter(|(_, &t)| rev_percent > t)
        .fold(0, |mask, (i, _)| mask | (1 << i))
}

/// Frames of the startup sweep: LEDs fill left to right, then clear left to right.
/// Play them [`STARTUP_STEP_DELAY`] apart, after [`STARTUP_INITIAL_DELAY`].
pub fn startup_animation() -> Vec<u8> {
    let mut frames = Vec::with_capacity(2 * LED_THRESHOLDS.len() + 1);
    let mut mask = LED_OFF;
    for i in 0..LED_THRESHOLDS.len() {
        mask |= 1 << i;
        frames.push(mask);
    }
    for i in 0..LED_THRESHOLDS.len() {
        mask &= !(1 << i);
        frames.push(mask);
    }
    frames.push(LED_OFF);
    frames
}

/// What the caller should do after an [`ShiftLights::update`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Update {
    /// Write this mask to the wheel (`None` = nothing changed, don't spam USB).
    pub write: Option<u8>,
    /// Play the shift beep (the caller decides whether beeping is enabled).
    pub beep: bool,
}

#[derive(Debug)]
pub struct ShiftLights {
    previous_mask: Option<u8>,
    flashing: bool,
    flash_on: bool,
    previous_gear: i8,
    has_beeped_this_shift: bool,
    /// Only armed after a real upshift, so downshift RPM spikes stay quiet.
    beep_armed: bool,
}

impl Default for ShiftLights {
    fn default() -> Self {
        Self::new()
    }
}

impl ShiftLights {
    pub fn new() -> Self {
        Self {
            previous_mask: None,
            flashing: false,
            flash_on: false,
            previous_gear: -1,
            has_beeped_this_shift: false,
            beep_armed: false,
        }
    }

    pub fn is_flashing(&self) -> bool {
        self.flashing
    }

    /// Feed one telemetry sample.
    pub fn update(&mut self, gear: i8, rev_percent: u8) -> Update {
        self.track_gear(gear);

        if rev_percent >= FLASH_START_PERCENT
            || (self.flashing && rev_percent >= FLASH_STOP_PERCENT)
        {
            let write = self.start_flashing();
            let beep = self.beep_armed && !self.has_beeped_this_shift;
            if beep {
                self.has_beeped_this_shift = true;
            }
            return Update { write, beep };
        }

        self.stop_flashing();

        let mask = mask_for(rev_percent);
        let write = if self.previous_mask != Some(mask) {
            self.previous_mask = Some(mask);
            Some(mask)
        } else {
            None
        };
        Update { write, beep: false }
    }

    /// Call every [`FLASH_INTERVAL`]. Returns the mask to write while flashing.
    pub fn flash_tick(&mut self) -> Option<u8> {
        if !self.flashing {
            return None;
        }
        self.flash_on = !self.flash_on;
        Some(if self.flash_on { LED_ALL } else { LED_OFF })
    }

    /// Forget the last written mask so the next update writes again. Call this after
    /// something else (e.g. the startup animation) has changed the LEDs behind our back.
    pub fn invalidate(&mut self) {
        self.previous_mask = None;
    }

    /// Back to the initial state (telemetry lost). Returns the mask to write (all off).
    pub fn reset(&mut self) -> u8 {
        *self = Self::new();
        LED_OFF
    }

    fn track_gear(&mut self, gear: i8) {
        if self.previous_gear >= 0 && gear > self.previous_gear {
            self.has_beeped_this_shift = false;
            self.beep_armed = true;
        } else if gear < self.previous_gear {
            self.beep_armed = false;
        }
        self.previous_gear = gear;
    }

    fn start_flashing(&mut self) -> Option<u8> {
        if self.flashing {
            return None;
        }
        self.flashing = true;
        self.flash_on = true;
        Some(LED_ALL) // all on immediately, no gap before the first tick
    }

    fn stop_flashing(&mut self) {
        if !self.flashing {
            return;
        }
        self.flashing = false;
        self.flash_on = false;
        // Flashing leaves the LEDs in an unknown state: force the next write.
        self.previous_mask = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_thresholds() {
        let cases = [
            (0, 0b00000),
            (5, 0b00000),
            (6, 0b00001),
            (25, 0b00001),
            (26, 0b00011),
            (50, 0b00011),
            (51, 0b00111),
            (75, 0b00111),
            (76, 0b01111),
            (90, 0b01111),
            (91, 0b11111),
            (100, 0b11111),
        ];
        for (pct, mask) in cases {
            assert_eq!(mask_for(pct), mask, "rev {pct}%");
        }
    }

    #[test]
    fn startup_animation_sweeps_on_then_off() {
        let f = startup_animation();
        assert_eq!(
            f,
            vec![0x01, 0x03, 0x07, 0x0f, 0x1f, 0x1e, 0x1c, 0x18, 0x10, 0x00, 0x00]
        );
    }

    #[test]
    fn only_writes_when_the_mask_changes() {
        let mut l = ShiftLights::new();
        assert_eq!(l.update(3, 60).write, Some(0b00111));
        assert_eq!(l.update(3, 61).write, None);
        assert_eq!(l.update(3, 80).write, Some(0b01111));
        assert_eq!(l.update(3, 0).write, Some(0));
        // The very first update always writes, even when the mask is 0.
        assert_eq!(ShiftLights::new().update(1, 0).write, Some(0));
    }

    #[test]
    fn flashing_starts_at_95_and_has_hysteresis_down_to_85() {
        let mut l = ShiftLights::new();
        l.update(4, 50);

        assert_eq!(l.update(4, 94).write, Some(0b11111));
        assert!(!l.is_flashing());

        // Below the start threshold but never flashed: no flashing at 90.
        let mut l = ShiftLights::new();
        assert_eq!(l.update(4, 90).write, Some(0b01111));
        assert!(!l.is_flashing());

        let mut l = ShiftLights::new();
        assert_eq!(l.update(4, 95).write, Some(LED_ALL));
        assert!(l.is_flashing());
        assert_eq!(l.update(4, 99).write, None); // already flashing
        assert_eq!(l.update(4, 85).write, None); // hysteresis: keeps flashing
        assert!(l.is_flashing());
        assert_eq!(l.update(4, 84).write, Some(mask_for(84))); // stops, forced write
        assert!(!l.is_flashing());
    }

    #[test]
    fn forced_write_after_flashing_even_if_mask_matches_the_old_one() {
        let mut l = ShiftLights::new();
        assert_eq!(l.update(4, 80).write, Some(0b01111));
        l.update(4, 96); // flash
        assert_eq!(l.update(4, 80).write, Some(0b01111));
    }

    #[test]
    fn flash_tick_toggles_only_while_flashing() {
        let mut l = ShiftLights::new();
        assert_eq!(l.flash_tick(), None);
        l.update(4, 96); // writes ALL immediately, flash_on = true
        assert_eq!(l.flash_tick(), Some(LED_OFF));
        assert_eq!(l.flash_tick(), Some(LED_ALL));
        assert_eq!(l.flash_tick(), Some(LED_OFF));
        l.update(4, 10);
        assert_eq!(l.flash_tick(), None);
    }

    #[test]
    fn no_beep_without_an_upshift() {
        let mut l = ShiftLights::new();
        assert!(!l.update(3, 96).beep); // first gear seen, not armed
    }

    #[test]
    fn beeps_once_per_shift_after_an_upshift() {
        let mut l = ShiftLights::new();
        l.update(3, 50);
        l.update(4, 50); // upshift arms the beep
        assert!(l.update(4, 95).beep);
        assert!(!l.update(4, 97).beep);
        assert!(!l.update(4, 90).beep); // still flashing (hysteresis)

        l.update(4, 40); // flashing stopped
        l.update(5, 50); // next upshift re-arms
        assert!(l.update(5, 96).beep);
    }

    #[test]
    fn downshift_disarms_the_beep() {
        let mut l = ShiftLights::new();
        l.update(3, 50);
        l.update(4, 50);
        l.update(3, 50); // downshift
        assert!(!l.update(3, 98).beep); // RPM spike from the downshift: silent
    }

    #[test]
    fn neutral_and_reverse_do_not_arm_the_beep() {
        let mut l = ShiftLights::new();
        l.update(-1, 50); // reverse: previous_gear stays "unset"-ish
        l.update(0, 50); // neutral
        assert!(!l.update(0, 98).beep);
    }

    #[test]
    fn invalidate_forces_the_next_write() {
        let mut l = ShiftLights::new();
        assert_eq!(l.update(3, 60).write, Some(0b00111));
        assert_eq!(l.update(3, 60).write, None);
        l.invalidate();
        assert_eq!(l.update(3, 60).write, Some(0b00111));
    }

    #[test]
    fn reset_clears_everything_and_turns_leds_off() {
        let mut l = ShiftLights::new();
        l.update(3, 50);
        l.update(4, 96);
        assert!(l.is_flashing());

        assert_eq!(l.reset(), LED_OFF);
        assert!(!l.is_flashing());
        assert_eq!(l.flash_tick(), None);
        // Same mask as before reset is written again, and no stale beep arming.
        assert_eq!(l.update(4, 50).write, Some(0b00011));
        assert!(!l.update(4, 98).beep);
    }
}

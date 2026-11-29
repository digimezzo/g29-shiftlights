//! Per-lap telemetry recording. Port of the lap tracking and `saveLap` logic.
//! Pure data in, finished laps and CSV text out; writing files is up to the caller.

use crate::parser::CarTelemetry;

pub const CSV_HEADER: &str = "distance,speed,throttle,brake,steer,gear,rpm";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub distance: f32,
    pub speed: u16,
    pub throttle: f32,
    pub brake: f32,
    pub steer: f32,
    pub gear: i8,
    pub rpm: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lap {
    pub number: u8,
    pub samples: Vec<Sample>,
}

impl Lap {
    /// Same format as the JS version, so the existing `viewer.html` keeps working
    /// (no trailing newline).
    pub fn to_csv(&self) -> String {
        let mut out = String::from(CSV_HEADER);
        for s in &self.samples {
            out.push('\n');
            out.push_str(&format!(
                "{:.1},{},{:.3},{:.3},{:.3},{},{}",
                s.distance, s.speed, s.throttle, s.brake, s.steer, s.gear, s.rpm
            ));
        }
        out
    }

    /// `<timestamp>_lap_07.csv`. The caller supplies the timestamp string.
    pub fn file_name(&self, timestamp: &str) -> String {
        format!("{timestamp}_lap_{:02}.csv", self.number)
    }
}

#[derive(Debug, Default)]
pub struct LapRecorder {
    current_lap: u8,
    last_distance: f32,
    samples: Vec<Sample>,
}

impl LapRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current_lap(&self) -> u8 {
        self.current_lap
    }

    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    /// Feed a Lap Data packet. Returns the lap that just finished, if the lap number advanced.
    pub fn on_lap_data(&mut self, lap_number: u8, distance: f32) -> Option<Lap> {
        self.last_distance = distance;

        let finished = if lap_number > self.current_lap && self.current_lap > 0 {
            self.take_lap()
        } else {
            None
        };
        self.current_lap = lap_number;
        finished
    }

    /// Feed a Car Telemetry sample; it is stamped with the latest lap distance.
    pub fn on_telemetry(&mut self, t: &CarTelemetry) {
        self.samples.push(Sample {
            distance: self.last_distance,
            speed: t.speed,
            throttle: t.throttle,
            brake: t.brake,
            steer: t.steer,
            gear: t.gear,
            rpm: t.rpm,
        });
    }

    /// The in-progress lap (call on exit so it isn't lost). `None` if there's nothing to save.
    pub fn finish(&mut self) -> Option<Lap> {
        if self.current_lap > 0 {
            self.take_lap()
        } else {
            None
        }
    }

    fn take_lap(&mut self) -> Option<Lap> {
        if self.samples.is_empty() {
            return None;
        }
        Some(Lap {
            number: self.current_lap,
            samples: std::mem::take(&mut self.samples),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn telem(speed: u16, rpm: u16) -> CarTelemetry {
        CarTelemetry {
            speed,
            throttle: 0.5,
            steer: -0.1,
            brake: 0.0,
            gear: 5,
            rpm,
            rev_lights_percent: 50,
        }
    }

    #[test]
    fn samples_are_stamped_with_the_latest_distance() {
        let mut r = LapRecorder::new();
        r.on_lap_data(1, 100.0);
        r.on_telemetry(&telem(200, 9000));
        r.on_lap_data(1, 150.5);
        r.on_telemetry(&telem(210, 9500));

        let lap = r.finish().unwrap();
        assert_eq!(lap.number, 1);
        assert_eq!(lap.samples[0].distance, 100.0);
        assert_eq!(lap.samples[1].distance, 150.5);
    }

    #[test]
    fn lap_number_advance_finishes_the_previous_lap() {
        let mut r = LapRecorder::new();
        assert_eq!(r.on_lap_data(1, 0.0), None); // first lap data: nothing to finish
        r.on_telemetry(&telem(100, 8000));
        r.on_telemetry(&telem(110, 8100));
        assert_eq!(r.on_lap_data(1, 50.0), None);

        let done = r.on_lap_data(2, 0.0).expect("lap 1 should finish");
        assert_eq!(done.number, 1);
        assert_eq!(done.samples.len(), 2);
        assert_eq!(r.current_lap(), 2);
        assert_eq!(r.sample_count(), 0);
    }

    #[test]
    fn samples_before_the_first_lap_data_do_not_become_a_lap() {
        let mut r = LapRecorder::new();
        r.on_telemetry(&telem(100, 8000)); // lap number still 0
        assert_eq!(r.finish(), None);
    }

    #[test]
    fn empty_lap_is_not_emitted() {
        let mut r = LapRecorder::new();
        r.on_lap_data(1, 0.0);
        assert_eq!(r.on_lap_data(2, 0.0), None);
        assert_eq!(r.finish(), None);
    }

    #[test]
    fn lap_number_going_backwards_does_not_finish_a_lap() {
        let mut r = LapRecorder::new();
        r.on_lap_data(3, 0.0);
        r.on_telemetry(&telem(100, 8000));
        assert_eq!(r.on_lap_data(1, 0.0), None); // e.g. session restart
        assert_eq!(r.current_lap(), 1);
        assert_eq!(r.sample_count(), 1);
    }

    #[test]
    fn csv_matches_the_js_format() {
        let lap = Lap {
            number: 7,
            samples: vec![
                Sample {
                    distance: 123.44,
                    speed: 250,
                    throttle: 0.5,
                    brake: 0.0,
                    steer: -0.1,
                    gear: 5,
                    rpm: 11000,
                },
                Sample {
                    distance: 130.0,
                    speed: 252,
                    throttle: 1.0,
                    brake: 0.0,
                    steer: 0.0,
                    gear: 6,
                    rpm: 11500,
                },
            ],
        };
        assert_eq!(
            lap.to_csv(),
            "distance,speed,throttle,brake,steer,gear,rpm\n\
             123.4,250,0.500,0.000,-0.100,5,11000\n\
             130.0,252,1.000,0.000,0.000,6,11500"
        );
    }

    #[test]
    fn file_name_is_zero_padded() {
        let lap = Lap { number: 7, samples: vec![] };
        assert_eq!(lap.file_name("2026-11-29T15-46-00"), "2026-11-29T15-46-00_lap_07.csv");
        let lap = Lap { number: 12, samples: vec![] };
        assert_eq!(lap.file_name("x"), "x_lap_12.csv");
    }
}

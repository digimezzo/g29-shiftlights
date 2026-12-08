//! Lists the lap CSV files in the laps folder (for the "recent laps" list).
//! File names look like `2026-12-02T07-10-33_lap_04.csv` (see [`crate::laps::Lap::file_name`]).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LapFile {
    pub path: PathBuf,
    /// UTC time the lap was saved, e.g. `2026-12-02 07:10:33`.
    pub timestamp: String,
    pub lap_number: u32,
    /// Number of data rows (the header isn't counted).
    pub samples: usize,
}

/// Splits `<timestamp>_lap_<NN>.csv` into (`"2026-12-02 07:10:33"`, `NN`).
/// Anything else (other files in the folder) gives `None`.
pub fn parse_name(file_name: &str) -> Option<(String, u32)> {
    let stem = file_name.strip_suffix(".csv")?;
    let (ts, number) = stem.rsplit_once("_lap_")?;
    let lap_number: u32 = number.parse().ok()?;

    // YYYY-MM-DDTHH-MM-SS
    let b = ts.as_bytes();
    let shape_ok = b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 | 13 | 16 => *c == b'-',
            10 => *c == b'T',
            _ => c.is_ascii_digit(),
        });
    if !shape_ok {
        return None;
    }
    let display = format!("{} {}", &ts[..10], ts[11..].replace('-', ":"));
    Some((display, lap_number))
}

/// The newest `limit` laps in `dir`, newest first. A missing folder is an empty list.
pub fn list_laps(dir: &Path, limit: usize) -> io::Result<Vec<LapFile>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };

    let mut found: Vec<(String, u32, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (timestamp, lap_number) = parse_name(&name)?;
            Some((timestamp, lap_number, e.path()))
        })
        .collect();

    // The timestamp sorts chronologically as text; the lap number breaks ties.
    found.sort_by(|a, b| (&b.0, b.1).cmp(&(&a.0, a.1)));
    found.truncate(limit);

    Ok(found
        .into_iter()
        .map(|(timestamp, lap_number, path)| LapFile {
            samples: count_samples(&path),
            path,
            timestamp,
            lap_number,
        })
        .collect())
}

/// Data rows in a lap CSV (non-empty lines minus the header). 0 if it can't be read.
fn count_samples(path: &Path) -> usize {
    fs::read(path)
        .map(|bytes| {
            bytes
                .split(|&b| b == b'\n')
                .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
                .count()
                .saturating_sub(1)
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("g29-lapfiles-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, rows: usize) {
        let mut text = String::from("distance,speed,throttle,brake,steer,gear,rpm");
        for i in 0..rows {
            text.push_str(&format!("\n{i}.0,200,1.000,0.000,0.000,5,11000"));
        }
        fs::write(dir.join(name), text).unwrap();
    }

    #[test]
    fn parses_good_names() {
        assert_eq!(
            parse_name("2026-12-02T07-10-33_lap_04.csv"),
            Some(("2026-12-02 07:10:33".to_string(), 4))
        );
        assert_eq!(parse_name("2026-12-02T07-10-33_lap_123.csv").unwrap().1, 123);
    }

    #[test]
    fn rejects_other_names() {
        for name in [
            "notes.txt",
            "lap_01.csv",
            "2026-12-02T07-10-33_lap_01.txt",
            "2026-12-02T07-10-33_lap_x.csv",
            "2026-12-02 07-10-33_lap_01.csv",
            "26-12-02T07-10-33_lap_01.csv",
            "2026-12-02T07-10-3a_lap_01.csv",
            "",
        ] {
            assert_eq!(parse_name(name), None, "{name:?}");
        }
    }

    #[test]
    fn lists_newest_first_with_sample_counts_and_ignores_other_files() {
        let dir = tmp("list");
        write(&dir, "2026-12-01T20-00-00_lap_01.csv", 3);
        write(&dir, "2026-12-02T07-10-33_lap_02.csv", 5);
        write(&dir, "2026-12-02T07-10-33_lap_10.csv", 1);
        write(&dir, "2026-12-02T07-10-33_lap_09.csv", 2);
        fs::write(dir.join("readme.txt"), "x").unwrap();

        let laps = list_laps(&dir, 10).unwrap();
        let order: Vec<_> = laps.iter().map(|l| (l.timestamp.as_str(), l.lap_number)).collect();
        assert_eq!(
            order,
            vec![
                ("2026-12-02 07:10:33", 10),
                ("2026-12-02 07:10:33", 9),
                ("2026-12-02 07:10:33", 2),
                ("2026-12-01 20:00:00", 1),
            ]
        );
        let samples: Vec<_> = laps.iter().map(|l| l.samples).collect();
        assert_eq!(samples, vec![1, 2, 5, 3]);
        assert_eq!(laps[0].path, dir.join("2026-12-02T07-10-33_lap_10.csv"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn limit_keeps_the_newest() {
        let dir = tmp("limit");
        for n in 1..=5 {
            write(&dir, &format!("2026-12-0{n}T00-00-00_lap_01.csv"), 1);
        }
        let laps = list_laps(&dir, 2).unwrap();
        let stamps: Vec<_> = laps.iter().map(|l| l.timestamp.as_str()).collect();
        assert_eq!(stamps, vec!["2026-12-05 00:00:00", "2026-12-04 00:00:00"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_folder_is_an_empty_list_and_header_only_files_have_no_samples() {
        assert_eq!(list_laps(&tmp("gone").join("nope"), 10).unwrap(), vec![]);

        let dir = tmp("empty");
        write(&dir, "2026-12-02T07-10-33_lap_01.csv", 0);
        assert_eq!(list_laps(&dir, 10).unwrap()[0].samples, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn counts_match_what_the_recorder_writes() {
        use crate::laps::{Lap, Sample};
        let sample = Sample {
            distance: 1.0,
            speed: 100,
            throttle: 0.5,
            brake: 0.0,
            steer: 0.0,
            gear: 3,
            rpm: 9000,
        };
        let lap = Lap { number: 3, samples: vec![sample; 7] };
        let dir = tmp("roundtrip");
        fs::write(dir.join(lap.file_name("2026-12-02T07-10-33")), lap.to_csv()).unwrap();
        let listed = list_laps(&dir, 10).unwrap();
        assert_eq!((listed[0].lap_number, listed[0].samples), (3, 7));
        let _ = fs::remove_dir_all(&dir);
    }
}

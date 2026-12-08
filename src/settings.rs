//! Saved settings: a tiny `key=value` file, so there is no dependency on a config crate.
//!
//! ```text
//! # g29-shiftlights settings
//! beep=true
//! record_laps=false
//! laps_dir=/home/me/Documents/f1-laps
//! ```
//!
//! Reading is forgiving: missing file, unknown keys, bad values and comments are all
//! ignored, so an old or hand-edited file never stops the app from starting.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::paths;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Settings {
    /// Play the shift beep.
    pub beep: bool,
    /// Record laps to CSV files.
    pub record_laps: bool,
    /// Where laps are saved; `None` = [`paths::default_laps_dir`].
    pub laps_dir: Option<PathBuf>,
}

impl Settings {
    /// Loads the file; a missing or unreadable file gives the defaults.
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    pub fn parse(text: &str) -> Self {
        Self::parse_with_home(text, env::var_os("HOME").map(PathBuf::from).as_deref())
    }

    pub fn parse_with_home(text: &str, home: Option<&Path>) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            match key {
                "beep" => {
                    if let Some(b) = parse_bool(value) {
                        settings.beep = b;
                    }
                }
                "record_laps" => {
                    if let Some(b) = parse_bool(value) {
                        settings.record_laps = b;
                    }
                }
                "laps_dir" => {
                    if !value.is_empty() {
                        settings.laps_dir = Some(expand_home(value, home));
                    }
                }
                _ => {}
            }
        }
        settings
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("# g29-shiftlights settings\n");
        out.push_str(&format!("beep={}\n", self.beep));
        out.push_str(&format!("record_laps={}\n", self.record_laps));
        if let Some(dir) = &self.laps_dir {
            out.push_str(&format!("laps_dir={}\n", dir.to_string_lossy()));
        }
        out
    }

    /// Writes the file, creating its folder. The file is replaced atomically, so a crash
    /// can't leave a half-written settings file behind.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let tmp = path.with_extension("conf.tmp");
        fs::write(&tmp, self.to_text())?;
        fs::rename(&tmp, path).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    pub fn laps_dir_or_default(&self) -> PathBuf {
        self.laps_dir.clone().unwrap_or_else(paths::default_laps_dir)
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// `~` and `~/rest` become the home directory (when it is known).
fn expand_home(value: &str, home: Option<&Path>) -> PathBuf {
    match (value, home) {
        ("~", Some(home)) => home.to_path_buf(),
        (v, Some(home)) if v.starts_with("~/") => home.join(&v[2..]),
        (v, _) => PathBuf::from(v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("g29-settings-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn defaults_are_everything_off() {
        let s = Settings::default();
        assert!(!s.beep && !s.record_laps);
        assert_eq!(s.laps_dir, None);
    }

    #[test]
    fn parses_values_comments_and_spacing() {
        let s = Settings::parse_with_home(
            "# comment\n\n  beep = true \nrecord_laps=YES\nlaps_dir = /data/laps\n",
            None,
        );
        assert!(s.beep);
        assert!(s.record_laps);
        assert_eq!(s.laps_dir, Some(PathBuf::from("/data/laps")));
    }

    #[test]
    fn bad_values_unknown_keys_and_junk_lines_are_ignored() {
        let s = Settings::parse_with_home(
            "beep=maybe\nfuture_option=1\nthis is not a setting\nrecord_laps=off\nlaps_dir=\n",
            None,
        );
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn value_may_contain_equals_signs() {
        let s = Settings::parse_with_home("laps_dir=/a=b/laps\n", None);
        assert_eq!(s.laps_dir, Some(PathBuf::from("/a=b/laps")));
    }

    #[test]
    fn tilde_is_expanded() {
        let home = Path::new("/home/u");
        let parse = |v: &str| Settings::parse_with_home(&format!("laps_dir={v}"), Some(home)).laps_dir;
        assert_eq!(parse("~/laps"), Some(PathBuf::from("/home/u/laps")));
        assert_eq!(parse("~"), Some(PathBuf::from("/home/u")));
        assert_eq!(parse("~other/laps"), Some(PathBuf::from("~other/laps")));
        assert_eq!(parse("/abs"), Some(PathBuf::from("/abs")));
        assert_eq!(
            Settings::parse_with_home("laps_dir=~/laps", None).laps_dir,
            Some(PathBuf::from("~/laps")),
            "without a home directory it is left alone"
        );
    }

    #[test]
    fn text_round_trips() {
        let s = Settings {
            beep: true,
            record_laps: false,
            laps_dir: Some(PathBuf::from("/some/where")),
        };
        assert_eq!(Settings::parse_with_home(&s.to_text(), None), s);

        let s = Settings { beep: false, record_laps: true, laps_dir: None };
        let text = s.to_text();
        assert!(!text.contains("laps_dir"));
        assert_eq!(Settings::parse_with_home(&text, None), s);
    }

    #[test]
    fn save_creates_folders_and_load_reads_it_back() {
        let dir = tmp("save");
        let path = dir.join("nested/settings.conf");
        let s = Settings { beep: true, record_laps: true, laps_dir: None };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        assert!(!path.with_extension("conf.tmp").exists(), "no temp file left behind");

        // Saving again replaces the file.
        let s2 = Settings { beep: false, ..s };
        s2.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_loads_the_defaults() {
        assert_eq!(Settings::load(&tmp("missing").join("nope.conf")), Settings::default());
    }

    #[test]
    fn laps_dir_falls_back_to_the_default() {
        let s = Settings::default();
        assert_eq!(s.laps_dir_or_default(), paths::default_laps_dir());
        let s = Settings { laps_dir: Some(PathBuf::from("/x")), ..Settings::default() };
        assert_eq!(s.laps_dir_or_default(), PathBuf::from("/x"));
    }
}

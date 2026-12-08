//! Where the app keeps its files, following the XDG base directory spec:
//!
//! * settings: `$XDG_CONFIG_HOME/g29-shiftlights/settings.conf` (default `~/.config/...`)
//! * laps:     `$XDG_DATA_HOME/g29-shiftlights/laps/`           (default `~/.local/share/...`)

use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

pub const APP_DIR: &str = "g29-shiftlights";

/// `xdg` (e.g. `$XDG_DATA_HOME`) if it is an absolute path, else `$HOME/<home_rel>`.
/// The spec says relative values must be ignored.
fn app_dir(xdg: Option<OsString>, home: Option<OsString>, home_rel: &str) -> Option<PathBuf> {
    let base = xdg
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            home.map(PathBuf::from)
                .filter(|h| h.is_absolute())
                .map(|h| h.join(home_rel))
        })?;
    Some(base.join(APP_DIR))
}

pub fn config_dir_from(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    app_dir(xdg, home, ".config")
}

pub fn data_dir_from(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    app_dir(xdg, home, ".local/share")
}

pub fn config_dir() -> Option<PathBuf> {
    config_dir_from(env::var_os("XDG_CONFIG_HOME"), env::var_os("HOME"))
}

pub fn data_dir() -> Option<PathBuf> {
    data_dir_from(env::var_os("XDG_DATA_HOME"), env::var_os("HOME"))
}

/// The settings file. Falls back to the current directory if there is no home directory.
pub fn settings_file() -> PathBuf {
    config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("settings.conf")
}

/// Where laps are saved unless the settings or `--laps-dir` say otherwise.
pub fn default_laps_dir() -> PathBuf {
    data_dir()
        .map(|d| d.join("laps"))
        .unwrap_or_else(|| PathBuf::from("laps"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> Option<OsString> {
        Some(OsString::from(s))
    }

    #[test]
    fn xdg_variable_wins() {
        assert_eq!(
            data_dir_from(os("/data"), os("/home/u")),
            Some(PathBuf::from("/data/g29-shiftlights"))
        );
        assert_eq!(
            config_dir_from(os("/cfg"), os("/home/u")),
            Some(PathBuf::from("/cfg/g29-shiftlights"))
        );
    }

    #[test]
    fn falls_back_to_home() {
        assert_eq!(
            data_dir_from(None, os("/home/u")),
            Some(PathBuf::from("/home/u/.local/share/g29-shiftlights"))
        );
        assert_eq!(
            config_dir_from(None, os("/home/u")),
            Some(PathBuf::from("/home/u/.config/g29-shiftlights"))
        );
    }

    #[test]
    fn relative_or_empty_xdg_values_are_ignored() {
        for bad in ["relative/dir", ""] {
            assert_eq!(
                data_dir_from(os(bad), os("/home/u")),
                Some(PathBuf::from("/home/u/.local/share/g29-shiftlights")),
                "xdg = {bad:?}"
            );
        }
    }

    #[test]
    fn nothing_without_a_usable_base() {
        assert_eq!(data_dir_from(None, None), None);
        assert_eq!(data_dir_from(None, os("relative")), None);
    }
}

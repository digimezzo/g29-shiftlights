//! Logitech G29 LED output through Linux `hidraw`, with no dependencies.
//!
//! Writing a report to `/dev/hidrawN` is exactly what the `hidapi` hidraw backend
//! does underneath, so this behaves like the JS `device.write([...])`.
//! The device is found by scanning `/sys/class/hidraw/*/device/uevent` for the
//! vendor/product id. [`Wheel`] can be created before the wheel is plugged in and
//! connects (and reconnects) when the engine asks it to.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::engine::LedSink;

pub const VENDOR_ID: u16 = 0x046d;
pub const PRODUCT_ID: u16 = 0xc24f;

const SYSFS_HIDRAW: &str = "/sys/class/hidraw";
const DEV_DIR: &str = "/dev";

/// The 7-byte output report that sets the rev LEDs (bit 0 = leftmost LED).
pub fn led_report(mask: u8) -> [u8; 7] {
    [0xf8, 0x12, mask, 0x00, 0x00, 0x00, 0x01]
}

/// Finds the `/dev/hidrawN` node for a vendor/product id, lowest N first.
/// `sysfs` and `dev` are parameters so this can be tested against a fake tree.
pub fn find_hidraw(
    sysfs: &Path,
    dev: &Path,
    vendor: u16,
    product: u16,
) -> io::Result<Option<PathBuf>> {
    let mut names: Vec<String> = match fs::read_dir(sysfs) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("hidraw"))
            .collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    names.sort_by_key(|n| n["hidraw".len()..].parse::<u32>().unwrap_or(u32::MAX));

    for name in names {
        let Ok(uevent) = fs::read_to_string(sysfs.join(&name).join("device/uevent")) else {
            continue;
        };
        if uevent_matches(&uevent, vendor, product) {
            return Ok(Some(dev.join(name)));
        }
    }
    Ok(None)
}

/// Looks for `HID_ID=<bus>:<vendor>:<product>` (hex) in a uevent file.
fn uevent_matches(uevent: &str, vendor: u16, product: u16) -> bool {
    uevent
        .lines()
        .filter_map(|l| l.strip_prefix("HID_ID="))
        .any(|id| {
            let mut parts = id.split(':');
            let _bus = parts.next();
            let v = parts.next().and_then(|s| u32::from_str_radix(s, 16).ok());
            let p = parts.next().and_then(|s| u32::from_str_radix(s, 16).ok());
            v == Some(u32::from(vendor)) && p == Some(u32::from(product))
        })
}

fn open_device(path: &Path) -> io::Result<File> {
    match OpenOptions::new().write(true).open(path) {
        Ok(file) => Ok(file),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "cannot open {}: permission denied (install the udev rule from README.md)",
                path.display()
            ),
        )),
        Err(e) => Err(e),
    }
}

/// A G29 that may or may not be plugged in right now.
pub struct Wheel {
    sysfs: PathBuf,
    dev: PathBuf,
    vendor: u16,
    product: u16,
    open: Option<(File, PathBuf)>,
}

impl Wheel {
    /// A disconnected handle for the G29 (046d:c24f). Nothing is opened until
    /// [`LedSink::try_connect`] is called (the engine does that).
    pub fn new() -> Self {
        Self::with_paths(SYSFS_HIDRAW, DEV_DIR, VENDOR_ID, PRODUCT_ID)
    }

    pub fn with_paths(
        sysfs: impl Into<PathBuf>,
        dev: impl Into<PathBuf>,
        vendor: u16,
        product: u16,
    ) -> Self {
        Self {
            sysfs: sysfs.into(),
            dev: dev.into(),
            vendor,
            product,
            open: None,
        }
    }

    /// The device node in use, while connected.
    pub fn path(&self) -> Option<&Path> {
        self.open.as_ref().map(|(_, p)| p.as_path())
    }
}

impl Default for Wheel {
    fn default() -> Self {
        Self::new()
    }
}

impl LedSink for Wheel {
    fn write_mask(&mut self, mask: u8) -> io::Result<()> {
        let Some((file, _)) = self.open.as_mut() else {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "wheel not connected"));
        };
        match file.write_all(&led_report(mask)) {
            Ok(()) => Ok(()),
            Err(e) => {
                // Unplugged or otherwise gone: drop the handle so we look for it again.
                self.open = None;
                Err(e)
            }
        }
    }

    fn is_connected(&self) -> bool {
        self.open.is_some()
    }

    fn try_connect(&mut self) -> io::Result<bool> {
        if self.open.is_some() {
            return Ok(true);
        }
        match find_hidraw(&self.sysfs, &self.dev, self.vendor, self.product)? {
            None => Ok(false),
            Some(path) => {
                let file = open_device(&path)?;
                self.open = Some((file, path));
                Ok(true)
            }
        }
    }

    fn describe(&self) -> String {
        self.path().map(|p| p.display().to_string()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_layout_matches_the_js_version() {
        assert_eq!(led_report(0x1f), [0xf8, 0x12, 0x1f, 0, 0, 0, 0x01]);
        assert_eq!(led_report(0), [0xf8, 0x12, 0x00, 0, 0, 0, 0x01]);
    }

    #[test]
    fn uevent_parsing() {
        let g29 = "DRIVER=hid-generic\nHID_ID=0003:0000046D:0000C24F\nHID_NAME=Logitech G29\n";
        assert!(uevent_matches(g29, 0x046d, 0xc24f));
        assert!(!uevent_matches(g29, 0x046d, 0xc294));
        assert!(!uevent_matches("HID_ID=0003:0000046D", 0x046d, 0xc24f));
        assert!(!uevent_matches("", 0x046d, 0xc24f));
    }

    fn tmp(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("g29-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    /// A fake /sys/class/hidraw with one entry per (name, HID_ID).
    fn fake_sysfs(tag: &str, devices: &[(&str, &str)]) -> PathBuf {
        let root = tmp(tag);
        for (name, hid_id) in devices {
            let dir = root.join(name).join("device");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("uevent"), format!("HID_ID={hid_id}\n")).unwrap();
        }
        root
    }

    const G29_ID: &str = "0003:0000046D:0000C24F";

    #[test]
    fn finds_the_wheel_among_other_devices_lowest_number_first() {
        let root = fake_sysfs(
            "find",
            &[
                ("hidraw0", "0003:00001234:00005678"),
                ("hidraw10", G29_ID),
                ("hidraw2", G29_ID),
            ],
        );
        let found = find_hidraw(&root, Path::new("/dev"), 0x046d, 0xc24f).unwrap();
        assert_eq!(found, Some(PathBuf::from("/dev/hidraw2")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn returns_none_when_not_present() {
        let root = fake_sysfs("none", &[("hidraw0", "0003:00001234:00005678")]);
        assert_eq!(find_hidraw(&root, Path::new("/dev"), 0x046d, 0xc24f).unwrap(), None);
        let _ = fs::remove_dir_all(&root);

        let missing = std::env::temp_dir().join("g29-test-definitely-missing");
        assert_eq!(find_hidraw(&missing, Path::new("/dev"), 0x046d, 0xc24f).unwrap(), None);
    }

    #[test]
    fn connects_later_and_writes_reports() {
        let sysfs = fake_sysfs("conn-sys", &[("hidraw3", G29_ID)]);
        let dev = tmp("conn-dev");
        fs::write(dev.join("hidraw3"), b"").unwrap();

        let mut wheel = Wheel::with_paths(&sysfs, &dev, 0x046d, 0xc24f);
        assert!(!wheel.is_connected());
        assert_eq!(wheel.write_mask(1).unwrap_err().kind(), io::ErrorKind::NotConnected);

        assert!(wheel.try_connect().unwrap());
        assert!(wheel.is_connected());
        assert_eq!(wheel.describe(), dev.join("hidraw3").display().to_string());

        wheel.write_mask(0x1f).unwrap();
        wheel.write_mask(0x00).unwrap();
        let mut expected = led_report(0x1f).to_vec();
        expected.extend_from_slice(&led_report(0x00));
        assert_eq!(fs::read(dev.join("hidraw3")).unwrap(), expected);

        let _ = fs::remove_dir_all(&sysfs);
        let _ = fs::remove_dir_all(&dev);
    }

    #[test]
    fn missing_wheel_is_not_an_error_just_not_connected() {
        let sysfs = fake_sysfs("miss-sys", &[("hidraw0", "0003:00001234:00005678")]);
        let dev = tmp("miss-dev");
        let mut wheel = Wheel::with_paths(&sysfs, &dev, 0x046d, 0xc24f);
        assert!(!wheel.try_connect().unwrap());
        assert!(!wheel.is_connected());
        let _ = fs::remove_dir_all(&sysfs);
        let _ = fs::remove_dir_all(&dev);
    }

    #[test]
    fn a_failing_write_disconnects_so_it_gets_looked_up_again() {
        use std::os::unix::fs::symlink;

        let sysfs = fake_sysfs("full-sys", &[("hidraw0", G29_ID)]);
        let dev = tmp("full-dev");
        // /dev/full accepts open() but every write fails, like a vanished device.
        symlink("/dev/full", dev.join("hidraw0")).unwrap();

        let mut wheel = Wheel::with_paths(&sysfs, &dev, 0x046d, 0xc24f);
        assert!(wheel.try_connect().unwrap());
        assert!(wheel.write_mask(0x01).is_err());
        assert!(!wheel.is_connected());
        assert_eq!(wheel.write_mask(0x01).unwrap_err().kind(), io::ErrorKind::NotConnected);
        assert!(wheel.try_connect().unwrap(), "can reconnect");

        let _ = fs::remove_dir_all(&sysfs);
        let _ = fs::remove_dir_all(&dev);
    }
}

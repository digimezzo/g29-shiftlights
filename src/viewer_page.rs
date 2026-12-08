//! Builds a copy of the lap viewer with chosen laps already loaded, so the window can
//! open them in the browser with one click.
//!
//! A web page can't read files from disk by path, so the CSV text is written into the page
//! itself (as `window.PRELOADED_LAPS`), and the path of the local Chart.js file is passed
//! as `window.CHARTJS_SRC`. `viewer/viewer.html` is compiled into the program, so this works
//! wherever the binary is placed. Only Chart.js has to be found on disk.

use std::env;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::paths;

/// The standalone viewer page (also usable on its own by dropping CSV files on it).
pub const VIEWER_HTML: &str = include_str!("../viewer/viewer.html");

const CHARTJS_REL: &str = "vendor/chart.umd.min.js";

/// A string literal that is safe inside a `<script>` block: quotes, backslashes and control
/// characters are escaped, and `<` is written as `\u003c` so the data can never contain a
/// closing `</script>` tag.
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `file:///...` URL for an absolute path (everything except unreserved characters and `/`
/// is percent-encoded).
pub fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                url.push(b as char)
            }
            _ => url.push_str(&format!("%{b:02X}")),
        }
    }
    url
}

/// Puts the data in front of the viewer's own script. `laps` is (name, CSV text) pairs.
pub fn render(html: &str, chartjs_url: &str, laps: &[(String, String)]) -> io::Result<String> {
    let pos = html.find("<script>").ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "viewer page has no <script> block")
    })?;

    let mut data = String::from("<script>\nwindow.CHARTJS_SRC = ");
    data.push_str(&json_string(chartjs_url));
    data.push_str(";\nwindow.PRELOADED_LAPS = [");
    for (i, (name, csv)) in laps.iter().enumerate() {
        if i > 0 {
            data.push(',');
        }
        data.push_str(&format!(
            "{{\"name\":{},\"csv\":{}}}",
            json_string(name),
            json_string(csv)
        ));
    }
    data.push_str("];\n    </script>\n    ");

    let mut out = String::with_capacity(html.len() + data.len());
    out.push_str(&html[..pos]);
    out.push_str(&data);
    out.push_str(&html[pos..]);
    Ok(out)
}

/// Places where Chart.js may be, most specific first. All arguments are optional so this can
/// be tested without touching the real environment.
///
/// * `viewer_dir`: the `G29_VIEWER_DIR` environment variable (a folder containing `vendor/`)
/// * `data_dir`: the app's data folder (`~/.local/share/g29-shiftlights`)
/// * `exe_dir`: the folder of the running program, to find the project's `viewer/` when
///   running from a build folder (`target/release` or `gui/target/release`)
/// * `cwd`: the current folder
pub fn chartjs_candidates(
    viewer_dir: Option<&Path>,
    data_dir: Option<&Path>,
    exe_dir: Option<&Path>,
    cwd: Option<&Path>,
) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Some(dir) = viewer_dir {
        found.push(dir.join(CHARTJS_REL));
    }
    if let Some(dir) = data_dir {
        found.push(dir.join(CHARTJS_REL));
    }
    if let Some(dir) = exe_dir {
        found.push(dir.join("viewer").join(CHARTJS_REL));
        found.push(dir.join("../../viewer").join(CHARTJS_REL));
        found.push(dir.join("../../../viewer").join(CHARTJS_REL));
    }
    if let Some(dir) = cwd {
        found.push(dir.join("viewer").join(CHARTJS_REL));
        found.push(dir.join(CHARTJS_REL));
    }
    found
}

/// The first existing Chart.js file, as an absolute path.
pub fn locate_chartjs() -> Option<PathBuf> {
    let viewer_dir = env::var_os("G29_VIEWER_DIR").map(PathBuf::from);
    let exe_dir = env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let cwd = env::current_dir().ok();

    chartjs_candidates(
        viewer_dir.as_deref(),
        paths::data_dir().as_deref(),
        exe_dir.as_deref(),
        cwd.as_deref(),
    )
    .into_iter()
    .find_map(|p| fs::canonicalize(p).ok().filter(|p| p.is_file()))
}

/// Writes the viewer page with the given lap files loaded and returns its path
/// (`<data dir>/viewer-page.html`, overwritten each time). Open it in a browser.
pub fn write_viewer_page(lap_files: &[PathBuf]) -> io::Result<PathBuf> {
    write_viewer_page_in(lap_files, locate_chartjs(), paths::data_dir())
}

/// [`write_viewer_page`] with the Chart.js file and output folder given explicitly.
pub fn write_viewer_page_in(
    lap_files: &[PathBuf],
    chartjs: Option<PathBuf>,
    data_dir: Option<PathBuf>,
) -> io::Result<PathBuf> {
    let chartjs = chartjs.ok_or_else(|| {
        let hint = data_dir
            .as_ref()
            .map(|d| d.join("vendor").display().to_string())
            .unwrap_or_else(|| "~/.local/share/g29-shiftlights/vendor".to_string());
        io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "Chart.js not found. Run viewer/get-chartjs.sh and copy the vendor folder to {hint}"
            ),
        )
    })?;

    let mut laps = Vec::new();
    for path in lap_files {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "lap".to_string());
        laps.push((name, fs::read_to_string(path)?));
    }

    let page = render(VIEWER_HTML, &file_url(&chartjs), &laps)?;

    let dir = data_dir.unwrap_or_else(env::temp_dir);
    fs::create_dir_all(&dir)?;
    let out = dir.join("viewer-page.html");
    fs::write(&out, page)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_string("plain"), "\"plain\"");
        assert_eq!(json_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(json_string("l1\nl2\r\n\t"), "\"l1\\nl2\\r\\n\\t\"");
        assert_eq!(json_string("\u{1}"), "\"\\u0001\"");
        assert_eq!(json_string("é€"), "\"é€\"");
    }

    #[test]
    fn data_can_never_close_the_script_tag() {
        let s = json_string("</script><script>alert(1)</script><!--");
        assert!(!s.contains('<'), "{s}");
        assert!(s.contains("\\u003c/script>"));
    }

    #[test]
    fn file_urls_are_percent_encoded() {
        assert_eq!(
            file_url(Path::new("/home/a b/é#x.js")),
            "file:///home/a%20b/%C3%A9%23x.js"
        );
        assert_eq!(file_url(Path::new("/p/chart.umd.min.js")), "file:///p/chart.umd.min.js");
    }

    #[test]
    fn render_puts_the_data_before_the_viewer_script() {
        let html = "<html><body><p>x</p><script>main();</script></body></html>";
        let laps = vec![
            ("lap a".to_string(), "h\n1,2".to_string()),
            ("lap\"b".to_string(), "h\n3,4".to_string()),
        ];
        let page = render(html, "file:///c.js", &laps).unwrap();

        let data_at = page.find("window.PRELOADED_LAPS").unwrap();
        let main_at = page.find("main();").unwrap();
        assert!(data_at < main_at);
        assert!(page.contains("window.CHARTJS_SRC = \"file:///c.js\";"));
        assert!(page.contains("{\"name\":\"lap a\",\"csv\":\"h\\n1,2\"},{\"name\":\"lap\\\"b\",\"csv\":\"h\\n3,4\"}"));
        assert!(page.starts_with("<html><body><p>x</p><script>"));
        assert!(page.ends_with("main();</script></body></html>"));
    }

    #[test]
    fn render_with_no_laps_gives_an_empty_list() {
        let page = render("<script>x</script>", "file:///c.js", &[]).unwrap();
        assert!(page.contains("window.PRELOADED_LAPS = [];"));
    }

    #[test]
    fn render_rejects_a_page_without_a_script() {
        assert!(render("<html></html>", "file:///c.js", &[]).is_err());
    }

    #[test]
    fn the_embedded_viewer_is_the_real_one() {
        assert!(VIEWER_HTML.contains("PRELOADED_LAPS"));
        assert!(VIEWER_HTML.contains("CHARTJS_SRC"));
        assert_eq!(VIEWER_HTML.matches("<script>").count(), 1);
    }

    #[test]
    fn chartjs_candidates_are_in_priority_order() {
        let c = chartjs_candidates(
            Some(Path::new("/v")),
            Some(Path::new("/d")),
            Some(Path::new("/bin")),
            Some(Path::new("/w")),
        );
        let c: Vec<_> = c.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        assert_eq!(c[0], "/v/vendor/chart.umd.min.js");
        assert_eq!(c[1], "/d/vendor/chart.umd.min.js");
        assert_eq!(c[2], "/bin/viewer/vendor/chart.umd.min.js");
        assert!(c.contains(&"/bin/../../viewer/vendor/chart.umd.min.js".to_string()));
        assert!(c.contains(&"/bin/../../../viewer/vendor/chart.umd.min.js".to_string()));
        assert_eq!(c.last().unwrap(), "/w/vendor/chart.umd.min.js");
        assert!(chartjs_candidates(None, None, None, None).is_empty());
    }

    fn tmp(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("g29-viewerpage-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_a_page_with_the_laps_and_the_chartjs_url() {
        let root = tmp("ok");
        let chartjs = root.join("my vendor/chart.umd.min.js");
        fs::create_dir_all(chartjs.parent().unwrap()).unwrap();
        fs::write(&chartjs, "/* fake chart.js */").unwrap();
        let lap = root.join("2026-12-02T07-10-33_lap_01.csv");
        fs::write(&lap, "distance,speed\n1.0,200").unwrap();

        let data = root.join("data");
        let page =
            write_viewer_page_in(&[lap.clone()], Some(chartjs.clone()), Some(data.clone())).unwrap();

        assert_eq!(page, data.join("viewer-page.html"));
        let text = fs::read_to_string(&page).unwrap();
        assert!(text.contains("\"name\":\"2026-12-02T07-10-33_lap_01\""));
        assert!(text.contains("distance,speed\\n1.0,200"));
        assert!(text.contains(&file_url(&chartjs)));
        assert!(text.contains("my%20vendor"), "spaces in the path are encoded");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_chartjs_gives_a_helpful_error() {
        let err = write_viewer_page_in(&[], None, Some(PathBuf::from("/d"))).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        let message = err.to_string();
        assert!(message.contains("get-chartjs.sh"), "{message}");
        assert!(message.contains("/d/vendor"), "{message}");
    }

    #[test]
    fn an_unreadable_lap_file_is_an_error() {
        let root = tmp("bad");
        let chartjs = root.join("chart.umd.min.js");
        fs::write(&chartjs, "x").unwrap();
        let missing = root.join("gone.csv");
        assert!(write_viewer_page_in(&[missing], Some(chartjs), Some(root.join("d"))).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn locate_chartjs_finds_a_file_through_the_candidate_list() {
        let root = tmp("locate");
        let file = root.join("viewer/vendor/chart.umd.min.js");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "x").unwrap();
        // Same lookup as locate_chartjs, with the folders given explicitly.
        let found = chartjs_candidates(None, None, None, Some(&root))
            .into_iter()
            .find_map(|p| fs::canonicalize(p).ok().filter(|p| p.is_file()));
        assert_eq!(found, Some(fs::canonicalize(&file).unwrap()));
        let _ = fs::remove_dir_all(&root);
    }
}

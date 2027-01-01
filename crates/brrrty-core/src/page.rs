//! A discovered template file: its slug, date, data, and body.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use brrrty_js::Value;
use chrono::{DateTime, NaiveDate, Utc};
use regex::Regex;

use crate::frontmatter::Data;
use crate::options::{CustomExtension, first_extension};
use crate::problem::{Problem, codes};

/// A template file with its front matter parsed.
#[derive(Debug, Clone)]
pub struct Page {
    /// Path relative to the input folder.
    pub input_path: PathBuf,
    pub file_slug: String,
    pub date: DateTime<Utc>,
    pub data: Data,
    pub body: String,
}

// JavaScript's `\d` is ASCII-only; Rust's is Unicode-aware, so spell the digits out.
static SLUG_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9]{4}-[0-9]{2}-[0-9]{2}-(.*)").expect("valid regex"));
static PATH_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([0-9]{4}-[0-9]{2}-[0-9]{2})").expect("valid regex"));

/// The file name `name` without its template extension, as 11ty's `removeTemplateExtension`.
///
/// It takes and returns the real name, so a name that isn't valid UTF-8 can't turn into an
/// empty one: callers that need text convert the result (lossily) themselves. `custom` are the
/// config's `addExtension` entries, in the order added.
pub(crate) fn stem<'a>(name: &'a OsStr, custom: &[CustomExtension]) -> &'a OsStr {
    let text = name.to_string_lossy();
    let Some(ext) = template_extension(&text, custom) else {
        return name;
    };
    // `file_stem` takes off one dot's worth, and never leaves an empty name.
    (0..=ext.matches('.').count()).fold(name, |n, _| Path::new(n).file_stem().unwrap_or(n))
}

/// The template extension that comes off `name` (without its dot): the first in 11ty's table
/// that ends it ([`first_extension`]), and only in the table's own case, so `UP.MD` and
/// `c.11TY.js` stay whole (the engine is still found in any case). `webc`, which isn't in
/// `custom`, comes off too.
fn template_extension<'a>(name: &'a str, custom: &'a [CustomExtension]) -> Option<&'a str> {
    let custom = custom.iter().map(|c| c.name.as_str());
    first_extension(name, custom.chain(["webc"])).or_else(|| {
        // A file named just `.11ty.js` (nothing before the extension) loses `.js`.
        [".11ty.js", ".11ty.cjs", ".11ty.mjs"]
            .contains(&name)
            .then(|| name.rsplit('.').next())
            .flatten()
    })
}

/// `name` without `.11ty.js`, `.11ty.cjs` or `.11ty.mjs` (in any case),
/// when it ends with one.
pub(crate) fn without_js_extension(name: &str) -> Option<&str> {
    [".11ty.js", ".11ty.cjs", ".11ty.mjs"]
        .iter()
        .find_map(|ext| {
            let cut = name.len().checked_sub(ext.len())?;
            (cut > 0 && name.as_bytes()[cut..].eq_ignore_ascii_case(ext.as_bytes()))
                .then(|| &name[..cut])
        })
}

/// 11ty's date strip: the text after the first `YYYY-MM-DD-` anywhere in `name`.
fn strip_date(name: &str) -> &str {
    SLUG_DATE
        .captures(name)
        .and_then(|c| c.get(1))
        .map_or(name, |m| m.as_str())
}

/// The folders of `rel_to_input` that 11ty's `TemplateFileSlug` sees. It means to drop a leading
/// `./` with `replace(/^.\//, "")`, and the unescaped dot takes any one UTF-16 unit but a line
/// terminator, so a top folder with such a name goes too.
fn slug_dirs(rel_to_input: &Path) -> impl Iterator<Item = Cow<'_, str>> {
    let dropped = |name: &str| {
        let mut chars = name.chars();
        matches!((chars.next(), chars.next()), (Some(c), None)
            if c.len_utf16() == 1 && !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
    };
    rel_to_input
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .map(|c| c.as_os_str().to_string_lossy())
        .enumerate()
        .filter(move |(i, name)| *i > 0 || !dropped(name))
        .map(|(_, name)| name)
}

/// The slug of a file like 11ty: its stem with everything up to and including the first
/// `YYYY-MM-DD-` removed, or the parent folder name (same strip) for `index.*` files
/// (`""` at the input root, or in a folder [`slug_dirs`] drops).
pub fn file_slug(rel_to_input: &Path) -> String {
    file_slug_of(rel_to_input, &[], true)
}

/// [`file_slug`] under a config that added the extensions `custom`, by an 11ty that does or
/// doesn't `strip_folder_date`: before 2.0.0-canary.10 an `index.*` file's slug is its folder's
/// name as it is.
pub(crate) fn file_slug_of(
    rel_to_input: &Path,
    custom: &[CustomExtension],
    strip_folder_date: bool,
) -> String {
    let stem = stem(rel_to_input.file_name().unwrap_or_default(), custom).to_string_lossy();
    let stem = strip_date(&stem);
    if stem == "index" {
        return slug_dirs(rel_to_input)
            .last()
            .map_or_else(String::new, |n| {
                if strip_folder_date {
                    strip_date(&n).to_string()
                } else {
                    n.into_owned()
                }
            });
    }
    stem.to_string()
}

/// 11ty's `page.filePathStem`: the path from the input folder without its
/// extension, with the file name's date prefix removed as in [`file_slug`]
/// (but `index` kept).
pub fn file_path_stem(rel_to_input: &Path) -> String {
    file_path_stem_of(rel_to_input, &[])
}

/// [`file_path_stem`] under a config that added the extensions `custom`.
pub fn file_path_stem_of(rel_to_input: &Path, custom: &[CustomExtension]) -> String {
    let mut parts: Vec<String> = slug_dirs(rel_to_input).map(Cow::into_owned).collect();
    let stem = stem(rel_to_input.file_name().unwrap_or_default(), custom).to_string_lossy();
    parts.push(strip_date(&stem).to_string());
    format!("/{}", parts.join("/"))
}

fn midnight(date: NaiveDate) -> DateTime<Utc> {
    date.and_hms_opt(0, 0, 0)
        .expect("midnight is valid")
        .and_utc()
}

/// Whether an ISO date-time string names an offset (`Z`, `+HH`, `-HH:MM`...) after its time.
fn has_offset(text: &str) -> bool {
    text.split_once(['T', 't', ' '])
        .is_some_and(|(_, time)| time.contains(['Z', 'z', '+', '-']))
}

/// The instant whose wall-clock time in `zone` is `wall` read as UTC. A time the clocks skip takes
/// the offset from before the change, a time they repeat the first one.
fn wall_to_utc(wall: DateTime<Utc>, zone: &brrrty_js::tz::Zone) -> DateTime<Utc> {
    let ms = wall.timestamp_millis();
    let day = 86_400_000;
    let off = |t: i64| zone.offset_seconds(t as f64) * 1000;
    let (before, after) = (off(ms - day), off(ms + day));
    let valid = |o: i64| off(ms - o) == o;
    let offset = match (valid(before), valid(after)) {
        (true, true) => before.max(after),
        (false, true) => after,
        _ => before,
    };
    DateTime::from_timestamp_millis(ms - offset).unwrap_or(wall)
}

/// Parses RFC 3339 or YAML-style timestamps: `T` or space separator,
/// optional fractional seconds, optional zone (none means UTC).
fn parse_timestamp(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(d) = DateTime::parse_from_rfc3339(text) {
        return Some(d.with_timezone(&Utc));
    }
    let normalized = match text.as_bytes().get(10) {
        Some(b' ') => format!("{}T{}", &text[..10], text[11..].trim_start()),
        _ => text.to_string(),
    };
    // Allow a space before the zone: `10:00:00 +02:00`.
    let normalized = match normalized.rfind(" ") {
        Some(i) => format!("{}{}", &normalized[..i], &normalized[i + 1..]),
        None => normalized,
    };
    if let Ok(d) = DateTime::parse_from_rfc3339(&normalized) {
        return Some(d.with_timezone(&Utc));
    }
    // ISO 8601 basic offsets (`-0500`, `+02`), which luxon's `fromISO` accepts.
    if let Ok(d) = DateTime::parse_from_str(&normalized, "%Y-%m-%dT%H:%M:%S%.f%#z") {
        return Some(d.with_timezone(&Utc));
    }
    parse_short_iso(&normalized)
}

/// The ISO 8601 shapes luxon's `fromISO` reads that RFC 3339 does not:
/// `YYYY-MM-DDT` plus `HH`, `HH:MM`, `HHMM`, `HH:MM:SS` or `HHMMSS`, an
/// optional fraction of the last unit's second, and an optional zone (`Z`,
/// `+HH`, `+HH:MM`, `+HHMM`). No zone means UTC.
fn parse_short_iso(text: &str) -> Option<DateTime<Utc>> {
    let (date, time) = text.split_once('T')?;
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    let zone_at = time.find(['Z', '+', '-']).unwrap_or(time.len());
    let (clock, zone) = time.split_at(zone_at);
    let (clock, fraction) = match clock.split_once(['.', ',']) {
        Some((c, f)) => (c, Some(f)),
        None => (clock, None),
    };
    let digits: String = clock.chars().filter(|c| *c != ':').collect();
    if !digits.bytes().all(|b| b.is_ascii_digit()) || !matches!(digits.len(), 2 | 4 | 6) {
        return None;
    }
    let part = |i: usize| -> u32 {
        digits
            .get(i * 2..i * 2 + 2)
            .map_or(0, |d| d.parse().unwrap_or(0))
    };
    let mut nanos = 0u32;
    if let Some(f) = fraction {
        if f.is_empty() || f.len() > 9 || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        nanos = format!("{f:0<9}").parse().ok()?;
    }
    // luxon allows hour 24 only when every smaller unit is zero, and reads
    // it as midnight at the start of the next day. It floors the fraction to
    // whole milliseconds first, so `.0001` still counts as zero.
    let naive = if part(0) == 24 {
        if part(1) != 0 || part(2) != 0 || nanos / 1_000_000 != 0 {
            return None;
        }
        date.succ_opt()?.and_hms_opt(0, 0, 0)?
    } else {
        date.and_hms_nano_opt(part(0), part(1), part(2), nanos)?
    };
    let offset_secs: i64 = match zone {
        "" | "Z" => 0,
        z => {
            let sign = if z.starts_with('-') { -1 } else { 1 };
            let body: String = z[1..].chars().filter(|c| *c != ':').collect();
            if !body.bytes().all(|b| b.is_ascii_digit()) || !matches!(body.len(), 2 | 4) {
                return None;
            }
            let h: i64 = body[..2].parse().ok()?;
            let m: i64 = body.get(2..4).map_or(Some(0), |m| m.parse().ok())?;
            if h > 23 || m > 59 {
                return None;
            }
            sign * (h * 3600 + m * 60)
        }
    };
    Some(naive.and_utc() - chrono::Duration::seconds(offset_secs))
}

/// Which commit a `git` date keyword reads.
#[derive(Clone, Copy)]
pub enum GitDate {
    /// `git Last Modified`: the last commit that touched the file.
    LastModified,
    /// `git Created`: the commit that first added the file.
    Created,
}

/// The commit time of `file` as 11ty's `git log` helpers read it: whole
/// seconds, `None` when git is missing or the file is untracked.
pub fn git_date(file: &Path, which: GitDate) -> Option<SystemTime> {
    let name = file.file_name()?;
    let mut cmd = std::process::Command::new("git");
    cmd.current_dir(file.parent().filter(|p| !p.as_os_str().is_empty())?)
        .arg("log");
    if let GitDate::Created = which {
        cmd.args(["--diff-filter=A", "--follow"]);
    }
    let out = cmd
        .args(["-1", "--format=%at", "--"])
        .arg(name)
        .output()
        .ok()?;
    let secs: u64 = String::from_utf8(out.stdout).ok()?.trim().parse().ok()?;
    Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs))
}

/// 11ty's `fromISOtoDateUTC`: an ISO date or timestamp read as an instant. With
/// `setDateTimeZone`, a string with no offset is wall-clock time in that zone.
/// Every date taken from a string (front matter or file name) goes through here,
/// so none can skip the zone.
fn date_from_iso(text: &str, zone: Option<&brrrty_js::tz::Zone>) -> Option<DateTime<Utc>> {
    let in_zone = |d: DateTime<Utc>| match zone {
        Some(z) if !has_offset(text) => wall_to_utc(d, z),
        _ => d,
    };
    if let Ok(d) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Some(in_zone(midnight(d)));
    }
    parse_timestamp(text).map(in_zone)
}

/// Resolves a page's date as 11ty's `getMappedDate` does: a truthy `date` in
/// the data (a date, a timestamp, or one of the `Last Modified` / `Created`
/// keywords, in any case), then the first `YYYY-MM-DD` anywhere in the
/// project-root-relative `input_path`, then `created`. A falsy `date` (`null`,
/// `""`, `0`, `false`, `NaN`) counts as none. A date that is not a real date
/// is a `date-invalid` problem for this page (11ty aborts the whole build).
pub fn resolve_date(
    data: &Data,
    input_path: &Path,
    created: SystemTime,
    changed: SystemTime,
    zone: Option<&brrrty_js::tz::Zone>,
    git: &dyn Fn(GitDate) -> Option<SystemTime>,
) -> Result<DateTime<Utc>, Problem> {
    if let Some(value) = data.get("date").filter(|v| v.js_truthy()) {
        let invalid = || {
            Problem::error(
                codes::DATE_INVALID,
                format!("cannot parse date {}", value.to_js_string()),
            )
            .with_help("use YYYY-MM-DD or an RFC 3339 timestamp")
        };
        let text = match value {
            // An unquoted YAML timestamp is already an instant.
            Value::Date(d) => return d.time().map(|d| d.with_timezone(&Utc)).ok_or_else(invalid),
            // Luxon's ISO parse allows no space around the date, and the
            // keywords are exact: 11ty refuses ` 2020-01-01` and `Created `.
            Value::String(s) if s.trim() != s.as_ref() => return Err(invalid()),
            Value::String(s) => s.as_ref(),
            _ => return Err(invalid()),
        };
        // 11ty keywords, in any case. `Last Modified` is the file's change
        // time (`ctimeMs`), not its modification time. The `git` forms read
        // the file's commit history, and the current time when it has none (11ty's
        // `new Date()`).
        match text.to_lowercase().as_str() {
            "last modified" => return Ok(changed.into()),
            "created" => return Ok(created.into()),
            "git last modified" => {
                return Ok(git(GitDate::LastModified).map_or_else(Utc::now, DateTime::from));
            }
            "git created" => return Ok(git(GitDate::Created).map_or_else(Utc::now, DateTime::from)),
            _ => {}
        }
        return date_from_iso(text, zone).ok_or_else(invalid);
    }
    let joined = input_path
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    if let Some(m) = PATH_DATE.find(&joined) {
        return date_from_iso(m.as_str(), zone).ok_or_else(|| {
            Problem::error(
                codes::DATE_INVALID,
                format!("date `{}` in the file path is not a real date", m.as_str()),
            )
            .with_help("add a date: to the front matter, or rename the file")
        });
    }
    Ok(created.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fm_date(s: &str) -> Data {
        let mut m = Data::new();
        m.insert("date".into(), Value::String(s.into()));
        m
    }

    #[test]
    fn javascript_templates_lose_their_whole_extension() {
        assert_eq!(file_slug(Path::new("jobs/list.11ty.js")), "list");
        assert_eq!(file_slug(Path::new("a.11ty.cjs")), "a");
        assert_eq!(file_slug(Path::new("blog/index.11ty.mjs")), "blog");
        // Only in the extension's own case, as 11ty's `removeTemplateExtension`.
        assert_eq!(
            file_path_stem(Path::new("jobs/List.11TY.js")),
            "/jobs/List.11TY.js"
        );
        assert_eq!(file_slug(Path::new(".11ty.js")), ".11ty");
    }

    #[test]
    fn date_time_zone_applies_only_to_strings_without_an_offset() {
        let epoch = SystemTime::UNIX_EPOCH;
        let zone = brrrty_js::tz::Zone::named("America/Chicago");
        let get = |s: &str| {
            resolve_date(&fm_date(s), Path::new("x.md"), epoch, epoch, zone, &|_| {
                None
            })
            .unwrap()
            .to_rfc3339()
        };
        assert_eq!(get("2020-06-15"), "2020-06-15T05:00:00+00:00");
        assert_eq!(get("2020-01-15T10:00:00"), "2020-01-15T16:00:00+00:00");
        assert_eq!(get("2020-06-15T10:00:00Z"), "2020-06-15T10:00:00+00:00");
        assert_eq!(
            get("2020-06-15T10:00:00-02:00"),
            "2020-06-15T12:00:00+00:00"
        );
    }

    #[test]
    fn slugs() {
        assert_eq!(
            file_slug(Path::new("posts/2026/2026-11-08-hello-world.md")),
            "hello-world"
        );
        assert_eq!(file_slug(Path::new("sub/deep/index.html")), "deep");
        assert_eq!(file_slug(Path::new("index.md")), "");
        assert_eq!(file_slug(Path::new("about.md")), "about");
    }

    /// Probed: `/index`, `/posts/index`, `/posts/2026/first-post`.
    #[test]
    fn file_path_stems() {
        assert_eq!(file_path_stem(Path::new("index.liquid")), "/index");
        assert_eq!(
            file_path_stem(Path::new("posts/index.liquid")),
            "/posts/index"
        );
        assert_eq!(
            file_path_stem(Path::new("posts/2026/2026-03-04-first-post.md")),
            "/posts/2026/first-post"
        );
    }

    #[test]
    fn date_precedence() {
        let epoch = SystemTime::UNIX_EPOCH;
        let fm = fm_date("2020-01-02");
        assert_eq!(
            resolve_date(
                &fm,
                Path::new("2026-11-08-x.md"),
                epoch,
                epoch,
                None,
                &|_| None
            )
            .unwrap()
            .to_rfc3339(),
            "2020-01-02T00:00:00+00:00"
        );
        assert_eq!(
            resolve_date(
                &Data::new(),
                Path::new("2026-11-08-x.md"),
                epoch,
                epoch,
                None,
                &|_| None
            )
            .unwrap()
            .to_rfc3339(),
            "2026-11-08T00:00:00+00:00"
        );
        assert_eq!(
            resolve_date(&Data::new(), Path::new("x.md"), epoch, epoch, None, &|_| {
                None
            })
            .unwrap()
            .timestamp(),
            0
        );
    }

    /// ISO 8601 basic offsets (`-0500`, `+02`) are valid for luxon's `fromISO`.
    #[test]
    fn iso_basic_offsets() {
        let epoch = SystemTime::UNIX_EPOCH;
        let got = |s: &str| {
            resolve_date(&fm_date(s), Path::new("x.md"), epoch, epoch, None, &|_| {
                None
            })
            .map(|d| d.to_rfc3339())
        };
        assert_eq!(
            got("2026-09-02T21:00:00-0500").unwrap(),
            "2026-09-03T02:00:00+00:00"
        );
        assert_eq!(
            got("2026-09-02T21:00:00.5+0200").unwrap(),
            "2026-09-02T19:00:00.500+00:00"
        );
        assert_eq!(
            got("2026-09-02T21:00:00+02").unwrap(),
            "2026-09-02T19:00:00+00:00"
        );
        assert_eq!(
            got("2026-09-02T21:00:00-0500x").unwrap_err().code,
            codes::DATE_INVALID
        );
    }

    #[test]
    fn rfc3339_and_invalid_dates() {
        let epoch = SystemTime::UNIX_EPOCH;
        let fm = fm_date("2020-01-02T03:04:05+02:00");
        assert_eq!(
            resolve_date(&fm, Path::new("x.md"), epoch, epoch, None, &|_| None)
                .unwrap()
                .to_rfc3339(),
            "2020-01-02T01:04:05+00:00"
        );
        let bad = fm_date("nope");
        assert_eq!(
            resolve_date(&bad, Path::new("x.md"), epoch, epoch, None, &|_| None)
                .unwrap_err()
                .code,
            codes::DATE_INVALID
        );
    }

    /// luxon's `fromISO` accepts hour-only and hour-minute times (and the
    /// basic, colon-less forms), always reading a zoneless time as UTC.
    #[test]
    fn short_iso_times() {
        let epoch = SystemTime::UNIX_EPOCH;
        for (input, want) in [
            ("1978-11-20T19", "1978-11-20T19:00:00+00:00"),
            ("1978-11-20T19:30", "1978-11-20T19:30:00+00:00"),
            ("1978-11-20T1930", "1978-11-20T19:30:00+00:00"),
            ("1978-11-20T193015", "1978-11-20T19:30:15+00:00"),
            ("1978-11-20T19:30:15.5", "1978-11-20T19:30:15.500+00:00"),
            ("1978-11-20T19Z", "1978-11-20T19:00:00+00:00"),
            ("1978-11-20T19:30+02:00", "1978-11-20T17:30:00+00:00"),
            ("1978-11-20T19+02", "1978-11-20T17:00:00+00:00"),
            ("1978-11-20 19:30", "1978-11-20T19:30:00+00:00"),
            // luxon reads hour 24 with nothing after it as the next midnight.
            ("1978-11-20T24", "1978-11-21T00:00:00+00:00"),
            ("1978-11-20T24:00", "1978-11-21T00:00:00+00:00"),
            ("1978-11-20T24:00:00", "1978-11-21T00:00:00+00:00"),
            ("1978-11-20T24:00:00.000", "1978-11-21T00:00:00+00:00"),
            ("1978-11-20T24:00:00.0001", "1978-11-21T00:00:00+00:00"),
            ("1978-11-20T24:00:00.000999", "1978-11-21T00:00:00+00:00"),
            ("1978-11-20T24+02", "1978-11-20T22:00:00+00:00"),
            ("1978-11-30T24", "1978-12-01T00:00:00+00:00"),
            ("1978-12-31T24:00:00Z", "1979-01-01T00:00:00+00:00"),
        ] {
            let fm = fm_date(input);
            let got = resolve_date(&fm, Path::new("x.md"), epoch, epoch, None, &|_| None)
                .unwrap_or_else(|e| panic!("{input}: {e:?}"));
            assert_eq!(got.to_rfc3339(), want, "{input}");
        }
        for bad in [
            "1978-11-20T25",
            "1978-11-20T19:60",
            "1978-11-20T",
            "1978-11-20T24:01",
            "1978-11-20T24:00:01",
            "1978-11-20T24:00:00.001",
            "1978-11-20T24:00:00.001Z",
            "1978-11-20T24:00:00.001+00:00",
        ] {
            let fm = fm_date(bad);
            assert!(resolve_date(&fm, Path::new("x.md"), epoch, epoch, None, &|_| None).is_err());
        }
    }

    /// Probed: 11ty skips a falsy `date` (`getMappedDate` tests
    /// `if (dateValue)`): the path date, else the file's creation time.
    #[test]
    fn falsy_dates_count_as_none() {
        let created = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
        let modified = SystemTime::UNIX_EPOCH;
        for v in [
            Value::Null,
            Value::String("".into()),
            Value::Number(0.0),
            Value::Number(f64::NAN),
            Value::Bool(false),
        ] {
            let mut d = Data::new();
            d.insert("date".into(), v.clone());
            let got = |p: &str| {
                resolve_date(&d, Path::new(p), created, modified, None, &|_| None)
                    .unwrap()
                    .to_rfc3339()
            };
            assert_eq!(got("2021-03-04/x.md"), "2021-03-04T00:00:00+00:00", "{v:?}");
            assert_eq!(got("x.md"), "1970-01-02T00:00:00+00:00", "{v:?}");
        }
        // A truthy non-date is still refused, as 11ty does.
        let mut d = Data::new();
        d.insert("date".into(), Value::Number(1_700_000_000_000.0));
        let err = resolve_date(
            &d,
            Path::new("2021-03-04/x.md"),
            created,
            modified,
            None,
            &|_| None,
        )
        .unwrap_err();
        assert_eq!(err.code, codes::DATE_INVALID);
    }

    /// Probed: the keywords match in any case, and nothing is trimmed (11ty
    /// refuses ` 2020-01-01` and `Last Modified `).
    #[test]
    fn keywords_match_in_any_case_and_untrimmed() {
        let created = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
        let modified = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(172_800);
        let got = |s: &str| {
            resolve_date(
                &fm_date(s),
                Path::new("x.md"),
                created,
                modified,
                None,
                &|_| None,
            )
        };
        assert_eq!(got("last modified").unwrap().timestamp(), 172_800);
        assert_eq!(got("CREATED").unwrap().timestamp(), 86_400);
        // Mixed case still reads git (here: nothing, so now).
        let now = Utc::now().timestamp();
        assert!((got("Git Created").unwrap().timestamp() - now).abs() < 60);
        for bad in [" 2020-01-01", "2020-01-01 ", "Last Modified "] {
            assert_eq!(got(bad).unwrap_err().code, codes::DATE_INVALID, "{bad:?}");
        }
    }

    #[test]
    fn slugs_match_11ty() {
        assert_eq!(file_slug(Path::new("posts/foo2024-03-04-bar.md")), "bar");
        assert_eq!(
            file_slug(Path::new("blog/2025-05-05-trip/index.md")),
            "trip"
        );
        assert_eq!(file_slug(Path::new("posts/2026-01-01-index.md")), "posts");
        assert_eq!(file_slug(Path::new("2026-01-01-index.md")), "");
        assert_eq!(file_slug(Path::new("2026-13-45-bad.md")), "bad");
        assert_eq!(
            file_slug(Path::new("posts/2026/2026-11-08-hello-world.md")),
            "hello-world"
        );
    }

    #[test]
    fn dates_from_anywhere_in_path() {
        let t = SystemTime::UNIX_EPOCH;
        let none = Data::new();
        let d = |p: &str| {
            resolve_date(&none, Path::new(p), t, t, None, &|_| None).map(|d| d.to_rfc3339())
        };
        assert_eq!(
            d("src/posts/2026-01-02/hello.md").unwrap(),
            "2026-01-02T00:00:00+00:00"
        );
        assert_eq!(
            d("src/posts/foo2024-03-04-bar.md").unwrap(),
            "2024-03-04T00:00:00+00:00"
        );
        assert_eq!(
            d("src/2020-01-01/b/2021-02-02-x.md").unwrap(),
            "2020-01-01T00:00:00+00:00"
        );
        assert_eq!(
            d("src/bad/2026-13-45-x/page.md").unwrap_err().code,
            codes::DATE_INVALID
        );
        assert_eq!(d("src/plain.md").unwrap(), "1970-01-01T00:00:00+00:00");
    }

    #[test]
    fn only_ascii_digits_make_a_date() {
        let t = SystemTime::UNIX_EPOCH;
        let none = Data::new();
        // Arabic-Indic and fullwidth digits are not `\d` in JavaScript.
        for p in [
            "posts/\u{662}\u{660}\u{662}\u{666}-\u{660}\u{661}-\u{660}\u{662}-hello.md",
            "posts/\u{ff12}\u{ff10}\u{ff12}\u{ff16}-\u{ff10}\u{ff11}-\u{ff10}\u{ff12}-hello.md",
        ] {
            let d = resolve_date(&none, Path::new(p), t, t, None, &|_| None).unwrap();
            assert_eq!(d.to_rfc3339(), "1970-01-01T00:00:00+00:00", "{p}");
            let stem = Path::new(p).file_stem().unwrap().to_str().unwrap();
            assert_eq!(file_slug(Path::new(p)), stem, "{p}");
        }
    }

    #[test]
    fn front_matter_date_beats_bad_path_date() {
        let t = SystemTime::UNIX_EPOCH;
        let fm = fm_date("2020-01-01");
        let d = resolve_date(
            &fm,
            Path::new("src/2026-13-45-x/page.md"),
            t,
            t,
            None,
            &|_| None,
        )
        .unwrap();
        assert_eq!(d.to_rfc3339(), "2020-01-01T00:00:00+00:00");
    }

    #[test]
    fn date_keywords_use_file_times() {
        let created = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000);
        let modified = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(2000);
        let secs = |kw: &str| {
            let fm = fm_date(kw);
            resolve_date(&fm, Path::new("x.md"), created, modified, None, &|_| None)
                .unwrap()
                .timestamp()
        };
        assert_eq!(secs("Last Modified"), 2000);
        assert_eq!(secs("Created"), 1000);
    }

    #[test]
    fn git_keywords_without_history_fall_back_to_now() {
        // 11ty returns `new Date()` when git has nothing for the file, not
        // the file's times.
        let t = SystemTime::UNIX_EPOCH;
        for kw in ["git Last Modified", "git Created"] {
            let fm = fm_date(kw);
            let d = resolve_date(&fm, Path::new("x.md"), t, t, None, &|_| None).unwrap();
            let age = (Utc::now() - d).num_seconds().abs();
            assert!(age < 60, "{kw}: {d}");
        }
    }

    #[test]
    fn timestamps_with_time() {
        let epoch = SystemTime::UNIX_EPOCH;
        let date = |s: &str| {
            let fm = fm_date(s);
            resolve_date(&fm, Path::new("x.md"), epoch, epoch, None, &|_| None)
                .unwrap()
                .to_rfc3339()
        };
        assert_eq!(date("2020-01-02 10:00:00"), "2020-01-02T10:00:00+00:00");
        assert_eq!(date("2020-01-02T10:00:00"), "2020-01-02T10:00:00+00:00");
        assert_eq!(
            date("2020-01-02 10:00:00.5"),
            "2020-01-02T10:00:00.500+00:00"
        );
        assert_eq!(
            date("2020-01-02 10:00:00 +02:00"),
            "2020-01-02T08:00:00+00:00"
        );
        assert_eq!(
            date("2020-01-02T10:00:00+02:00"),
            "2020-01-02T08:00:00+00:00"
        );
        assert_eq!(date("2020-01-02T10:00:00Z"), "2020-01-02T10:00:00+00:00");
    }
}

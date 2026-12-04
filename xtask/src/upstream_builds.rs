//! `cargo xtask upstream-import`, the 11ty half: turn the recorded builds of
//! 11ty's own test suite (`eleventy.json`) into `tests/fixtures/upstream-*`.
//! The artifact is data: every field is typed, unknown fields are refused,
//! and nothing in it is executed.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    #[allow(dead_code)]
    suite: String,
    version: String,
    builds: Vec<Build>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Build {
    input: String,
    files: BTreeMap<String, String>,
    options: serde_json::Map<String, serde_json::Value>,
    mode: String,
    #[serde(default)]
    output_dir: Option<String>,
    #[serde(default)]
    output: Option<BTreeMap<String, Option<String>>>,
    #[serde(default)]
    error: Option<serde_json::Value>,
    #[serde(default)]
    config_path: Option<String>,
    #[serde(default)]
    config_text: Option<serde_json::Value>,
    from: Option<String>,
}

/// What an import did, for the summary lines.
#[derive(Debug, Default)]
pub struct Imported {
    pub version: String,
    pub recorded: usize,
    pub imported: Vec<String>,
    /// Skipped builds, counted by reason.
    pub skipped: BTreeMap<&'static str, usize>,
}

/// A relative path with no `..`, root or prefix, as a `/`-joined string.
fn safe_rel(p: &str) -> Result<PathBuf, String> {
    let path = Path::new(p);
    if p.is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!("unsafe path in artifact: {p:?}"));
    }
    Ok(path.components().collect())
}

/// The output path relative to the output folder: 11ty's JSON mode names
/// pages `./<output folder>/<path>`.
fn strip_output(key: &str, output_dir: Option<&str>) -> Result<PathBuf, String> {
    let key = key.strip_prefix("./").unwrap_or(key);
    let dir = output_dir
        .filter(|d| !Path::new(d).is_absolute())
        .unwrap_or("_site");
    let dir = dir.strip_prefix("./").unwrap_or(dir).trim_end_matches('/');
    let rel = key
        .strip_prefix(&format!("{dir}/"))
        .ok_or_else(|| format!("output {key:?} is not under {dir:?}"))?;
    safe_rel(rel)
}

fn slug(input: &str) -> String {
    let s: String = input
        .trim_start_matches("test/")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    s.trim_matches('-').to_string()
}

pub fn run(artifact: &Path, root: &Path) -> Result<Option<Imported>, String> {
    let src = artifact.join("eleventy.json");
    let Ok(json) = std::fs::read_to_string(&src) else {
        return Ok(None);
    };
    let dest = root.join("tests/fixtures");
    let got = convert(&json, &dest)?;
    Ok(Some(got))
}

/// Write one fixture per usable build under `dest`.
fn convert(json: &str, dest: &Path) -> Result<Imported, String> {
    let art: Artifact = serde_json::from_str(json).map_err(|e| format!("eleventy.json: {e}"))?;
    let mut got = Imported {
        version: art.version,
        recorded: art.builds.len(),
        ..Imported::default()
    };
    // Fixtures from an earlier import go; anything else stays.
    if let Ok(entries) = std::fs::read_dir(dest) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("upstream-") && e.path().join("upstream.toml").is_file() {
                std::fs::remove_dir_all(e.path()).map_err(|e| e.to_string())?;
            }
        }
    }
    for b in art.builds {
        let reason = if b.error.is_some() {
            Some("build-error")
        } else if b.config_path.is_some() || b.config_text.is_some() {
            // A config file is JavaScript from the suite: not run here.
            Some("config-file")
        } else if b.output.as_ref().is_none_or(|o| o.is_empty()) {
            Some("no-output")
        } else if b
            .output
            .as_ref()
            .is_some_and(|o| o.values().any(Option::is_none))
        {
            Some("binary-output")
        } else if b.mode != "json" && b.mode != "fs" {
            Some("mode")
        } else {
            None
        };
        if let Some(r) = reason {
            *got.skipped.entry(r).or_default() += 1;
            continue;
        }
        let name = format!("upstream-{}", slug(&b.input));
        let dir = dest.join(&name);
        if dir.exists() {
            *got.skipped.entry("same-input-folder").or_default() += 1;
            continue;
        }
        let input = safe_rel(&b.input)?;
        for (rel, text) in &b.files {
            let p = dir.join("site").join(&input).join(safe_rel(rel)?);
            write(&p, text)?;
        }
        for (key, text) in b.output.as_ref().into_iter().flatten() {
            let rel = strip_output(key, b.output_dir.as_deref())?;
            write(
                &dir.join("expected").join(rel),
                text.as_deref().unwrap_or(""),
            )?;
        }
        let mut meta = toml::Table::new();
        meta.insert("input".into(), input.to_string_lossy().into_owned().into());
        meta.insert("from".into(), b.from.unwrap_or_default().into());
        meta.insert("version".into(), got.version.clone().into());
        if !b.options.is_empty() {
            meta.insert(
                "options".into(),
                serde_json::to_string(&b.options).unwrap().into(),
            );
        }
        write(&dir.join("upstream.toml"), &toml::to_string(&meta).unwrap())?;
        got.imported.push(name);
    }
    Ok(got)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| format!("{path:?}: {e}"))?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ART: &str = r#"{"suite":"eleventy","version":"v9","builds":[
      {"input":"test/stubs-a","files":{"index.njk":"hi","_includes/l.njk":"x"},"options":{},"mode":"json",
       "output_dir":"./test/stubs-a/_site","output":{"./test/stubs-a/_site/index.html":"hi"},"from":"test/A.js:1"},
      {"input":"test/stubs-b","files":{"i.md":"x"},"options":{},"mode":"json","output_dir":null,
       "output":{"./_site/i/index.html":"<p>x</p>"},"from":"test/A.js:2"},
      {"input":"test/stubs-c","files":{},"options":{"configPath":"x.js"},"mode":"json","config_path":"x.js","config_text":"1","output":{"./_site/a":"b"},"from":null},
      {"input":"test/stubs-d","files":{},"options":{},"mode":"json","output":{},"from":null},
      {"input":"test/stubs-e","files":{},"options":{},"mode":"json","error":{"name":"E","message":"m"},"from":null}]}"#;

    #[test]
    fn writes_fixtures_and_counts_skips() {
        let d = tempfile::tempdir().unwrap();
        let got = convert(ART, d.path()).unwrap();
        assert_eq!(got.recorded, 5);
        assert_eq!(got.imported, ["upstream-stubs-a", "upstream-stubs-b"]);
        assert_eq!(
            got.skipped
                .iter()
                .map(|(k, v)| (*k, *v))
                .collect::<Vec<_>>(),
            [("build-error", 1), ("config-file", 1), ("no-output", 1)]
        );
        let a = d.path().join("upstream-stubs-a");
        assert_eq!(
            std::fs::read_to_string(a.join("site/test/stubs-a/_includes/l.njk")).unwrap(),
            "x"
        );
        assert_eq!(
            std::fs::read_to_string(a.join("expected/index.html")).unwrap(),
            "hi"
        );
        let b = d.path().join("upstream-stubs-b");
        assert_eq!(
            std::fs::read_to_string(b.join("expected/i/index.html")).unwrap(),
            "<p>x</p>"
        );
    }

    #[test]
    fn refuses_paths_that_leave_the_fixture_and_unknown_fields() {
        let d = tempfile::tempdir().unwrap();
        let bad = ART.replace("\"index.njk\"", "\"../../evil\"");
        assert!(convert(&bad, d.path()).unwrap_err().contains("unsafe path"));
        let extra = ART.replace("\"mode\":\"json\",\n", "\"mode\":\"json\",\"run\":1,\n");
        assert!(convert(&extra, d.path()).is_err());
    }
}

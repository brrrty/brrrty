//! Which version of `@11ty/eleventy-plugin-rss` a site installs.
//!
//! Brrrty's `rss` plugin is version 3's: version 2's `dateToRfc822` writes
//! the time zone another way. `brrrty init` records the version it saw on a
//! `// RSS plugin: 3.1.0` line; a build that uses the plugin refuses a site
//! that installs another major version, and warns (`config-stale`) when the
//! version changed since that line was written.

use std::path::Path;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use brrrty_core::{Problem, codes};

use crate::CONFIG_FILE;

/// The package.
pub const PACKAGE: &str = "@11ty/eleventy-plugin-rss";
/// How the line recording the version `brrrty init` saw starts.
pub const RSS_LINE: &str = "// RSS plugin: ";

/// The most read of a JSON file to find the version.
const MAX_READ: u64 = 16 << 20;

/// The major version a version or a plain range names: `3.1.0`, `^3.0.0`,
/// `~3`, `3.x`. `None` for anything wider (`>=2`, `*`, `^2 || ^3`, a tag).
pub fn major(v: &str) -> Option<u64> {
    let v = v.trim();
    let v = v.strip_prefix(['^', '~', '=', 'v']).unwrap_or(v);
    if v.contains([' ', '|', '<', '>', '*']) {
        return None;
    }
    let digits: String = v.chars().take_while(char::is_ascii_digit).collect();
    let rest = &v[digits.len()..];
    if digits.is_empty() || !(rest.is_empty() || rest.starts_with('.')) {
        return None;
    }
    digits.parse().ok()
}

/// The version in `text` (package-lock.json, the installed package.json,
/// or the site's package.json), in that order of trust.
pub fn from_files(
    lock: Option<&str>,
    installed: Option<&str>,
    package: Option<&str>,
) -> Option<String> {
    from_files_of(PACKAGE, lock, installed, package)
}

/// [`from_files`] for the package `name`.
pub fn from_files_of(
    name: &str,
    lock: Option<&str>,
    installed: Option<&str>,
    package: Option<&str>,
) -> Option<String> {
    let [locked] = locked(lock, &[Wanted::top(name)]);
    version_of(name, locked, installed, package)
}

fn json(text: Option<&str>) -> Option<serde_json::Value> {
    serde_json::from_str(text?.trim_start_matches('\u{feff}')).ok()
}

/// A package whose version package-lock.json is read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Wanted<'a> {
    name: &'a str,
    /// The package whose own copy of it is meant, not the one at the top of `node_modules`. It
    /// has to be wanted too.
    under: Option<&'a str>,
}

impl<'a> Wanted<'a> {
    fn top(name: &'a str) -> Self {
        Wanted { name, under: None }
    }

    /// Whether `folder`, a path in `node_modules`, is where this is.
    fn is_at(self, folder: &str) -> bool {
        let name = match self.under {
            None => Some(folder),
            Some(parent) => folder
                .strip_prefix(parent)
                .and_then(|rest| rest.strip_prefix("/node_modules/")),
        };
        name == Some(self.name)
    }
}

/// The versions package-lock.json (`text`) has for the packages `wanted`. It may be megabytes
/// long, and Node starts only once the config has run: what isn't wanted is skipped, not kept.
fn locked<const N: usize>(text: Option<&str>, wanted: &[Wanted; N]) -> [Option<String>; N] {
    let mut found = Locked {
        wanted,
        packages: vec![None; N],
        dependencies: vec![None; N],
    };
    let whole = text.is_some_and(|text| {
        let mut from = serde_json::Deserializer::from_str(text.trim_start_matches('\u{feff}'));
        let read = At::Top.of(&mut found).deserialize(&mut from);
        read.is_ok() && from.end().is_ok()
    });
    std::array::from_fn(|i| {
        let version = found.packages[i].take();
        version
            .or_else(|| found.dependencies[i].take())
            .filter(|_| whole)
    })
}

/// The versions found so far, by the place of the package in `wanted`.
struct Locked<'a> {
    wanted: &'a [Wanted<'a>],
    /// Of `packages`, which has the packages by their folders.
    packages: Vec<Option<String>>,
    /// Of `dependencies`, which has them by their names (before npm 7).
    dependencies: Vec<Option<String>>,
}

/// A place in package-lock.json that a version is at or in.
#[derive(Clone, Copy)]
enum At {
    Top,
    Packages,
    /// The site's, or those nested under the package `wanted` has there.
    Dependencies(Option<usize>),
    /// The package `wanted` has there, in `packages` (`true`) or `dependencies`.
    Package(bool, usize),
    Version(bool, usize),
}

impl At {
    fn of<'f, 'a>(self, found: &'f mut Locked<'a>) -> Reader<'f, 'a> {
        Reader { at: self, found }
    }

    /// What the value of `key` here is, if it leads to a package in `wanted`.
    fn within(self, key: &str, wanted: &[Wanted]) -> Option<At> {
        match self {
            At::Top if key == "packages" => Some(At::Packages),
            At::Top if key == "dependencies" => Some(At::Dependencies(None)),
            At::Packages => {
                let folder = key.strip_prefix("node_modules/")?;
                let i = wanted.iter().position(|w| w.is_at(folder))?;
                Some(At::Package(true, i))
            }
            At::Dependencies(parent) => {
                let under = parent.map(|i| wanted[i].name);
                let i = wanted
                    .iter()
                    .position(|w| w.name == key && w.under == under)?;
                Some(At::Package(false, i))
            }
            At::Package(false, i) if key == "dependencies" && wanted[i].under.is_none() => {
                Some(At::Dependencies(Some(i)))
            }
            At::Package(folders, i) if key == "version" => Some(At::Version(folders, i)),
            At::Top | At::Package(..) | At::Version(..) => None,
        }
    }
}

impl Locked<'_> {
    /// Of two values with one key the last counts: what the one before had is gone.
    fn forget(&mut self, at: At) {
        match at {
            At::Top => {}
            At::Packages => self.packages.fill(None),
            At::Dependencies(None) => self.dependencies.fill(None),
            At::Dependencies(Some(parent)) => self.forget_nested(parent),
            At::Package(false, i) => {
                self.dependencies[i] = None;
                self.forget_nested(i);
            }
            At::Package(true, i) => self.packages[i] = None,
            At::Version(folders, i) => *self.version(folders, i) = None,
        }
    }

    /// Forgets what `dependencies` has nested under the package at `parent`.
    fn forget_nested(&mut self, parent: usize) {
        let under = Some(self.wanted[parent].name);
        for (w, version) in self.wanted.iter().zip(&mut self.dependencies) {
            if w.under.is_some() && w.under == under {
                *version = None;
            }
        }
    }

    fn version(&mut self, folders: bool, i: usize) -> &mut Option<String> {
        if folders {
            &mut self.packages[i]
        } else {
            &mut self.dependencies[i]
        }
    }
}

/// Reads the value at `at`, whatever it is.
struct Reader<'f, 'a> {
    at: At,
    found: &'f mut Locked<'a>,
}

impl<'de> DeserializeSeed<'de> for Reader<'_, '_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Reader<'_, '_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a value")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            match self.at.within(&key, self.found.wanted) {
                Some(at) => {
                    self.found.forget(at);
                    map.next_value_seed(at.of(self.found))?;
                }
                None => drop(map.next_value::<IgnoredAny>()?),
            }
        }
        Ok(())
    }

    fn visit_str<E>(self, text: &str) -> Result<(), E> {
        if let At::Version(folders, i) = self.at {
            *self.found.version(folders, i) = Some(text.to_string());
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(())
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
}

/// [`from_files`] for the package `name`, whose version in package-lock.json is `locked`.
fn version_of(
    name: &str,
    locked: Option<String>,
    installed: Option<&str>,
    package: Option<&str>,
) -> Option<String> {
    if locked.is_some() {
        return locked;
    }
    manifest_version(installed).or_else(|| asked(name, package))
}

/// The version in an installed package's package.json.
fn manifest_version(text: Option<&str>) -> Option<String> {
    json(text)?["version"].as_str().map(str::to_string)
}

/// The version or range of `name` the site's package.json (`package`) asks for.
fn asked(name: &str, package: Option<&str>) -> Option<String> {
    let package = json(package)?;
    ["dependencies", "devDependencies"]
        .iter()
        .find_map(|d| package[d][name].as_str().map(str::to_string))
}

#[cfg(test)]
thread_local! {
    /// How often this thread read a package-lock.json.
    static LOCK_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn read(root: &Path, name: &str) -> Option<String> {
    use std::io::Read as _;
    #[cfg(test)]
    LOCK_READS.with(|n| n.set(n.get() + usize::from(name == "package-lock.json")));
    let path = root.join(name);
    if !std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(&path)
        .ok()?
        .take(MAX_READ)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// The version the site in `root` installs, as far as its files say.
pub fn installed(root: &Path) -> Option<String> {
    from_files(
        read(root, "package-lock.json").as_deref(),
        read(root, &manifest(PACKAGE)).as_deref(),
        read(root, "package.json").as_deref(),
    )
}

fn manifest(name: &str) -> String {
    format!("node_modules/{name}/package.json")
}

/// What decides how the syntax highlighting plugin highlights, as far as the site's files say.
pub(crate) struct Highlighter {
    /// The plugin's version, or its range in package.json.
    pub version: Option<String>,
    pub prism: Option<PluginPrism>,
    pub eleventy: Option<String>,
}

/// What is known of the Prism the plugin loads, which isn't always the site's own.
pub(crate) enum PluginPrism {
    /// The version the plugin finds from its own folder.
    Loads(String),
    /// Only package.json is there, with this version or range for the site's own Prism. The
    /// plugin gets that one if its own range takes it.
    SiteAsks(String),
}

/// The [`Highlighter`] of the site in `root`. It reads the lockfile once: parsing it may take
/// milliseconds.
pub(crate) fn installed_highlighter(root: &Path) -> Highlighter {
    use crate::highlight::PACKAGE as PLUGIN;
    const ELEVENTY: &str = "@11ty/eleventy";
    const PRISM: &str = "prismjs";
    let nested = Wanted {
        name: PRISM,
        under: Some(PLUGIN),
    };
    let wanted = [
        Wanted::top(PLUGIN),
        nested,
        Wanted::top(PRISM),
        Wanted::top(ELEVENTY),
    ];
    let lock = read(root, "package-lock.json");
    let [plugin, own, top, eleventy] = locked(lock.as_deref(), &wanted);
    let package = read(root, "package.json");
    let package = package.as_deref();
    let prism = own
        .or(top)
        // Without the plugin, the lockfile doesn't say what it loads.
        .filter(|_| plugin.is_some())
        .or_else(|| loaded_from(&root.join("node_modules").join(PLUGIN), PRISM))
        .map(PluginPrism::Loads)
        .or_else(|| asked(PRISM, package).map(PluginPrism::SiteAsks));
    let version = |name: &str, locked| {
        let installed = read(root, &manifest(name));
        version_of(name, locked, installed.as_deref(), package)
    };
    Highlighter {
        version: version(PLUGIN, plugin),
        prism,
        eleventy: version(ELEVENTY, eleventy),
    }
}

/// The version of `name` that a package in `folder` loads: Node looks in the `node_modules` of
/// its real folder and of each one above. pnpm links packages in from elsewhere.
fn loaded_from(folder: &Path, name: &str) -> Option<String> {
    let folder = std::fs::canonicalize(folder).ok()?;
    folder
        .ancestors()
        .filter(|dir| dir.file_name().is_none_or(|n| n != "node_modules"))
        .find_map(|dir| manifest_version(read(dir, &manifest(name)).as_deref()))
}

/// The version `brrrty init` recorded in the config `src`, and its line.
fn recorded(src: &str) -> Option<(usize, &str)> {
    src.lines().enumerate().find_map(|(i, l)| {
        let v = l.trim_end().strip_prefix(RSS_LINE)?.trim();
        (!v.is_empty()).then_some((i + 1, v))
    })
}

/// For a config that adds the `rss` plugin: an error when the site installs
/// a version other than 3, else a warning when the version changed since
/// `brrrty init` recorded it.
pub fn check(root: &Path, src: &str) -> Result<Option<Problem>, Problem> {
    let now = installed(root);
    if let Some(v) = &now
        && let Some(m) = major(v)
        && m != 3
    {
        return Err(Problem::error(
            codes::CONFIG_UNSUPPORTED,
            format!(
                "this site installs version {v} of {PACKAGE}, and Brrrty's `rss` plugin is version 3's"
            ),
        )
        .with_path(CONFIG_FILE)
        .with_help(
            "version 2's `dateToRfc822` writes the time zone another way (`CST` for `-0600`), so pages could differ from 11ty's. Update the plugin to version 3 and check your feeds, or build with 11ty",
        ));
    }
    let Some((line, was)) = recorded(src) else {
        return Ok(None);
    };
    if crate::eleventy_cli::left_11ty(root) || now.as_deref() == Some(was) {
        return Ok(None);
    }
    let shown = now.as_deref().unwrap_or("not found");
    Ok(Some(
        Problem::warning(
            codes::CONFIG_STALE,
            format!(
                "{PACKAGE} is {shown} now, and {CONFIG_FILE} was ported when it was {was}"
            ),
        )
        .with_path(CONFIG_FILE)
        .at(line, 1)
        .with_help(match &now {
            Some(v) => format!(
                "Check that the plugin's filters and feeds still give what they did, then set this line to `{RSS_LINE}{v}`."
            ),
            None => "Brrrty can't find which version the site installs now (package-lock.json, node_modules or package.json); check that it is version 3.".to_string(),
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn majors() {
        assert_eq!(major("3.1.0"), Some(3));
        assert_eq!(major("^3.0.0"), Some(3));
        assert_eq!(major("~2"), Some(2));
        assert_eq!(major("3.x"), Some(3));
        assert_eq!(major(">=2"), None);
        assert_eq!(major("^2 || ^3"), None);
        assert_eq!(major("latest"), None);
        assert_eq!(major("3beta"), None);
    }

    /// It may be megabytes long, and every build runs the config before it starts Node.
    #[test]
    fn the_lockfile_is_read_once_and_only_for_the_plugin_that_needs_it() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(
            t.path().join("package-lock.json"),
            format!(
                "{{\"packages\":{{\"node_modules/{}\":{{\"version\":\"5.0.2\"}}}}}}",
                crate::highlight::PACKAGE
            ),
        )
        .unwrap();
        let reads = |src: &str| {
            LOCK_READS.with(|n| n.set(0));
            let config = crate::evaluate(src, crate::Clock::System, t.path()).unwrap();
            let plugin = config.syntax_highlight.is_some();
            (plugin, LOCK_READS.with(std::cell::Cell::get))
        };
        assert_eq!(reads("config.set_js_config(\"node\");"), (false, 0));
        assert_eq!(reads("config.add_plugin(\"syntaxhighlight\");"), (true, 1));
    }

    /// Only the versions asked for are taken from it: the rest, megabytes of it, is skipped.
    #[test]
    fn the_rest_of_the_lockfile_is_skipped() {
        let lock = format!(
            r#"{{"lockfileVersion":3,"packages":{{"":{{"name":"site"}},"node_modules/other":{{"size":1e999}},"node_modules/{PACKAGE}":{{"requires":{{"version":"9.9.9"}},"version":"3.1.0"}}}}}}"#
        );
        assert_eq!(
            from_files(Some(&lock), None, None).as_deref(),
            Some("3.1.0")
        );
    }

    #[test]
    fn the_version_in_the_lockfile() {
        let version = |lock: &str| {
            let lock = lock.replace("PKG", PACKAGE);
            from_files(Some(&lock), Some(r#"{"version":"0.0.1"}"#), None).unwrap()
        };
        let none = "0.0.1";
        for (lock, expected) in [
            (
                "\u{feff}{\"packages\":{\"node_modules/PKG\":{\"version\":\"3.0.0\"}}}",
                "3.0.0",
            ),
            // Before npm 7.
            (r#"{"dependencies":{"PKG":{"version":"2.0.0"}}}"#, "2.0.0"),
            // Both, in either order: `packages` counts.
            (
                r#"{"dependencies":{"PKG":{"version":"2.0.0"}},"packages":{"node_modules/PKG":{"version":"3.0.0"}}}"#,
                "3.0.0",
            ),
            (
                r#"{"packages":{"node_modules/PKG":{"link":true}},"dependencies":{"PKG":{"version":"2.0.0"}}}"#,
                "2.0.0",
            ),
            // The last of two counts, as in `JSON.parse`.
            (
                r#"{"packages":{"node_modules/PKG":{"version":"1.0.0","version":"3.0.0"}}}"#,
                "3.0.0",
            ),
            (
                r#"{"packages":{"node_modules/PKG":{"version":"1.0.0"}},"packages":{}}"#,
                none,
            ),
            (
                r#"{"packages":{"node_modules/PKG":{"version":"1.0.0"},"node_modules/PKG":7}}"#,
                none,
            ),
            // One inside another package isn't the site's.
            (
                r#"{"packages":{"node_modules/a/node_modules/PKG":{"version":"1.0.0"},"PKG":{"version":"1.0.0"}}}"#,
                none,
            ),
            (
                r#"{"packages":["node_modules/PKG"],"dependencies":{"PKG":"1.0.0"}}"#,
                none,
            ),
            (r#"{"packages":{"node_modules/PKG":{"version":3}}}"#, none),
            (
                r#"{"packages":{"node_modules/PKG":{"version":null}}}"#,
                none,
            ),
            ("[]", none),
            // Not whole.
            (
                r#"{"packages":{"node_modules/PKG":{"version":"3.0.0"}}"#,
                none,
            ),
            (
                r#"{"packages":{"node_modules/PKG":{"version":"3.0.0"}}} x"#,
                none,
            ),
        ] {
            assert_eq!(version(lock), expected, "{lock}");
        }
    }

    #[test]
    fn a_nested_copy_in_the_lockfile() {
        let wanted = [
            Wanted::top("p"),
            Wanted {
                name: "q",
                under: Some("p"),
            },
            Wanted::top("q"),
        ];
        let some = |v: &str| (!v.is_empty()).then(|| v.to_string());
        for (lock, expected) in [
            (
                r#"{"packages":{"node_modules/p":{"version":"1","dependencies":{"q":"^9"}},"node_modules/p/node_modules/q":{"version":"2"},"node_modules/q":{"version":"3"},"node_modules/r/node_modules/q":{"version":"4"}}}"#,
                ["1", "2", "3"],
            ),
            (
                r#"{"dependencies":{"p":{"dependencies":{"q":{"version":"2"}},"version":"1"},"q":{"version":"3"},"r":{"dependencies":{"q":{"version":"4"}}}}}"#,
                ["1", "2", "3"],
            ),
            // The last of two counts, with what is nested in it.
            (
                r#"{"dependencies":{"p":{"version":"1","dependencies":{"q":{"version":"2"}}},"p":{"version":"5"},"q":{"version":"3"}}}"#,
                ["5", "", "3"],
            ),
            (
                r#"{"dependencies":{"p":{"version":"1","dependencies":{"q":{"version":"2"}},"dependencies":{}}}}"#,
                ["1", "", ""],
            ),
        ] {
            assert_eq!(locked(Some(lock), &wanted), expected.map(some), "{lock}");
        }
    }

    #[test]
    fn checks_the_installed_version() {
        let t = tempfile::tempdir().unwrap();
        let pkg = |v: &str| {
            std::fs::write(
                t.path().join("package.json"),
                format!(
                    "{{\"devDependencies\":{{\"@11ty/eleventy\":\"3\",\"{PACKAGE}\":\"{v}\"}}}}"
                ),
            )
            .unwrap()
        };
        pkg("^3.1.0");
        assert!(check(t.path(), "").unwrap().is_none());
        let rhai = format!("// x\n{RSS_LINE}^3.1.0\n");
        assert!(check(t.path(), &rhai).unwrap().is_none());
        pkg("3.0.0");
        let w = check(t.path(), &rhai).unwrap().unwrap();
        assert_eq!(w.code, codes::CONFIG_STALE);
        assert_eq!(w.line, Some(2));
        pkg("2.0.4");
        let e = check(t.path(), &rhai).unwrap_err();
        assert_eq!(e.code, codes::CONFIG_UNSUPPORTED);
        // The lock file wins over package.json.
        std::fs::write(
            t.path().join("package-lock.json"),
            format!("{{\"packages\":{{\"node_modules/{PACKAGE}\":{{\"version\":\"3.1.0\"}}}}}}"),
        )
        .unwrap();
        assert_eq!(installed(t.path()).as_deref(), Some("3.1.0"));
        assert!(check(t.path(), "").unwrap().is_none());
    }
}

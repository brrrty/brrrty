//! `cargo xtask corpus`: build a list of public 11ty sites with their own 11ty
//! and with Brrrty, and record what happened to each.
//!
//! The site list is a TOML file kept outside this repo:
//!
//! ```toml
//! [[site]]
//! repo = "owner/name"   # cloned from https://github.com/owner/name
//! license = "MIT"       # optional, copied into the results
//! url = "https://..."   # optional, overrides the clone URL
//! commit = "0123abc..."  # optional, the commit to build (default: the default branch's tip)
//! node = "22"            # optional, the Node major the site needs (default: from .nvmrc)
//! ```
//!
//! Sites are strangers' code, so their JavaScript (npm install scripts, the
//! 11ty config, data files, plugins) runs in one of two places:
//!
//! - `--runner docker`: inside Docker. `npm ci` with the network on, then
//!   every 11ty build with `--network none`. The clone is mounted read-only
//!   and copied into a volume. No host environment, SSH agent or npm
//!   credentials reach the container.
//! - `--runner native`: on the host with its own Node, for a disposable
//!   Linux CI runner. Every command gets a bare environment (`PATH`, `HOME`
//!   and the pinned clock, zone and locale), and 11ty builds run in a new
//!   network namespace (`unshare -rn`) when the host allows one. Never use
//!   it on a machine you keep.
//!
//! `--runner auto` (the default) is native on Linux when `CI` is set, and
//! Docker everywhere else. Brrrty never runs JavaScript, so `brrrty init`,
//! `brrrty doctor` and `brrrty build` run on the host against a copy of the
//! clone either way: natively one hard-linked to the files 11ty read, so both
//! builds see the same file times.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use brrrty_compat::{AllowList, CompareReport, Outcome, compare_dirs};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::clock::{
    Build, COMPAT_EPOCH, COMPAT_LOCALE, COMPAT_TZ, bare_env, brrrty_build_in, brrrty_doctor_in,
    shims_dir,
};
use crate::nanoid;

/// Label on every container and volume the harness makes, for cleanup.
const LABEL: &str = "brrrty-corpus=1";
/// Node image when the site doesn't pin a version.
const DEFAULT_NODE: u32 = 24;
/// Paths listed per outcome in the results.
const LISTED: usize = 40;

#[derive(Debug, Deserialize)]
struct SiteList {
    #[serde(default)]
    site: Vec<SiteEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct SiteEntry {
    repo: String,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    url: Option<String>,
    /// The commit to build; the default branch's tip when unset.
    #[serde(default)]
    commit: Option<String>,
    /// The Node major the site needs, for CI to set up; the harness only
    /// records it and warns when the host's Node differs.
    #[serde(default)]
    node: Option<String>,
    /// The site's folder inside the repo, for a monorepo (`packages/web`).
    /// Packages install at the repo root; 11ty and Brrrty run from here.
    #[serde(default)]
    dir: Option<String>,
}

impl SiteEntry {
    /// `dir` as a relative path that stays inside the clone.
    fn sub(&self) -> Result<PathBuf, String> {
        let Some(dir) = self.dir.as_deref().filter(|d| !d.is_empty()) else {
            return Ok(PathBuf::new());
        };
        let p = Path::new(dir);
        let plain = p
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if plain {
            Ok(p.to_path_buf())
        } else {
            Err(format!(
                "dir {dir:?} for {} must be a relative path inside the repo",
                self.repo
            ))
        }
    }
}

/// How a site's packages get installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Installer {
    /// npm, with a lockfile (`npm ci`).
    NpmCi,
    NpmInstall,
    /// pnpm, when the repo root has `pnpm-lock.yaml` and no npm lockfile.
    Pnpm,
}

impl Installer {
    fn choose(root: &Path) -> Installer {
        let has = |f: &str| root.join(f).is_file();
        if has("package-lock.json") || has("npm-shrinkwrap.json") {
            Installer::NpmCi
        } else if has("pnpm-lock.yaml") {
            Installer::Pnpm
        } else {
            Installer::NpmInstall
        }
    }

    fn label(self) -> &'static str {
        match self {
            Installer::NpmCi => "npm ci",
            Installer::NpmInstall => "npm install",
            Installer::Pnpm => "pnpm install",
        }
    }
}

/// Where the sites' JavaScript runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Runner {
    /// Native on Linux when `CI` is set, Docker otherwise.
    Auto,
    /// In Docker, with no network for 11ty builds.
    Docker,
    /// On the host with its own Node: for disposable CI runners only.
    Native,
}

impl Runner {
    fn resolve(self) -> Runner {
        match self {
            Runner::Auto if cfg!(target_os = "linux") && std::env::var_os("CI").is_some() => {
                Runner::Native
            }
            Runner::Auto => Runner::Docker,
            r => r,
        }
    }
}

/// Options for one corpus run.
pub struct Options {
    pub list: PathBuf,
    pub sites_dir: PathBuf,
    /// Logs and the host copy, one folder per site. Docker mounts it.
    pub work_dir: PathBuf,
    /// The two builds' outputs, one folder per site. Only the host writes
    /// here, so it can be a case-sensitive volume Docker can't see.
    pub output_dir: PathBuf,
    pub results: PathBuf,
    /// A prebuilt brrrty; built from this checkout when unset.
    pub brrrty: Option<PathBuf>,
    pub linux_brrrty: Option<PathBuf>,
    pub only: Vec<String>,
    pub limit: Option<usize>,
    pub time_limit: Duration,
    pub runs: usize,
    pub remove_images: bool,
    /// Keep every site's outputs and host copy, not just those with a different file.
    pub keep_outputs: bool,
    pub runner: Runner,
}

/// How one command ended.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Step {
    pub ok: bool,
    pub exit: Option<i32>,
    pub timed_out: bool,
    pub secs: f64,
    /// The last lines of output when it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Todo {
    pub why: String,
    /// The `eleventyConfig` method the quoted code calls, when there is one.
    pub api: Option<String>,
    /// The plugin, for `addPlugin`.
    pub plugin: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Group {
    pub cause: Value,
    pub key: String,
    pub title: String,
    pub blocker: bool,
    pub pages: u64,
    pub pages_exact: bool,
    /// The cause's kind, plus its code for a `problem`: coarser than `key`.
    pub family: String,
    pub templates: Vec<String>,
    pub first_message: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Doctor {
    pub verdict: String,
    pub builds: bool,
    pub pages_total: u64,
    pub pages_building: u64,
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Compare {
    /// `full` when doctor said every page builds, else `partial`.
    pub mode: String,
    pub identical: usize,
    pub equivalent: usize,
    pub different: usize,
    pub missing: usize,
    pub extra: usize,
    pub different_paths: Vec<String>,
    pub missing_paths: Vec<String>,
    pub extra_paths: Vec<String>,
    /// The files 11ty's own builds differ in, when Brrrty's output is equal to
    /// a later one of them rather than the first, and the pictures counted
    /// identical because 11ty doesn't write them one way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub varies: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Timing {
    pub eleventy_docker_ms: Vec<u64>,
    pub brrrty_docker_ms: Vec<u64>,
    /// Brrrty's first build of the site, with the order check: its cache folder is empty.
    pub brrrty_host_ms: Vec<u64>,
    /// The build after that one, with a line added to a Markdown page in between. None where the
    /// site has no such page.
    pub brrrty_edit_ms: Vec<u64>,
    /// The same build by the binary itself, without npm: what an npm script and the launcher add.
    /// Only where the build is short.
    pub brrrty_edit_direct_ms: Vec<u64>,
    /// 11ty on the host, with `--runner native`: like for like with `brrrty_host_ms`.
    pub eleventy_native_ms: Vec<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SiteResult {
    pub slug: String,
    pub repo: String,
    pub license: Option<String>,
    pub commit: Option<String>,
    pub branch: Option<String>,
    pub node_image: Option<String>,
    pub installer: Option<String>,
    pub eleventy_version: Option<String>,
    pub clone: Option<Step>,
    pub install: Option<Step>,
    pub reference: Option<Step>,
    pub reference_files: Option<usize>,
    pub init: Option<Step>,
    pub init_todos: Vec<Todo>,
    pub doctor: Option<Doctor>,
    pub doctor_error: Option<String>,
    pub build: Option<Step>,
    pub compare: Option<Compare>,
    pub timing: Option<Timing>,
    /// The step that ran out of time, if one did.
    pub timed_out: Option<String>,
    pub secs: f64,
    pub brrrty: String,
    /// `docker`, or `native` with the network state of 11ty's builds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
}

/// `owner/name` as a folder name: `owner__name`.
pub fn slug(repo: &str) -> String {
    repo.replace('/', "__")
}

/// A name Docker accepts for a container or volume.
fn docker_name(prefix: &str, slug: &str) -> String {
    let clean: String = slug
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("brrrty-corpus-{prefix}-{clean}")
}

/// The Node major a site pins in `.nvmrc` or `.node-version`.
pub fn node_major(nvmrc: &str) -> Option<u32> {
    let v = nvmrc.lines().next()?.trim().trim_start_matches('v');
    let lts = |name: &str| match name {
        "hydrogen" => Some(18),
        "iron" => Some(20),
        "jod" => Some(22),
        "krypton" => Some(24),
        "*" => Some(DEFAULT_NODE),
        _ => None,
    };
    if let Some(name) = v.strip_prefix("lts/") {
        return lts(&name.to_ascii_lowercase());
    }
    if matches!(v, "node" | "stable" | "latest") {
        return Some(DEFAULT_NODE);
    }
    let digits: String = v.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn node_image(clone: &Path) -> String {
    let major = [".nvmrc", ".node-version"]
        .iter()
        .find_map(|f| fs::read_to_string(clone.join(f)).ok())
        .and_then(|s| node_major(&s))
        .filter(|m| *m >= 18)
        .unwrap_or(DEFAULT_NODE);
    format!("node:{major}")
}

/// The last `n` lines of a log file.
fn tail(path: &Path, n: usize) -> String {
    let s = fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Run `cmd` with stdout and stderr in `log`, stopping it at `limit`. A
/// Docker command passes its container name so the container is killed too.
fn run(cmd: &mut Command, limit: Duration, container: Option<&str>, log: &Path) -> Step {
    run_to(cmd, limit, container, log, None)
}

/// Like `run`, and with `err_log` stderr goes to its own file, so stdout stays
/// parseable (doctor prints a status line on stderr before its JSON).
fn run_to(
    cmd: &mut Command,
    limit: Duration,
    container: Option<&str>,
    log: &Path,
    err_log: Option<&Path>,
) -> Step {
    let start = Instant::now();
    let opened = File::create(log).and_then(|f| {
        let e = match err_log {
            Some(p) => File::create(p)?,
            None => f.try_clone()?,
        };
        Ok((f, e))
    });
    let (out, err) = match opened {
        Ok(p) => p,
        Err(e) => return failed(format!("cannot write {}: {e}", log.display())),
    };
    cmd.stdin(Stdio::null()).stdout(out).stderr(err);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return failed(format!("cannot start {:?}: {e}", cmd.get_program())),
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let ok = status.success();
                return Step {
                    ok,
                    exit: status.code(),
                    timed_out: false,
                    secs: start.elapsed().as_secs_f64(),
                    error: (!ok).then(|| tail(err_log.unwrap_or(log), 25)),
                };
            }
            Ok(None) if start.elapsed() >= limit => {
                if let Some(name) = container {
                    let _ = Command::new("docker")
                        .args(["kill", name])
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
                let _ = child.kill();
                let _ = child.wait();
                return Step {
                    ok: false,
                    exit: None,
                    timed_out: true,
                    secs: start.elapsed().as_secs_f64(),
                    error: Some(format!(
                        "timed out after {}s\n{}",
                        limit.as_secs(),
                        tail(err_log.unwrap_or(log), 15)
                    )),
                };
            }
            Ok(None) => std::thread::sleep(next_look(start.elapsed())),
            Err(e) => return failed(format!("cannot wait: {e}")),
        }
    }
}

/// How long to wait before looking again whether a command that has run for `ran` is done.
fn next_look(ran: Duration) -> Duration {
    (ran / 200).clamp(Duration::from_millis(1), Duration::from_millis(50))
}

fn failed(msg: String) -> Step {
    Step {
        error: Some(msg),
        ..Step::default()
    }
}

/// `docker run` with the sandbox every site container gets: no host
/// environment, no credentials, a fixed set of capabilities, and the clock,
/// zone and locale the compat harness pins.
fn docker_run(name: &str, network: bool) -> Command {
    let mut c = Command::new("docker");
    c.args(["run", "--rm", "--name", name, "--label", LABEL])
        .args(["--cap-drop", "ALL"])
        .args([
            "--cap-add",
            "CHOWN",
            "--cap-add",
            "DAC_OVERRIDE",
            "--cap-add",
            "FOWNER",
        ])
        .args(["--cap-add", "SETUID", "--cap-add", "SETGID"])
        .args(["--security-opt", "no-new-privileges"])
        .args(["--pids-limit", "4096", "--memory", "6g"])
        .args(["-e", &format!("SOURCE_DATE_EPOCH={COMPAT_EPOCH}")])
        .args(["-e", &format!("TZ={COMPAT_TZ}")])
        .args(["-e", &format!("LC_ALL={COMPAT_LOCALE}")])
        // A copied clone has another owner; let 11ty's git dates read it.
        .args(["-e", "GIT_CONFIG_COUNT=1"])
        .args(["-e", "GIT_CONFIG_KEY_0=safe.directory"])
        .args(["-e", "GIT_CONFIG_VALUE_0=*"])
        .args(["-e", "npm_config_update_notifier=false"]);
    if !network {
        c.args(["--network", "none"]);
    }
    c
}

fn mount(src: &Path, dst: &str, ro: bool) -> String {
    format!(
        "type=bind,src={},dst={dst}{}",
        src.display(),
        if ro { ",readonly" } else { "" }
    )
}

fn volume(vol: &str, dst: &str, ro: bool) -> String {
    format!(
        "type=volume,src={vol},dst={dst}{}",
        if ro { ",readonly" } else { "" }
    )
}

const NPM_FLAGS: &str = "--no-audit --no-fund --loglevel=error";

/// Shell for timed builds: runs `$@` and prints `BUILD_MS <n>` to stderr,
/// so a build whose stdout is thrown away still reports its time.
const TIMED: &str = r#"timed() { s=$(date +%s%N); "$@"; rc=$?; e=$(date +%s%N); echo "BUILD_MS $(( (e - s) / 1000000 )) rc=$rc" >&2; return $rc; }"#;

/// The 11ty command inside the container.
const ELEVENTY: &str =
    r#"B=node_modules/@11ty/eleventy/cmd.cjs; [ -f "$B" ] || B=node_modules/@11ty/eleventy/cmd.js"#;

/// Shell that exports `env`.
fn export(env: &[(&'static str, String)]) -> String {
    let vars: Vec<String> = env
        .iter()
        .map(|(k, v)| format!("{k}={}", sh_quote(v)))
        .collect();
    format!("export {}", vars.join(" "))
}

/// The conditions 11ty builds under, as shell: what to export first, and the
/// `node` command with its preloads. `shims` is the folder with the preloads,
/// as the shell sees it.
fn eleventy_node(build: Build, shims: &Path) -> (String, String) {
    let mut node = String::from("node");
    for preload in build.eleventy_preloads(shims) {
        node += &format!(" --require {}", sh_quote(&preload.to_string_lossy()));
    }
    (export(&build.eleventy_env()), node)
}

/// `timed_eleventy` by the npm script of the project in `npm`, as Brrrty's builds are timed.
fn timed_eleventy_npm(runs: usize, npm: &Path) -> String {
    let (env, _) = eleventy_node(Build::Timed, Path::new(""));
    let npm = sh_quote(&npm.to_string_lossy());
    format!(
        "{TIMED}; {env}; export CORPUS_SITE=\"$PWD\" CORPUS_OUT=\"$T\"; for i in $(seq {runs}); do rm -rf \"$T\"; timed npm run --silent --prefix {npm} eleventy >/dev/null; done; rm -rf \"$T\""
    )
}

/// The `eleventy` script of [`npm_project`].
fn eleventy_script(flags: &str, shims: &Path) -> String {
    let (_, node) = eleventy_node(Build::Timed, shims);
    format!("{ELEVENTY}; {node} \"$B\" --quiet{flags} --output=\"$CORPUS_OUT\"")
}

/// Shell that builds with 11ty `runs` times into `$T`, printing each time.
/// `shims` is the folder with the preloads, as the shell sees it.
fn timed_eleventy(runs: usize, flags: &str, shims: &Path) -> String {
    let (env, node) = eleventy_node(Build::Timed, shims);
    format!(
        "{TIMED}; {env}; {ELEVENTY}; for i in $(seq {runs}); do rm -rf \"$T\"; timed {node} \"$B\" --quiet{flags} --output=\"$T\" >/dev/null; done; rm -rf \"$T\""
    )
}

/// The npm project in `dir` that the timed builds are started from, as people start theirs: by an
/// npm script, with Brrrty run by the launcher its npm package installs, from `root`'s `npm/brrrty`.
/// The scripts build the site in `$CORPUS_SITE` into `$CORPUS_OUT`; `eleventy` is the one for 11ty.
/// The project is apart from the site's, whose `package.json` is the site's own to read.
fn npm_project(root: &Path, brrrty: &Path, eleventy: &str, dir: &Path) -> std::io::Result<()> {
    let package = root.join("npm/brrrty");
    let modules = dir.join("node_modules");
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(modules.join("brrrty/bin"))?;
    fs::create_dir_all(modules.join(".bin"))?;
    for file in ["package.json", "bin/brrrty"] {
        fs::copy(package.join(file), modules.join("brrrty").join(file))?;
    }
    let manifest: Value = serde_json::from_slice(&fs::read(package.join("package.json"))?)?;
    let binary = brrrty.canonicalize()?;
    for name in manifest["optionalDependencies"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.keys())
    {
        // The launcher picks the one for this platform; they all get this build.
        let platform = modules.join(name);
        fs::create_dir_all(platform.join("bin"))?;
        fs::write(platform.join("package.json"), "{}\n")?;
        std::os::unix::fs::symlink(&binary, platform.join("bin/brrrty"))?;
    }
    std::os::unix::fs::symlink("../brrrty/bin/brrrty", modules.join(".bin/brrrty"))?;
    let scripts = serde_json::json!({
        "brrrty": r#"cd "$CORPUS_SITE" && brrrty build --quiet --output "$CORPUS_OUT""#,
        "eleventy": format!(r#"cd "$CORPUS_SITE" && {eleventy}"#),
    });
    let project = serde_json::json!({ "private": true, "scripts": scripts });
    fs::write(dir.join("package.json"), project.to_string())
}

/// One Brrrty build of `site` into `out`, to be timed against `timed_eleventy`, by the npm script
/// of the project in `npm`. `cache` is the user's cache folder: one that is empty makes it a first
/// build.
fn timed_brrrty(npm: &Path, offline: bool, out: &Path, site: &Path, cache: &Path) -> Command {
    let mut c = brrrty_build_in(Path::new("npm"), offline, Build::Timed);
    c.args(["run", "--silent", "--prefix"])
        .arg(npm)
        .arg("brrrty")
        .env("XDG_CACHE_HOME", cache)
        .env("CORPUS_SITE", site)
        .env("CORPUS_OUT", out)
        .env("npm_config_update_notifier", "false")
        .current_dir(site);
    c
}

/// The same build by the binary itself, with the Node the launcher names to it (`node`): what
/// the check's record holds is then the same, and the difference is what npm and the launcher add.
fn direct_brrrty(
    brrrty: &Path,
    offline: bool,
    out: &Path,
    site: &Path,
    cache: &Path,
    node: &str,
) -> Command {
    let mut c = brrrty_build_in(brrrty, offline, Build::Timed);
    c.env("XDG_CACHE_HOME", cache).env("BRRRTY_NODE", node);
    c.args(["build", "--quiet", "--output"])
        .arg(out)
        .current_dir(site);
    c
}

/// An edit build slower than this has no second one by the binary itself: npm's part of it is
/// too small to see, and a site has only so much time.
const DIRECT_UNDER: Duration = Duration::from_secs(30);

/// A Markdown page of the site in `site`, for a content edit: the first by name in the folder with
/// the most of them. Pages with front matter come first, as a README has none; without any, one in
/// a folder of the site's will do.
fn page_to_edit(site: &Path) -> Option<PathBuf> {
    fn look(site: &Path, dir: &Path, titled: bool, best: &mut Option<(usize, PathBuf)>) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        let mut pages = Vec::new();
        for p in entries {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            let kind = fs::symlink_metadata(&p).map(|m| m.file_type());
            if kind.as_ref().is_ok_and(|k| k.is_dir()) {
                if name != "node_modules" && !name.starts_with(['.', '_']) {
                    look(site, &p, titled, best);
                }
            } else if kind.is_ok_and(|k| k.is_file())
                && name.ends_with(".md")
                && (!titled
                    || fs::read(&p)
                        .is_ok_and(|b| b.starts_with(b"---\n") || b.starts_with(b"---\r\n")))
            {
                pages.push(p);
            }
        }
        let counts = titled || dir != site;
        if counts && pages.len() > best.as_ref().map_or(0, |(n, _)| *n) {
            *best = Some((pages.len(), pages.swap_remove(0)));
        }
    }
    [true, false].into_iter().find_map(|titled| {
        let mut best = None;
        look(site, site, titled, &mut best);
        best.map(|(_, p)| p)
    })
}

/// Runs `f` with a line added to `page`, and puts the page back.
fn with_edit<T>(page: &Path, f: impl FnOnce() -> T) -> std::io::Result<T> {
    let was = fs::read(page)?;
    fs::write(page, [&was, &b"\n\nOne more line.\n"[..]].concat())?;
    let out = f();
    fs::write(page, was)?;
    Ok(out)
}

/// Copy the folder `from` to `to`, in place of what is there, with its files' times: what Brrrty
/// keeps in a cache folder may go by them.
fn copy_as_is(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        fs::remove_dir_all(to)?;
    }
    let status = Command::new("cp").arg("-a").arg(from).arg(to).status()?;
    if !status.success() {
        return Err(std::io::Error::other(format!("cp: {status}")));
    }
    Ok(())
}

/// Put the folder `kept` in place of `at`.
fn put_back(kept: &Path, at: &Path) -> std::io::Result<()> {
    if at.exists() {
        fs::remove_dir_all(at)?;
    }
    fs::rename(kept, at)
}

/// A time that no file written from now on is older than: a file's time may be a little behind.
fn just_before_now() -> SystemTime {
    let now = SystemTime::now();
    now.checked_sub(Duration::from_millis(20)).unwrap_or(now)
}

/// The files in the project `dir` that were written since `then`, with what they hold: those a build
/// makes among the site's own, an index say. Not packages, git's files or what links lead to.
fn written_since(dir: &Path, then: SystemTime) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, name) = (e.path(), e.file_name());
        // (Of the entry itself: a link isn't followed.)
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() {
            if name != "node_modules" && name != ".git" {
                found.extend(written_since(&path, then));
            }
        } else if m.is_file()
            && m.modified().is_ok_and(|t| t >= then)
            && let Ok(held) = fs::read(&path)
        {
            found.push((path, held));
        }
    }
    found
}

/// The Node that runs the launcher from the project in `npm`, which names it to Brrrty.
fn launchers_node(npm: &Path) -> Option<String> {
    let mut c = Command::new("node");
    let out = bare_env(&mut c)
        .args(["-p", "process.execPath"])
        .current_dir(npm)
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !path.is_empty()).then_some(path)
}

/// The flags the site's own build script passes to 11ty that decide what it
/// builds (`--config`, `--input`), as shell words with a leading space, for
/// the reference run. `--output` stays the harness's.
fn reference_flags(root: &Path) -> String {
    let Some(cli) = brrrty_config::eleventy_cli::read(root) else {
        return String::new();
    };
    let quote = |v: &str| format!("'{}'", v.replace('\'', "'\\''"));
    let mut out = String::new();
    if let Some(c) = &cli.config {
        out += &format!(" --config={}", quote(c));
    }
    if let Some(i) = &cli.input {
        out += &format!(" --input={}", quote(i));
    }
    out
}

/// `s` as one single-quoted shell word.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn build_ms(log: &Path) -> Vec<u64> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("BUILD_MS ")?;
            let (ms, rc) = rest.split_once(" rc=")?;
            (rc.trim() == "0").then(|| ms.parse().ok())?
        })
        .collect()
}

fn count_files(dir: &Path) -> usize {
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    rd.filter_map(Result::ok)
        .map(|e| {
            let p = e.path();
            if p.is_dir() { count_files(&p) } else { 1 }
        })
        .sum()
}

/// The reference's files in the order 11ty wrote them (oldest first), one
/// path per line. A page that depends on what earlier pages did in the same
/// process (a lazily loaded highlighter language, say) follows this order.
fn write_order(dir: &Path) -> String {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(SystemTime, String)>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.filter_map(Result::ok) {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else if let (Ok(m), Ok(rel)) = (
                e.metadata().and_then(|m| m.modified()),
                p.strip_prefix(root),
            ) {
                out.push((m, rel.to_string_lossy().into_owned()));
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    files.sort();
    files.iter().map(|(_, p)| format!("{p}\n")).collect()
}

/// Diagnostic: copy the reference pages whose path contains one of the
/// comma-separated `patterns` (the `CORPUS_KEEP_REFERENCE` setting) into
/// `dest`, so a run can show what 11ty wrote for a page Brrrty refuses.
fn keep_reference(reference: &Path, dest: &Path, patterns: &str) {
    let pats: Vec<&str> = patterns
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if pats.is_empty() {
        return;
    }
    for rel in write_order(reference).lines() {
        if pats.iter().any(|p| rel.contains(p)) {
            let to = dest.join(rel);
            if let Some(parent) = to.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::copy(reference.join(rel), to);
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The `// TODO:` blocks `brrrty init` wrote, with the config method each
/// stands in for.
pub fn parse_todos(config: &str) -> Vec<Todo> {
    let lines: Vec<&str> = config.lines().collect();
    let mut todos = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        let Some(why) = t
            .strip_prefix("// TODO: ")
            .or_else(|| t.strip_prefix("// TODO(brrrty): "))
            .or_else(|| t.strip_prefix("// TODO(brrrty-file): "))
        else {
            continue;
        };
        let why = why.trim_end_matches('.').to_string();
        // The quoted code follows: `// See ...`, `// <file>, line N:`, then `//   code`.
        let quoted: String = lines[i + 1..]
            .iter()
            .take_while(|l| l.trim_start().starts_with("//") && !l.contains("// TODO"))
            .skip_while(|l| !l.contains(", line ") && !l.contains(", lines "))
            .skip(1)
            .take(3)
            .map(|l| l.trim_start().trim_start_matches("//").trim())
            .collect::<Vec<_>>()
            .join(" ");
        let api = method(&quoted);
        let plugin = (api.as_deref() == Some("addPlugin"))
            .then(|| plugin_name(&quoted))
            .flatten();
        todos.push(Todo { why, api, plugin });
    }
    todos
}

/// The first `<ident>.<method>(` in `code` whose receiver looks like the 11ty config.
fn method(code: &str) -> Option<String> {
    let bytes = code.as_bytes();
    let mut i = 0;
    while let Some(off) = code[i..].find('.') {
        let dot = i + off;
        let name: String = code[dot + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let after = dot + 1 + name.len();
        let recv: String = code[..dot]
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        let lower = recv.to_ascii_lowercase();
        if !name.is_empty()
            && bytes.get(after) == Some(&b'(')
            && (lower.contains("config") || lower == "eleventy" || lower == "ec")
        {
            return Some(name);
        }
        i = dot + 1;
    }
    None
}

fn plugin_name(code: &str) -> Option<String> {
    let start = code.find("addPlugin(")? + "addPlugin(".len();
    let name: String = code[start..]
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$'))
        .collect();
    (!name.is_empty()).then_some(name)
}

/// A stable key for a doctor cause: its kind and other fields.
pub fn cause_key(cause: &Value) -> String {
    let Some(obj) = cause.as_object() else {
        return cause.to_string();
    };
    let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("?");
    let rest: Vec<String> = obj
        .iter()
        .filter(|(k, _)| k.as_str() != "kind")
        .map(|(k, v)| match v {
            Value::String(s) => format!("{k}={s}"),
            other => format!("{k}={other}"),
        })
        .collect();
    if rest.is_empty() {
        kind.to_string()
    } else {
        format!("{kind}: {}", rest.join(", "))
    }
}

/// A doctor cause's kind, with the code of a `problem`.
pub fn cause_family(cause: &Value) -> String {
    let kind = cause.get("kind").and_then(Value::as_str).unwrap_or("?");
    match cause.get("code").and_then(Value::as_str) {
        Some(code) => format!("{kind}: {code}"),
        None => kind.to_string(),
    }
}

pub fn parse_doctor(json: &str) -> Result<Doctor, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("bad doctor JSON: {e}"))?;
    let num = |p: &str| v.pointer(p).and_then(Value::as_u64).unwrap_or(0);
    let groups = v
        .get("groups")
        .and_then(Value::as_array)
        .map(|gs| {
            gs.iter()
                .map(|g| {
                    let cause = g.get("cause").cloned().unwrap_or(Value::Null);
                    Group {
                        key: cause_key(&cause),
                        family: cause_family(&cause),
                        cause,
                        title: g.get("title").and_then(Value::as_str).unwrap_or("").into(),
                        blocker: g.get("blocker").and_then(Value::as_bool).unwrap_or(false),
                        pages: g.get("pages").and_then(Value::as_u64).unwrap_or(0),
                        pages_exact: g
                            .get("pages_exact")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        templates: g
                            .get("templates")
                            .and_then(Value::as_array)
                            .map(|ts| {
                                ts.iter()
                                    .filter_map(|t| t.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        first_message: g
                            .pointer("/locations/0/message")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Doctor {
        verdict: v
            .get("verdict")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        builds: v.get("builds").and_then(Value::as_bool).unwrap_or(false),
        pages_total: num("/pages/total"),
        pages_building: num("/pages/building"),
        groups,
    })
}

struct Ctx<'a> {
    root: &'a Path,
    opts: &'a Options,
    brrrty: PathBuf,
    version: String,
    pulled: Vec<String>,
    /// Docker or native, never `Auto`.
    runner: Runner,
    /// With `--runner native`: whether `unshare -rn` works, so 11ty builds
    /// run with no network.
    offline: bool,
    /// Whether Brrrty's builds run with no network too (`unshare -rn` works),
    /// as 11ty's do, so a site's JavaScript that fetches fails in both.
    brrrty_offline: bool,
    /// With `--runner native`: the host's `node --version`.
    node: String,
}

impl Ctx<'_> {
    fn ensure_image(&mut self, image: &str) -> Result<(), String> {
        let have = Command::new("docker")
            .args(["image", "inspect", image])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if have {
            return Ok(());
        }
        println!("  pulling {image}");
        let ok = Command::new("docker")
            .args(["pull", "-q", image])
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return Err(format!("cannot pull {image}"));
        }
        self.pulled.push(image.to_string());
        Ok(())
    }

    /// A command for the site's own JavaScript on the host, with a bare
    /// environment: no tokens or credentials from the runner reach it.
    fn native(&self, script: &str, dir: &Path, offline: bool) -> Command {
        let mut c = if offline && self.offline {
            let mut c = Command::new("unshare");
            c.args(["-rn", "sh", "-c", script]);
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            c
        };
        bare_env(&mut c);
        c.current_dir(dir)
            .env("SOURCE_DATE_EPOCH", COMPAT_EPOCH.to_string())
            // `unshare -r` maps the user to root, so the clone has another owner.
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "safe.directory")
            .env("GIT_CONFIG_VALUE_0", "*")
            .env("npm_config_update_notifier", "false");
        c
    }
}

/// Whether `unshare -rn` can make a network namespace here.
fn unshare_works() -> bool {
    Command::new("unshare")
        .args(["-rn", "true"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn remove_volume(vol: &str) {
    let _ = Command::new("docker")
        .args(["volume", "rm", "-f", vol])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Free space, in GiB, that `df -k <path>` reports for `path`.
fn df_free_gib(out: &[u8]) -> Option<f64> {
    let s = String::from_utf8_lossy(out);
    let line = s.lines().last()?;
    let kib: f64 = line.split_whitespace().nth(3)?.parse().ok()?;
    Some(kib / 1024.0 / 1024.0)
}

/// Host disk below this many GiB stops a site before it installs.
const HOST_MIN_GIB: f64 = 40.0;
/// The same for a disposable CI runner, which builds one site.
const NATIVE_MIN_GIB: f64 = 3.0;
/// Docker's disk below this many GiB does too.
const DOCKER_MIN_GIB: f64 = 5.0;

/// Refuse to install when the host or Docker's disk is nearly full, so a
/// full disk is a recorded failure and not a broken install.
fn room(host_path: &Path, image: Option<&str>) -> Result<(), String> {
    let min = if image.is_some() {
        HOST_MIN_GIB
    } else {
        NATIVE_MIN_GIB
    };
    let host = Command::new("df").arg("-k").arg(host_path).output().ok();
    if let Some(free) = host.and_then(|o| df_free_gib(&o.stdout))
        && free < min
    {
        return Err(format!("host disk has {free:.1} GiB free, under {min} GiB"));
    }
    let Some(image) = image else { return Ok(()) };
    let docker = Command::new("docker")
        .args(["run", "--rm", "--network", "none", image, "df", "-k", "/"])
        .output()
        .ok();
    if let Some(free) = docker.and_then(|o| df_free_gib(&o.stdout))
        && free < DOCKER_MIN_GIB
    {
        return Err(format!(
            "Docker's disk has {free:.1} GiB free, under {DOCKER_MIN_GIB} GiB"
        ));
    }
    Ok(())
}

fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

/// Folders one site's run works in.
struct Dirs {
    clone: PathBuf,
    /// Logs, the host copy, and (native) the build copy.
    work: PathBuf,
    /// The two builds' outputs.
    outs: PathBuf,
    logs: PathBuf,
    /// The Docker volume holding the install.
    vol: String,
    /// The site's folder inside the clone (empty when it is the root).
    sub: PathBuf,
    /// Holds the builds' temporary folder. Its path is short: a socket's,
    /// which programs make there, can't be longer than about 100 bytes.
    tmp: tempfile::TempDir,
}

impl Dirs {
    /// The native runner's copy of the clone, where npm installs and 11ty builds.
    fn build(&self) -> PathBuf {
        self.work.join("build")
    }
}

fn run_site(ctx: &mut Ctx, entry: &SiteEntry) -> SiteResult {
    let start = Instant::now();
    let deadline = start + ctx.opts.time_limit;
    let slug = slug(&entry.repo);
    let mut r = SiteResult {
        slug: slug.clone(),
        repo: entry.repo.clone(),
        license: entry.license.clone(),
        brrrty: ctx.version.clone(),
        ..SiteResult::default()
    };
    let work = ctx.opts.work_dir.join(&slug);
    let tmp = match tempfile::tempdir() {
        Ok(t) => t,
        Err(e) => {
            r.clone = Some(failed(format!("cannot make a temporary folder: {e}")));
            return r;
        }
    };
    let d = Dirs {
        tmp,
        clone: ctx.opts.sites_dir.join(&slug),
        logs: work.join("logs"),
        work,
        outs: ctx.opts.output_dir.join(&slug),
        vol: docker_name("work", &slug),
        sub: match entry.sub() {
            Ok(p) => p,
            Err(e) => {
                r.clone = Some(failed(e));
                return r;
            }
        },
    };
    for dir in [&d.logs, &d.outs] {
        if let Err(e) = fs::create_dir_all(dir) {
            r.clone = Some(failed(format!("cannot create {}: {e}", dir.display())));
            return r;
        }
    }
    site_steps(ctx, entry, &mut r, &d, deadline);
    if ctx.runner == Runner::Docker {
        remove_volume(&d.vol);
    }
    let _ = fs::remove_file(d.work.join("node_modules.tar"));
    let _ = fs::remove_dir_all(d.build());
    let _ = fs::remove_dir_all(d.outs.join("_ref_again"));
    // Outputs are big; keep them only where a file differs, to look into.
    let differs = r.compare.as_ref().is_some_and(|c| c.different > 0);
    if !ctx.opts.keep_outputs && !differs {
        let _ = fs::remove_dir_all(d.work.join("host"));
        for dir in ["_ref", "_brrrty"] {
            let _ = fs::remove_dir_all(d.outs.join(dir));
        }
    }
    r.secs = start.elapsed().as_secs_f64();
    r
}

/// Records which step ran out of time and says whether to go on.
fn keep_going(r: &mut SiteResult, name: &str, step: &Step) -> bool {
    if step.timed_out {
        r.timed_out = Some(name.to_string());
    }
    step.ok
}

/// Whether `s` is a full hex commit id.
fn is_commit(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Clone the site one commit deep: the pinned commit, or the default
/// branch's tip.
fn clone_site(entry: &SiteEntry, r: &mut SiteResult, d: &Dirs, deadline: Instant) -> bool {
    let clone = &d.clone;
    if clone.join(".git").is_dir() {
        r.clone = Some(Step {
            ok: true,
            exit: Some(0),
            ..Step::default()
        });
    } else {
        let url = entry
            .url
            .clone()
            .unwrap_or_else(|| format!("https://github.com/{}.git", entry.repo));
        let mut c = match &entry.commit {
            Some(sha) => {
                let mut c = Command::new("sh");
                c.args([
                    "-c",
                    "set -e; git init -q \"$DIR\"; cd \"$DIR\"; git remote add origin \"$URL\"; \
                     git fetch -q --depth 1 --no-tags origin \"$SHA\"; git checkout -q FETCH_HEAD",
                ])
                .env("DIR", clone)
                .env("URL", &url)
                .env("SHA", sha);
                c
            }
            None => {
                let mut c = Command::new("git");
                c.args(["clone", "--depth", "1", "--single-branch", "--no-tags"])
                    .arg(&url)
                    .arg(clone);
                c
            }
        };
        c.env("GIT_TERMINAL_PROMPT", "0");
        let step = run(&mut c, left(deadline), None, &d.logs.join("clone.log"));
        let ok = keep_going(r, "clone", &step);
        r.clone = Some(step);
        if !ok {
            return false;
        }
    }
    r.commit = git(clone, &["rev-parse", "HEAD"]);
    r.branch = git(clone, &["rev-parse", "--abbrev-ref", "HEAD"]);
    if let Some(want) = &entry.commit
        && r.commit.as_ref() != Some(want)
    {
        r.clone = Some(failed(format!(
            "{} is at {}, not the pinned {want}",
            clone.display(),
            r.commit.as_deref().unwrap_or("no commit")
        )));
        return false;
    }
    true
}

/// The shell function that installs a site's packages. A lockfile out of
/// step with package.json fails `npm ci`; then `npm install` resolves it. An
/// install script that fails (one that needs Python's pip, say) gets a
/// second try without scripts. The log says which happened.
fn install_script(installer: Installer) -> String {
    if installer == Installer::Pnpm {
        // corepack fetches the pnpm the repo's `packageManager` names.
        return
            "pn() { if command -v pnpm >/dev/null 2>&1; then pnpm \"$@\"; else corepack pnpm \"$@\"; fi; }; \
             inst() { pn install --frozen-lockfile \"$@\" || { echo 'CI_FAILED'; rm -rf node_modules; pn install \"$@\"; }; }; \
             inst || { echo 'SCRIPTS_FAILED'; rm -rf node_modules; inst --ignore-scripts; }"
        .to_string();
    }
    format!(
        "inst() {{ if [ -f package-lock.json ] || [ -f npm-shrinkwrap.json ]; then \
           npm ci {NPM_FLAGS} \"$@\" || {{ echo 'CI_FAILED'; rm -rf node_modules; npm install {NPM_FLAGS} \"$@\"; }}; \
         else npm install {NPM_FLAGS} \"$@\"; fi; }}; \
         inst || {{ echo 'SCRIPTS_FAILED'; rm -rf node_modules; inst --ignore-scripts; }}"
    )
}

/// Records how the install went, from its log.
fn record_install(r: &mut SiteResult, installer: Installer, log: &Path, step: Step) -> bool {
    let ok = keep_going(r, "install", &step);
    let log = fs::read_to_string(log).unwrap_or_default();
    // Only the last attempt counts: the one after any retry without scripts.
    let (retried, last) = match log.rsplit_once("SCRIPTS_FAILED") {
        Some((_, last)) => (true, last),
        None => (false, log.as_str()),
    };
    if installer != Installer::NpmInstall && last.contains("CI_FAILED") {
        r.installer = Some(
            match installer {
                Installer::Pnpm => "pnpm install (frozen lockfile failed)",
                _ => "npm install (npm ci failed)",
            }
            .into(),
        );
    }
    if retried {
        let base = r.installer.take().unwrap_or_default();
        r.installer = Some(format!(
            "{base} --ignore-scripts (an install script failed)"
        ));
    }
    r.install = Some(step);
    ok
}

/// Install and build the reference in Docker. `None` stops the site;
/// otherwise whether the reference built.
fn docker_reference(
    ctx: &mut Ctx,
    r: &mut SiteResult,
    d: &Dirs,
    installer: Installer,
    deadline: Instant,
) -> Option<bool> {
    let image = node_image(&d.clone);
    r.node_image = Some(image.clone());
    if let Err(e) = ctx.ensure_image(&image) {
        r.install = Some(failed(e));
        return None;
    }
    remove_volume(&d.vol);
    let _ = Command::new("docker")
        .args(["volume", "create", "--label", LABEL, &d.vol])
        .stdout(Stdio::null())
        .status();
    if let Err(e) = room(&d.clone, Some(&image)) {
        r.install = Some(failed(e));
        return None;
    }
    let name = docker_name("install", &r.slug);
    let install = format!(
        "set -e; cp -a /src/. /work/; cd /work; {}",
        install_script(installer)
    );
    let mut c = docker_run(&name, true);
    c.args(["--mount", &mount(&d.clone, "/src", true)])
        .args(["--mount", &volume(&d.vol, "/work", false)])
        .args(["-w", "/work", &image, "sh", "-c", &install]);
    let log = d.logs.join("install.log");
    let step = run(&mut c, left(deadline), Some(&name), &log);
    if !record_install(r, installer, &log, step) {
        return None;
    }

    let log = d.logs.join("reference.log");
    let step = docker_eleventy(ctx.root, d, &r.slug, &image, &d.outs, &log, deadline);
    let ok = keep_going(r, "reference", &step);
    r.reference = Some(step);
    Some(ok)
}

/// One 11ty build of the installed site, left in `dest/_ref`.
fn docker_eleventy(
    root: &Path,
    d: &Dirs,
    slug: &str,
    image: &str,
    dest: &Path,
    log: &Path,
    deadline: Instant,
) -> Step {
    // The reference: 11ty at the frozen time, with no network. It comes out
    // as one tar file, so the host side never sees colliding names.
    let shim_dir = shims_dir(root);
    let _ = fs::remove_dir_all(dest.join("_ref"));
    let tarball = d.work.join("ref.tar");
    let _ = fs::remove_file(&tarball);
    let flags = reference_flags(&d.clone.join(&d.sub));
    let site = sh_quote(&Path::new("/work").join(&d.sub).to_string_lossy());
    // The path Brrrty writes to on the host, here inside the container.
    let out = sh_quote(&d.outs.join(OUT).to_string_lossy());
    let (env, node) = eleventy_node(Build::Compared, Path::new("/shim"));
    let script = format!(
        "{TIMED}; {env}; cd {site}; {ELEVENTY}; node -p \"require('./node_modules/@11ty/eleventy/package.json').version\" > /out/eleventy-version.txt; \
         timed {node} \"$B\" --quiet{flags} --output={out} || exit $?; \
         mv {out} /tmp/_ref; \
         cd /tmp && find _ref | tr 'A-Z' 'a-z' | sort | uniq -d | sed 's/^/CASE_COLLISION /'; tar -cf /out/ref.tar _ref"
    );
    let name = docker_name("ref", slug);
    let mut c = docker_run(&name, false);
    c.args(["--mount", &volume(&d.vol, "/work", false)])
        .args(["--mount", &mount(&shim_dir, "/shim", true)])
        .args(["--mount", &mount(&d.work, "/out", false)])
        .args(["-w", "/work", image, "sh", "-c", &script]);
    let mut step = run(&mut c, left(deadline), Some(&name), log);
    if let Some(ms) = build_ms(log).first() {
        step.secs = *ms as f64 / 1000.0;
    }
    let collisions = fs::read_to_string(log)
        .map(|l| {
            l.lines()
                .filter(|l| l.starts_with("CASE_COLLISION "))
                .count()
        })
        .unwrap_or(0);
    if step.ok {
        // Paths that differ only in case would overwrite each other on a
        // case-insensitive disk; say so rather than compare half an output.
        if collisions > 0 && !case_sensitive(dest) {
            step.ok = false;
            step.error = Some(format!(
                "11ty built, but {collisions} of its output paths differ from others only in case, which {} can't hold; use --output-dir on a case-sensitive volume",
                dest.display()
            ));
        } else {
            let extracted = Command::new("tar")
                .arg("-xf")
                .arg(&tarball)
                .arg("-C")
                .arg(dest)
                .status()
                .is_ok_and(|s| s.success());
            if !extracted {
                step.ok = false;
                step.error = Some(format!("cannot extract {}", tarball.display()));
            }
        }
    }
    let _ = fs::remove_file(&tarball);
    step
}

/// Install and build the reference on the host, with its own Node. `None`
/// stops the site; otherwise whether the reference built.
fn native_reference(
    ctx: &mut Ctx,
    r: &mut SiteResult,
    d: &Dirs,
    installer: Installer,
    deadline: Instant,
    git_seen: &mut BTreeMap<String, String>,
) -> Option<bool> {
    r.node_image = Some(format!("host node {}", ctx.node));
    let build = d.build();
    let host_root = d.work.join("host");
    let _ = fs::remove_dir_all(&build);
    let _ = fs::remove_dir_all(&host_root);
    if !native_trees(&d.clone, &build, &host_root) {
        r.install = Some(failed(format!(
            "cannot link the clone into {} and {}",
            build.display(),
            host_root.display()
        )));
        return None;
    }
    if let Err(e) = room(&build, None) {
        r.install = Some(failed(e));
        return None;
    }
    let log = d.logs.join("install.log");
    let step = step_as_project(d, &build, |p| {
        let mut c = ctx.native(&install_script(installer), p.root, false);
        p.run(&mut c, left(deadline), &log, None)
    });
    if !record_install(r, installer, &log, step) {
        return None;
    }
    // Before Brrrty's tree gets a copy of the installed files.
    if let Err(e) = nanoid::remove_pools(&build) {
        println!("  warning: cannot take out nanoid's pool: {e}");
    }

    // The git state the site's code sees, which Brrrty's tree gets too. This
    // also refreshes the index, so `git diff-index` sees no stale file times.
    match git_status(&build) {
        Ok(s) => *git_seen = s,
        Err(e) => println!("  warning: {e}"),
    }
    let log = d.logs.join("reference.log");
    let step = native_eleventy(ctx, d, "_ref", &log, deadline);
    let ok = keep_going(r, "reference", &step);
    r.reference = Some(step);
    Some(ok)
}

/// One 11ty build of the installed tree, left in `outs/name`.
fn native_eleventy(ctx: &Ctx, d: &Dirs, name: &str, log: &Path, deadline: Instant) -> Step {
    // The reference: 11ty at the frozen time, with no network when the host
    // allows it.
    let flags = reference_flags(&d.clone.join(&d.sub));
    let (env, node) = eleventy_node(Build::Compared, &shims_dir(ctx.root));
    let script = format!(
        "{TIMED}; {env}; {ELEVENTY}; node -p \"require('./node_modules/@11ty/eleventy/package.json').version\" > \"$VERSION_OUT\"; \
         timed {node} --require \"$ORDER_SHIM\" \"$B\" --quiet{flags} --output=\"$REF_OUT\""
    );
    let mut step = build_into(&d.outs, name, |out| {
        step_as_project(d, &d.build(), |p| {
            let mut c = ctx.native(&script, &p.root.join(&d.sub), true);
            c.env("VERSION_OUT", d.work.join("eleventy-version.txt"))
                .env("ORDER_SHIM", shims_dir(ctx.root).join("dump-order.cjs"))
                .env("REF_OUT", out);
            // A traced run also lists the order 11ty adds pages to its collection.
            // Only the first build's, whose files are the ones kept.
            if name == "_ref" && std::env::var_os("BRRRTY_JS_TRACE").is_some() {
                c.env("ORDER_OUT", d.logs.join("order-11ty.txt"));
            }
            p.run(&mut c, left(deadline), log, None)
        })
    });
    if let Some(ms) = build_ms(log).first() {
        step.secs = *ms as f64 / 1000.0;
    }
    step
}

/// The folder, in a site's work folder, that each build runs in: the two trees
/// are moved here in turn, so what a site writes about where it is (a source
/// map's paths) is the same in both.
const PROJECT: &str = "project";

/// A tree moved to `PROJECT`. Commands on it go through `run`, which gives
/// them its temporary folder.
struct Project<'a> {
    root: &'a Path,
    tmp: &'a Path,
}

impl Project<'_> {
    /// Runs `c` with its output in `log`, or its stderr in `err` when that is given.
    fn run(&self, c: &mut Command, limit: Duration, log: &Path, err: Option<&Path>) -> Step {
        c.env("TMPDIR", self.tmp);
        run_to(c, limit, None, log, err)
    }
}

/// Runs `f` with `tree` moved to `PROJECT`, and moves the tree back. The
/// temporary folder is empty at the start, at one path for all of a site's
/// builds: with seeded `crypto` each build makes up the same names there, and
/// must not find what another one left.
fn as_project<T>(d: &Dirs, tree: &Path, f: impl FnOnce(&Project) -> T) -> std::io::Result<T> {
    let (root, tmp) = (tree.with_file_name(PROJECT), d.tmp.path().join("t"));
    if tmp.exists() {
        fs::remove_dir_all(&tmp)?;
    }
    fs::create_dir(&tmp)?;
    let _ = fs::remove_dir_all(&root);
    fs::rename(tree, &root)?;
    let out = f(&Project {
        root: &root,
        tmp: &tmp,
    });
    fs::rename(&root, tree)?;
    Ok(out)
}

/// `as_project` for a build step: a tree that can't be moved fails the step.
fn step_as_project(d: &Dirs, tree: &Path, step: impl FnOnce(&Project) -> Step) -> Step {
    as_project(d, tree, step)
        .unwrap_or_else(|e| failed(format!("cannot build in {}: {e}", tree.display())))
}

/// The folder, under a site's outputs, that each build writes to in turn.
const OUT: &str = "_out";

/// Runs one build and leaves its files in `outs/name`. Both builds write to
/// the same absolute folder, which is then moved away, so a page that prints
/// its output path reads the same in both.
fn build_into(outs: &Path, name: &str, build: impl FnOnce(&Path) -> Step) -> Step {
    let (out, to) = (outs.join(OUT), outs.join(name));
    let _ = fs::remove_dir_all(&out);
    let _ = fs::remove_dir_all(&to);
    let mut step = build(&out);
    if out.exists()
        && let Err(e) = fs::rename(&out, &to)
    {
        step.ok = false;
        step.error = Some(format!("cannot move {} away: {e}", out.display()));
    }
    step
}

fn git_output(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    // Site code may have written to `.git/config`: run no fsmonitor or hook it
    // names there. Its clean and process filters still run, so git gets no
    // runner variables, as the site's own code doesn't.
    let mut c = Command::new("git");
    let out = bare_env(&mut c)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed in {}: {}",
            args.join(" "),
            root.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

/// What `git status` lists in `root`: each path with its two state letters.
fn git_status(root: &Path) -> Result<BTreeMap<String, String>, String> {
    // Hard-linking the trees left the index's file times stale, which
    // `git diff-index` reads as a change until something refreshes it.
    let _ = git_output(root, &["update-index", "-q", "--refresh"]);
    let out = git_output(
        root,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ],
    )?;
    Ok(String::from_utf8_lossy(&out)
        .split('\0')
        .filter_map(|e| Some((e.get(3..)?.to_string(), e.get(..2)?.to_string())))
        .collect())
}

/// An `info/exclude` line matching just `path`.
fn exclude_line(path: &str) -> String {
    let mut line = String::from("/");
    for c in path.chars() {
        if matches!(c, '*' | '?' | '[' | '\\' | ' ') {
            line.push('\\');
        }
        line.push(c);
    }
    line
}

/// Makes git report in `host`, where Brrrty builds, what it did (`theirs`)
/// in `build` as 11ty's build started: a site can print the commit and whether the tree
/// is dirty. What only `host` has (the files `brrrty init` writes) is hidden
/// from git, not removed; what only `build` has (a lockfile the install
/// rewrote) is copied over. In Docker `theirs` is empty, so this only hides.
fn same_git_state(
    build: &Path,
    theirs: &BTreeMap<String, String>,
    host: &Path,
) -> Result<(), String> {
    let ours = git_status(host)?;
    let mut exclude = String::new();
    for (path, state) in ours.iter().filter(|(p, _)| !theirs.contains_key(*p)) {
        if state == "??" {
            exclude += &exclude_line(path);
            exclude.push('\n');
        } else {
            git_output(
                host,
                &[
                    "--literal-pathspecs",
                    "update-index",
                    "--assume-unchanged",
                    "--",
                    path,
                ],
            )?;
        }
    }
    for path in theirs.keys().filter(|p| !ours.contains_key(*p)) {
        let (from, to) = (build.join(path), host.join(path));
        // Removed first: writing in place would change the linked clone too.
        let _ = fs::remove_file(&to);
        if fs::symlink_metadata(&from).is_ok() {
            if let Some(parent) = to.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let copied = Command::new("cp")
                .arg("-a")
                .arg(&from)
                .arg(&to)
                .status()
                .is_ok_and(|s| s.success());
            if !copied {
                return Err(format!("cannot copy {path} for Brrrty's build"));
            }
        }
    }
    if !exclude.is_empty() {
        let info = host.join(".git").join("info");
        let file = info.join("exclude");
        let old = fs::read_to_string(&file).unwrap_or_default();
        let _ = fs::remove_file(&file);
        fs::create_dir_all(&info)
            .and_then(|()| fs::write(&file, format!("{old}\n{exclude}")))
            .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    }
    let left = git_status(host)?;
    if &left != theirs {
        let paths: Vec<&String> = left
            .keys()
            .chain(theirs.keys())
            .filter(|p| left.get(*p) != theirs.get(*p))
            .take(5)
            .collect();
        return Err(format!("git state still differs: {paths:?}"));
    }
    Ok(())
}

/// The native runner's two trees: `build`, where npm installs and 11ty
/// builds, and `host`, where Brrrty builds. Both are hard links to the clone's
/// files. A page with no date is dated by its file's creation time, which no
/// copy can keep, so only the same files give both builds the same dates.
/// Both are linked before either build: linking moves a file's change time.
fn native_trees(clone: &Path, build: &Path, host: &Path) -> bool {
    [build, host].iter().all(|to| {
        fs::create_dir_all(to).is_ok()
            && Command::new("cp")
                .arg("-al")
                .arg(clone.join("."))
                .arg(to)
                .status()
                .is_ok_and(|s| s.success())
    })
}

/// Each file under `dir`, with its modification time and length.
fn file_stamps(dir: &Path) -> BTreeMap<PathBuf, (SystemTime, u64)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (SystemTime, u64)>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.filter_map(Result::ok) {
            let p = e.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            if m.is_dir() {
                if e.file_name() != ".git" {
                    walk(root, &p, out);
                }
            } else if let (true, Ok(t), Ok(rel)) = (m.is_file(), m.modified(), p.strip_prefix(root))
            {
                out.insert(rel.to_path_buf(), (t, m.len()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// The trees share their files, so an install or 11ty build that wrote into
/// one in place (not over it) changed it for Brrrty too. Put the commit's
/// bytes back in the clone and `host`; only those files get new times.
fn restore_written(
    clone: &Path,
    host: &Path,
    before: &BTreeMap<PathBuf, (SystemTime, u64)>,
) -> Result<(), String> {
    let now = file_stamps(clone);
    for (rel, stamp) in before {
        // A file the build replaced or removed is still whole in the clone.
        if now.get(rel) == Some(stamp) {
            continue;
        }
        let restored = fs::remove_file(clone.join(rel)).is_ok()
            && Command::new("git")
                .arg("-C")
                .arg(clone)
                .args(["--literal-pathspecs", "checkout", "-q", "HEAD", "--"])
                .arg(rel)
                .status()
                .is_ok_and(|s| s.success());
        let _ = fs::remove_file(host.join(rel));
        if !restored || fs::hard_link(clone.join(rel), host.join(rel)).is_err() {
            return Err(format!(
                "cannot restore {}, which the reference build wrote into",
                rel.display()
            ));
        }
    }
    Ok(())
}

fn site_steps(ctx: &mut Ctx, entry: &SiteEntry, r: &mut SiteResult, d: &Dirs, deadline: Instant) {
    // 1. Clone.
    if !clone_site(entry, r, d, deadline) {
        return;
    }
    let installer = Installer::choose(&d.clone);
    r.installer = Some(installer.label().to_string());

    // 2 and 3. Install, then build the reference with 11ty.
    let native = ctx.runner == Runner::Native;
    let mut git_seen = BTreeMap::new();
    let ref_ok = if native {
        r.runner = Some(
            if ctx.offline {
                "native, 11ty offline"
            } else {
                "native, 11ty online"
            }
            .into(),
        );
        let before = file_stamps(&d.clone);
        let built = native_reference(ctx, r, d, installer, deadline, &mut git_seen);
        if let Err(e) = restore_written(&d.clone, &d.work.join("host"), &before) {
            r.init = Some(failed(e));
            return;
        }
        built
    } else {
        r.runner = Some("docker".into());
        docker_reference(ctx, r, d, installer, deadline)
    };
    let Some(ref_ok) = ref_ok else { return };
    let reference = d.outs.join("_ref");
    r.eleventy_version = fs::read_to_string(d.work.join("eleventy-version.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if ref_ok {
        r.reference_files = Some(count_files(&reference));
        let _ = fs::write(d.logs.join("reference-order.txt"), write_order(&reference));
        if let Ok(pats) = std::env::var("CORPUS_KEEP_REFERENCE") {
            keep_reference(&reference, &d.logs.join("reference-pages"), &pats);
        }
    }
    if r.timed_out.is_some() {
        return;
    }

    // 4. A host copy for Brrrty. Natively it is the tree `native_trees` made,
    // and gets the installed `node_modules` too: Brrrty runs JS data files in
    // Node, and their imports (luxon, zod, ...) must resolve as they do for 11ty.
    let host_root = d.work.join("host");
    let host = host_root.join(&d.sub);
    if !native {
        let _ = fs::remove_dir_all(&host_root);
        let copied = Command::new("cp")
            .arg("-R")
            .arg(&d.clone)
            .arg(&host_root)
            .status()
            .is_ok_and(|s| s.success());
        if !copied {
            r.init = Some(failed(format!(
                "cannot copy the clone to {}",
                host_root.display()
            )));
            return;
        }
    }
    if native {
        let nm = d.build().join("node_modules");
        if nm.is_dir() {
            let _ = Command::new("cp")
                .arg("-a")
                .arg("--remove-destination")
                .arg(&nm)
                .arg(&host_root)
                .status();
        }
        // A monorepo's site has its own `node_modules` of links into the root's.
        let site_nm = d.build().join(&d.sub).join("node_modules");
        if !d.sub.as_os_str().is_empty() && site_nm.is_dir() {
            let _ = Command::new("cp")
                .arg("-a")
                .arg("--remove-destination")
                .arg(&site_nm)
                .arg(&host)
                .status();
        }
    } else if config_mentions_node_modules(&host)
        && let Some(image) = r.node_image.clone()
    {
        copy_node_modules(&image, d, &host_root, &r.slug, left(deadline));
    }

    // `init` adds Brrrty to `package.json`, which a site can print. 11ty read the
    // site's own, so Brrrty's build gets that back: the same file, as a second link
    // to it, which `init` replaces and doesn't write into.
    let (package, kept) = (host.join("package.json"), d.work.join("package.json.site"));
    let _ = fs::remove_file(&kept);
    let had_package = package.symlink_metadata().is_ok();
    if had_package && let Err(e) = fs::hard_link(&package, &kept) {
        r.init = Some(failed(format!("cannot keep the site's package.json: {e}")));
        return;
    }
    let step = step_as_project(d, &host_root, |p| {
        let mut c = Command::new(&ctx.brrrty);
        c.args(["init", "--yes", "--dir"]).arg(p.root.join(&d.sub));
        p.run(&mut c, left(deadline), &d.logs.join("init.log"), None)
    });
    let restored = if had_package {
        // A rename onto the same file, when `init` left it alone, does nothing.
        fs::rename(&kept, &package)
    } else if package.exists() {
        fs::remove_file(&package)
    } else {
        Ok(())
    };
    if let Err(e) = restored {
        r.init = Some(failed(format!(
            "cannot restore the site's package.json: {e}"
        )));
        return;
    }
    keep_going(r, "init", &step);
    r.init = Some(step);
    if let Ok(cfg) = fs::read_to_string(host.join("brrrty.config.rhai")) {
        r.init_todos = parse_todos(&cfg);
    }

    let log = d.logs.join("doctor.json");
    let step = step_as_project(d, &host_root, |p| {
        let mut c = brrrty_doctor_in(&ctx.brrrty, ctx.brrrty_offline);
        c.args(["doctor", "--json"])
            .current_dir(p.root.join(&d.sub));
        let err = d.logs.join("doctor.err");
        p.run(&mut c, left(deadline), &log, Some(&err))
    });
    match parse_doctor(&fs::read_to_string(&log).unwrap_or_default()) {
        Ok(doc) => r.doctor = Some(doc),
        Err(e) => r.doctor_error = Some(format!("{e}; {}", step.error.unwrap_or_default())),
    }
    if step.timed_out {
        r.timed_out = Some("doctor".into());
        return;
    }
    let Some(doctor) = &r.doctor else { return };
    let full = doctor.builds;

    // 5. Brrrty's build, compared with the reference. When doctor says some
    // pages can't build, the pages it does build are still compared.
    if let Err(e) = same_git_state(&d.build(), &git_seen, &host_root) {
        println!("  warning: {e}");
        let _ = fs::write(d.logs.join("git-state.log"), format!("{e}\n"));
    }
    let actual = d.outs.join("_brrrty");
    let step = build_into(&d.outs, "_brrrty", |out| {
        // A build that writes nothing still leaves a folder to compare.
        let _ = fs::create_dir_all(out);
        step_as_project(d, &host_root, |p| {
            let mut c = brrrty_build_in(&ctx.brrrty, ctx.brrrty_offline, Build::Compared);
            // What is compared is always checked: nothing is known of an earlier build.
            c.env("XDG_CACHE_HOME", p.tmp.join("cache"));
            c.args(["build", "--quiet", "--output"])
                .arg(out)
                .current_dir(p.root.join(&d.sub));
            p.run(&mut c, left(deadline), &d.logs.join("build.log"), None)
        })
    });
    let built = step.ok;
    keep_going(r, "build", &step);
    r.build = Some(step);
    if r.timed_out.is_some() {
        return;
    }
    if ref_ok {
        r.compare = compare(&reference, &actual, full, &d.outs);
    }

    // 6 and 7 are for sites that build in full.
    if !(full && built && ref_ok) {
        return;
    }

    // 6. Timings.
    let mut t = Timing::default();
    let runs = ctx.opts.runs;
    let flags = reference_flags(&d.clone.join(&d.sub));
    let npm = d.work.join("npm");
    let eleventy = eleventy_script(&flags, &shims_dir(ctx.root));
    let npm = npm_project(ctx.root, &ctx.brrrty, &eleventy, &npm).and_then(|()| npm.canonicalize());
    let npm = match npm {
        Ok(npm) => npm,
        Err(e) => {
            println!("  warning: cannot time the builds: {e}");
            return;
        }
    };
    if native {
        let script = timed_eleventy_npm(runs, &npm);
        let log = d.logs.join("time-eleventy.log");
        let step = step_as_project(d, &d.build(), |p| {
            let mut c = ctx.native(&script, &p.root.join(&d.sub), true);
            c.env("T", d.outs.join("_time11ty"));
            p.run(&mut c, left(deadline), &log, None)
        });
        t.eleventy_native_ms = build_ms(&log);
        if step.timed_out {
            r.timed_out = Some("timing 11ty".into());
        }
    } else {
        let image = r.node_image.clone().unwrap_or_default();
        let shim_dir = shims_dir(ctx.root);
        let site = sh_quote(&Path::new("/work").join(&d.sub).to_string_lossy());
        let name = docker_name("time11ty", &r.slug);
        let mut c = docker_run(&name, false);
        c.args(["--mount", &volume(&d.vol, "/work", false)])
            .args(["--mount", &mount(&shim_dir, "/shim", true)])
            .args(["-e", "T=/tmp/t"])
            .args([
                "-w",
                "/work",
                &image,
                "sh",
                "-c",
                &format!(
                    "cd {site}; {}",
                    timed_eleventy(runs, &flags, Path::new("/shim"))
                ),
            ]);
        let log = d.logs.join("time-eleventy.log");
        let step = run(&mut c, left(deadline), Some(&name), &log);
        t.eleventy_docker_ms = build_ms(&log);
        if step.timed_out {
            r.timed_out = Some("timing 11ty".into());
        }
        if let Some(linux) = ctx.opts.linux_brrrty.clone() {
            let name = docker_name("timebrrrty", &r.slug);
            let script = format!(
                "{TIMED}; {}; mkdir /w; cp -a /src/. /w/; cd /w; for i in $(seq {runs}); do rm -rf /tmp/t /tmp/cache; export XDG_CACHE_HOME=/tmp/cache; timed /opt/brrrty build --quiet --output /tmp/t >/dev/null; done",
                export(&Build::Timed.brrrty_env())
            );
            let mut c = docker_run(&name, false);
            c.args(["--mount", &mount(&host, "/src", true)])
                .args(["--mount", &mount(&linux, "/opt/brrrty", true)])
                .args([&image, "sh", "-c", &script]);
            let log = d.logs.join("time-brrrty-docker.log");
            let step = run(&mut c, left(deadline), Some(&name), &log);
            t.brrrty_docker_ms = build_ms(&log);
            if step.timed_out {
                r.timed_out = Some("timing brrrty (docker)".into());
            }
        }
    }
    let tmp = d.outs.join("_time");
    let timed = as_project(d, &host_root, |p| {
        let host = p.root.join(&d.sub);
        let cache = p.tmp.join("cache");
        let build = |log: &str, trace: bool| {
            let _ = fs::remove_dir_all(&tmp);
            let mut c = timed_brrrty(&npm, ctx.brrrty_offline, &tmp, &host, &cache);
            if trace {
                c.env("BRRRTY_JS_TRACE", "1");
            }
            p.run(&mut c, left(deadline), &d.logs.join(log), None)
        };
        let ms = |step: &Step| (step.secs * 1000.0).round() as u64;
        let page = page_to_edit(&host);
        let node = launchers_node(&npm);
        // What a first build left in the cache folder, for both builds after an edit.
        let first = p.tmp.join("cache-first");
        // And what it wrote into the project: with a file there that another build wrote, the cache's
        // record of the order check wouldn't hold.
        type Written = [(PathBuf, Vec<u8>)];
        let direct_build =
            |page: &Path, node: &str, written: &Written, log: &str, trace: bool| -> Option<Step> {
                put_back(&first, &cache).ok()?;
                for (file, held) in written {
                    fs::write(file, held).ok()?;
                }
                let step = with_edit(page, || {
                    let _ = fs::remove_dir_all(&tmp);
                    let (brrrty, offline) = (&ctx.brrrty, ctx.brrrty_offline);
                    let mut c = direct_brrrty(brrrty, offline, &tmp, &host, &cache, node);
                    if trace {
                        c.env("BRRRTY_JS_TRACE", "1");
                    }
                    p.run(&mut c, left(deadline), &d.logs.join(log), None)
                });
                step.ok().filter(|s| s.ok)
            };
        // Each first build, and the one after an edit that goes by what the first one found.
        for _ in 0..runs {
            let _ = fs::remove_dir_all(&cache);
            let began = just_before_now();
            let step = build("time-brrrty-host.log", false);
            if !step.ok {
                if step.timed_out {
                    r.timed_out = Some("timing brrrty (host)".into());
                }
                break;
            }
            t.brrrty_host_ms.push(ms(&step));
            let Some(page) = &page else { continue };
            let kept = copy_as_is(&cache, &first);
            let written = written_since(&host, began);
            // A site that doesn't build with the edit has no time for it.
            if let Ok(step) = with_edit(page, || build("time-brrrty-edit.log", false))
                && step.ok
            {
                t.brrrty_edit_ms.push(ms(&step));
                let short = step.secs < DIRECT_UNDER.as_secs_f64();
                let Some(node) = node.as_deref().filter(|_| short && kept.is_ok()) else {
                    continue;
                };
                let log = "time-brrrty-edit-direct.log";
                if let Some(direct) = direct_build(page, node, &written, log, false) {
                    t.brrrty_edit_direct_ms.push(ms(&direct));
                }
            }
        }
        // Once more, not timed, with the phase trace on: the logs say where the time went, and why
        // a build after an edit ran the order check.
        if !t.brrrty_host_ms.is_empty() {
            let _ = fs::remove_dir_all(&cache);
            let began = just_before_now();
            build("time-brrrty-trace.log", true);
            if let Some(page) = page.as_ref().filter(|_| !t.brrrty_edit_ms.is_empty()) {
                let kept = copy_as_is(&cache, &first);
                let written = written_since(&host, began);
                let _ = with_edit(page, || build("time-brrrty-edit-trace.log", true));
                let direct = !t.brrrty_edit_direct_ms.is_empty() && kept.is_ok();
                if let Some(node) = node.as_deref().filter(|_| direct) {
                    let log = "time-brrrty-edit-direct-trace.log";
                    direct_build(page, node, &written, log, true);
                }
            }
        }
    });
    if let Err(e) = timed {
        println!("  warning: cannot time brrrty: {e}");
    }
    let _ = fs::remove_dir_all(&tmp);
    r.timing = Some(t);

    // 7. Files differ: see whether 11ty itself writes them the same each time.
    // Last, so the extra builds take no time from the timings.
    let Some(first) = r.compare.take() else {
        return;
    };
    let mut n = 0;
    let settled = compare_rebuilds(first, &reference, &actual, &d.outs, || {
        n += 1;
        let log = d.logs.join(format!("reference-again-{n}.log"));
        let (step, out) = if native {
            let step = native_eleventy(ctx, d, "_ref_again", &log, deadline);
            (step, d.outs.join("_ref_again"))
        } else {
            let dest = d.outs.join("_ref_again");
            fs::create_dir_all(&dest).ok()?;
            let image = r.node_image.as_deref()?;
            let step = docker_eleventy(ctx.root, d, &r.slug, image, &dest, &log, deadline);
            (step, dest.join("_ref"))
        };
        step.ok.then_some(out)
    });
    settle(r, settled);
}

/// Whether names in `dir` are case-sensitive.
fn case_sensitive(dir: &Path) -> bool {
    let probe = dir.join(".case-probe-Aa");
    if fs::write(&probe, b"").is_err() {
        return false;
    }
    let sensitive = !dir.join(".case-probe-aA").exists();
    let _ = fs::remove_file(probe);
    sensitive
}

fn compare(reference: &Path, actual: &Path, full: bool, work: &Path) -> Option<Compare> {
    let report = compare_dirs(reference, actual, &AllowList::empty()).ok()?;
    Some(summarize(&report, full, work))
}

/// The counts and names of `report`, which is also written to `work`.
fn summarize(report: &CompareReport, full: bool, work: &Path) -> Compare {
    let _ = fs::write(work.join("report.md"), report.to_markdown(200));
    let c = report.counts();
    let mut out = Compare {
        mode: if full { "full" } else { "partial" }.into(),
        identical: c.identical,
        equivalent: c.equivalent,
        different: c.different,
        missing: c.missing,
        extra: c.extra,
        ..Compare::default()
    };
    for f in &report.results {
        let p = f.path.display().to_string();
        let list = match f.outcome {
            Outcome::Different { .. } => &mut out.different_paths,
            Outcome::Missing => &mut out.missing_paths,
            Outcome::Extra => &mut out.extra_paths,
            _ => continue,
        };
        if list.len() < LISTED {
            list.push(p);
        }
    }
    out
}

/// How many more times 11ty builds a site whose files differ.
const REBUILDS: usize = 5;

/// How many times when the only files that differ are pictures.
const PICTURE_REBUILDS: usize = 10;

/// The pictures 11ty's own builds have written in more than one way, each
/// with the sizes it came in.
type Unstable = BTreeMap<PathBuf, BTreeSet<u64>>;

/// Whether an encoder wrote this file, which may not give the same bytes twice:
/// sharp's GIF encoder doesn't when it encodes several at once.
fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["avif", "gif", "jpeg", "jpg", "png", "webp"]
            .iter()
            .any(|p| e.eq_ignore_ascii_case(p))
    })
}

/// Adds the pictures that differ `between` two of 11ty's builds.
fn note_unstable(unstable: &mut Unstable, between: &CompareReport, builds: [&Path; 2]) {
    for f in &between.results {
        if matches!(f.outcome, Outcome::Different { .. }) && is_picture(&f.path) {
            let sizes = unstable.entry(f.path.clone()).or_default();
            sizes.extend(builds.iter().filter_map(|b| file_size(&b.join(&f.path))));
        }
    }
}

fn file_size(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().map(|m| m.len())
}

/// Counts as identical the pictures in `report` that 11ty doesn't write one
/// way, and gives their names. One more than 1% from every size 11ty wrote is
/// some other picture, not another encoding, and stays different.
fn accept_unstable(report: &mut CompareReport, actual: &Path, unstable: &Unstable) -> Vec<String> {
    let mut accepted = Vec::new();
    for f in &mut report.results {
        if !matches!(f.outcome, Outcome::Different { .. }) {
            continue;
        }
        let Some(sizes) = unstable.get(&f.path) else {
            continue;
        };
        let near = file_size(&actual.join(&f.path))
            .is_some_and(|n| sizes.iter().any(|&s| n.abs_diff(s) <= s / 100));
        if near {
            f.outcome = Outcome::Identical;
            accepted.push(f.path.display().to_string());
        }
    }
    accepted
}

/// 11ty's own builds of a site aren't always the same, so Brrrty's output is
/// compared with a few more of them. `rebuild` builds the reference again.
///
/// A page must be as one build wrote it. A picture that 11ty writes in more
/// than one way may be a way no build here got, and isn't counted.
fn compare_rebuilds(
    first: Compare,
    reference: &Path,
    actual: &Path,
    work: &Path,
    mut rebuild: impl FnMut() -> Option<PathBuf>,
) -> Compare {
    if first.different + first.missing + first.extra == 0 {
        return first;
    }
    // A picture may seldom vary: more builds when nothing else differs.
    let pictures_only = first.missing + first.extra == 0
        && first.different == first.different_paths.len()
        && first
            .different_paths
            .iter()
            .all(|p| is_picture(Path::new(p)));
    let builds = if pictures_only {
        PICTURE_REBUILDS
    } else {
        REBUILDS
    };
    let mut unstable = Unstable::new();
    for _ in 0..builds {
        let Some(again) = rebuild() else { break };
        let Ok(between) = compare_dirs(reference, &again, &AllowList::empty()) else {
            break;
        };
        note_unstable(&mut unstable, &between, [reference, &again]);
        // Each build is compared whole: a mix of two is one 11ty never wrote.
        let Ok(mut report) = compare_dirs(&again, actual, &AllowList::empty()) else {
            break;
        };
        let accepted = accept_unstable(&mut report, actual, &unstable);
        let c = report.counts();
        if c.equivalent + c.different + c.missing + c.extra > 0 {
            continue;
        }
        let mut matched = summarize(&report, first.mode == "full", work);
        let mut varies: BTreeSet<String> = between
            .results
            .iter()
            .filter(|f| !matches!(f.outcome, Outcome::Identical))
            .map(|f| f.path.display().to_string())
            .collect();
        varies.extend(accepted);
        matched.varies = varies.into_iter().take(LISTED).collect();
        return matched;
    }
    // No build matched. The pictures still aren't what differs.
    let Ok(mut report) = compare_dirs(reference, actual, &AllowList::empty()) else {
        return first;
    };
    let accepted = accept_unstable(&mut report, actual, &unstable);
    if accepted.is_empty() {
        return first;
    }
    let mut out = summarize(&report, first.mode == "full", work);
    out.varies = accepted.into_iter().take(LISTED).collect();
    out
}

/// Records the comparison the rebuilds settled on.
fn settle(r: &mut SiteResult, compare: Compare) {
    // 11ty's builds can differ in which files they write: count the one that
    // matched, which has each of Brrrty's files.
    let matched = compare.equivalent + compare.different + compare.missing + compare.extra == 0;
    if matched && !compare.varies.is_empty() {
        r.reference_files = Some(compare.identical);
    }
    r.compare = Some(compare);
}

/// Whether the site's 11ty config names `node_modules` (a passthrough copy
/// out of a package, usually), so the host copy needs the installed files.
fn config_mentions_node_modules(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    rd.filter_map(Result::ok).any(|e| {
        let n = e.file_name().to_string_lossy().to_string();
        let is_config = n.starts_with("eleventy.config.") || n.starts_with(".eleventy.");
        is_config && fs::read_to_string(e.path()).is_ok_and(|s| s.contains("node_modules"))
    })
}

/// Copy the installed `node_modules` from the volume to the host copy, as
/// plain files: Brrrty reads them for passthrough copies and runs nothing.
fn copy_node_modules(image: &str, d: &Dirs, host: &Path, slug: &str, limit: Duration) {
    let name = docker_name("nm", slug);
    let mut c = docker_run(&name, false);
    c.args(["--mount", &volume(&d.vol, "/work", true)])
        .args(["--mount", &mount(&d.work, "/out", false)])
        .args([
            image,
            "tar",
            "-C",
            "/work",
            "-cf",
            "/out/node_modules.tar",
            "node_modules",
        ]);
    if run(&mut c, limit, Some(&name), &d.logs.join("node-modules.log")).ok {
        let _ = Command::new("tar")
            .arg("-xf")
            .arg(d.work.join("node_modules.tar"))
            .arg("-C")
            .arg(host)
            .status();
    }
}

fn load_results(path: &Path) -> BTreeMap<String, SiteResult> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<SiteResult>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.slug.clone(), r))
        .collect()
}

fn save_results(path: &Path, order: &[String], results: &BTreeMap<String, SiteResult>) {
    let mut list: Vec<&SiteResult> = order.iter().filter_map(|s| results.get(s)).collect();
    for (slug, r) in results {
        if !order.contains(slug) {
            list.push(r);
        }
    }
    if let Ok(json) = serde_json::to_string_pretty(&list) {
        let _ = fs::write(path, json + "\n");
    }
}

/// `cargo xtask corpus-merge`: one results file from several, such as one
/// per CI job. A later file's entry for a site replaces an earlier one's.
/// With a site list, sites come in its order.
pub fn merge(inputs: &[PathBuf], list: Option<&Path>, out: &Path) -> Result<bool, String> {
    let mut results = BTreeMap::new();
    let mut seen = Vec::new();
    for input in inputs {
        let src = fs::read_to_string(input)
            .map_err(|e| format!("cannot read {}: {e}", input.display()))?;
        let list: Vec<SiteResult> = serde_json::from_str(&src)
            .map_err(|e| format!("bad results file {}: {e}", input.display()))?;
        for r in list {
            if !seen.contains(&r.slug) {
                seen.push(r.slug.clone());
            }
            results.insert(r.slug.clone(), r);
        }
    }
    let order = match list {
        Some(path) => {
            let src = fs::read_to_string(path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let list: SiteList = toml::from_str(&src).map_err(|e| format!("bad site list: {e}"))?;
            list.site.iter().map(|s| slug(&s.repo)).collect()
        }
        None => seen,
    };
    save_results(out, &order, &results);
    println!("{} sites in {}", results.len(), out.display());
    Ok(true)
}

fn build_release(root: &Path) -> Result<PathBuf, String> {
    let ok = Command::new("cargo")
        .args(["build", "--release", "-p", "brrrty"])
        .current_dir(root)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err("cargo build --release -p brrrty failed".into());
    }
    Ok(root.join("target/release/brrrty"))
}

pub fn run_corpus(root: &Path, opts: Options) -> Result<bool, String> {
    let src = fs::read_to_string(&opts.list)
        .map_err(|e| format!("cannot read {}: {e}", opts.list.display()))?;
    let list: SiteList = toml::from_str(&src).map_err(|e| format!("bad site list: {e}"))?;
    let mut sites: Vec<SiteEntry> = list
        .site
        .iter()
        .filter(|s| {
            opts.only.is_empty()
                || opts
                    .only
                    .iter()
                    .any(|o| *o == s.repo || *o == slug(&s.repo))
        })
        .cloned()
        .collect();
    if let Some(n) = opts.limit {
        sites.truncate(n);
    }
    if sites.is_empty() {
        return Err(format!(
            "no site in {} matches {:?}",
            opts.list.display(),
            opts.only
        ));
    }
    for s in &sites {
        if s.repo.split('/').count() != 2 || s.repo.contains("..") {
            return Err(format!("repo must be owner/name: {:?}", s.repo));
        }
        if let Some(c) = &s.commit
            && !is_commit(c)
        {
            return Err(format!("{}: commit must be 40 hex digits: {c:?}", s.repo));
        }
    }
    let runner = opts.runner.resolve();
    fs::create_dir_all(&opts.sites_dir)
        .map_err(|e| format!("cannot create {}: {e}", opts.sites_dir.display()))?;
    let sites_dir = opts
        .sites_dir
        .canonicalize()
        .map_err(|e| format!("cannot resolve {}: {e}", opts.sites_dir.display()))?;
    fs::create_dir_all(&opts.work_dir)
        .map_err(|e| format!("cannot create {}: {e}", opts.work_dir.display()))?;
    let work_dir = opts
        .work_dir
        .canonicalize()
        .map_err(|e| format!("cannot resolve {}: {e}", opts.work_dir.display()))?;
    fs::create_dir_all(&opts.output_dir)
        .map_err(|e| format!("cannot create {}: {e}", opts.output_dir.display()))?;
    let output_dir = opts
        .output_dir
        .canonicalize()
        .map_err(|e| format!("cannot resolve {}: {e}", opts.output_dir.display()))?;
    let opts = Options {
        sites_dir,
        work_dir,
        output_dir,
        ..opts
    };
    let brrrty = match &opts.brrrty {
        Some(b) if b.is_file() => b
            .canonicalize()
            .map_err(|e| format!("cannot resolve {}: {e}", b.display()))?,
        Some(b) => return Err(format!("no brrrty at {}", b.display())),
        None => build_release(root)?,
    };
    if let Some(l) = &opts.linux_brrrty
        && !l.is_file()
    {
        return Err(format!("no Linux brrrty at {}", l.display()));
    }
    let version = Command::new(&brrrty)
        .arg("--version")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let (offline, node) = if runner == Runner::Native {
        let node = Command::new("node")
            .arg("--version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .ok_or("--runner native needs `node` on PATH")?;
        let offline = unshare_works();
        println!(
            "runner: native, node {node}, 11ty builds {}",
            if offline {
                "offline"
            } else {
                "online (`unshare -rn` failed)"
            }
        );
        if !case_sensitive(&opts.output_dir) {
            println!(
                "warning: {} is case-insensitive, so output paths that differ only in case will merge",
                opts.output_dir.display()
            );
        }
        (offline, node)
    } else {
        (false, String::new())
    };
    let mut ctx = Ctx {
        root,
        opts: &opts,
        brrrty,
        version,
        pulled: Vec::new(),
        runner,
        offline,
        brrrty_offline: unshare_works(),
        node,
    };
    let order: Vec<String> = list.site.iter().map(|s| slug(&s.repo)).collect();
    let mut results = load_results(&opts.results);
    for (i, s) in sites.iter().enumerate() {
        println!("[{}/{}] {}", i + 1, sites.len(), s.repo);
        if let Some(want) = &s.node
            && runner == Runner::Native
            && !ctx
                .node
                .trim_start_matches('v')
                .starts_with(&format!("{want}."))
        {
            println!(
                "  warning: the list says node {want}, the host has {}",
                ctx.node
            );
        }
        let r = run_site(&mut ctx, s);
        println!("  {}", summary(&r));
        results.insert(r.slug.clone(), r);
        save_results(&opts.results, &order, &results);
    }
    if opts.remove_images {
        for image in &ctx.pulled {
            let _ = Command::new("docker")
                .args(["image", "rm", image])
                .stdout(Stdio::null())
                .status();
        }
    } else if !ctx.pulled.is_empty() {
        println!("pulled (not removed): {}", ctx.pulled.join(", "));
    }
    Ok(true)
}

fn summary(r: &SiteResult) -> String {
    let step = |s: &Option<Step>| match s {
        None => "-".to_string(),
        Some(s) if s.ok => format!("ok {:.1}s", s.secs),
        Some(s) if s.timed_out => "TIMEOUT".to_string(),
        Some(_) => "FAIL".to_string(),
    };
    let doctor = r.doctor.as_ref().map_or("-".into(), |d| {
        format!(
            "{}/{} pages{}",
            d.pages_building,
            d.pages_total,
            if d.builds { " (builds)" } else { "" }
        )
    });
    let cmp = r.compare.as_ref().map_or("-".into(), |c| {
        format!(
            "{} ident {} equiv {} diff {} miss {} extra ({})",
            c.identical, c.equivalent, c.different, c.missing, c.extra, c.mode
        )
    });
    let varies = match r.compare.as_ref().map_or(0, |c| c.varies.len()) {
        0 => String::new(),
        n => format!(" | 11ty's own builds vary in {n} files"),
    };
    format!(
        "install {} | 11ty {} | doctor {doctor} | {cmp}{varies} | {:.0}s",
        step(&r.install),
        step(&r.reference),
        r.secs
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step's time is a site's build time, set beside 11ty's, which the shell times to the
    /// millisecond: what the wait adds must not count.
    #[test]
    fn looking_whether_a_build_is_done_adds_under_one_percent() {
        for ms in [100, 400, 1000, 5000, 60_000] {
            let ran = Duration::from_millis(ms);
            assert!(
                next_look(ran) * 100 <= ran,
                "{:?} after {ran:?}",
                next_look(ran)
            );
        }
        assert!(next_look(Duration::ZERO) > Duration::ZERO);
    }

    #[test]
    fn both_native_builds_see_the_same_file_times() {
        let dir = std::env::temp_dir().join(format!("xtask-same-times-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let [clone, build, host] = ["clone", "build", "host"].map(|n| dir.join(n));
        fs::create_dir_all(clone.join("posts")).unwrap();
        fs::write(clone.join("posts/undated.md"), "Hi\n").unwrap();
        // File times are coarse: make a fresh file's differ from the clone's.
        std::thread::sleep(Duration::from_millis(50));
        fs::create_dir_all(&build).unwrap();
        assert!(native_trees(&clone, &build, &host));
        let times = |root: &Path| {
            let m = fs::metadata(root.join("posts/undated.md")).unwrap();
            // A page with no date is dated by its file's creation time.
            (m.created().unwrap(), m.modified().unwrap())
        };
        assert_eq!(times(&build), times(&host));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Brrrty's output against an 11ty whose builds alternate between `a` and
    /// `b`, `a` first: the result, and how often 11ty built again.
    fn against_alternating_11ty(brrrty: [&str; 2]) -> (Compare, usize) {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, pages: [&str; 2]| {
            let out = dir.path().join(name);
            fs::create_dir_all(&out).unwrap();
            fs::write(out.join("about.html"), pages[0]).unwrap();
            fs::write(out.join("index.html"), pages[1]).unwrap();
            fs::write(out.join("same.html"), "same").unwrap();
            out
        };
        let reference = write("_ref", ["a", "a"]);
        let actual = write("_brrrty", brrrty);
        let first = compare(&reference, &actual, true, dir.path()).unwrap();
        let mut builds = 0;
        let out = compare_rebuilds(first, &reference, &actual, dir.path(), || {
            builds += 1;
            let pages = if builds % 2 == 1 { "b" } else { "a" };
            Some(write("_ref_again", [pages, pages]))
        });
        (out, builds)
    }

    #[test]
    fn output_equal_to_another_11ty_build_is_identical_and_reported_as_varying() {
        let (c, builds) = against_alternating_11ty(["b", "b"]);
        assert_eq!((c.identical, c.different), (3, 0), "{c:?}");
        assert!(c.different_paths.is_empty(), "{c:?}");
        assert_eq!(c.varies, ["about.html", "index.html"]);
        assert_eq!(builds, 1);
    }

    /// A picture of 1,000 bytes, `n` telling one encoding of it from another.
    fn picture(n: u8) -> Vec<u8> {
        let mut bytes = vec![0; 1000];
        bytes[500] = n;
        bytes
    }

    /// Brrrty's files against an 11ty that writes `eleventy[0]` first and the
    /// rest as it builds again, the last of them from then on.
    fn against_11ty_builds(
        eleventy: &[&[(&str, Vec<u8>)]],
        brrrty: &[(&str, Vec<u8>)],
    ) -> (Compare, usize) {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, files: &[(&str, Vec<u8>)]| {
            let out = dir.path().join(name);
            let _ = fs::remove_dir_all(&out);
            fs::create_dir_all(&out).unwrap();
            for (file, bytes) in files {
                fs::write(out.join(file), bytes).unwrap();
            }
            out
        };
        let reference = write("_ref", eleventy[0]);
        let actual = write("_brrrty", brrrty);
        let first = compare(&reference, &actual, true, dir.path()).unwrap();
        let mut builds = 0;
        let out = compare_rebuilds(first, &reference, &actual, dir.path(), || {
            builds += 1;
            Some(write(
                "_ref_again",
                eleventy[builds.min(eleventy.len() - 1)],
            ))
        });
        (out, builds)
    }

    /// sharp can write an animated GIF a new way each time, so no 11ty build
    /// need ever give the bytes Brrrty got.
    #[test]
    fn a_picture_11ty_writes_in_more_than_one_way_is_not_different() {
        let build = |n| [("a.gif", picture(n)), ("same.html", b"same".to_vec())];
        let (c, builds) = against_11ty_builds(&[&build(1), &build(1), &build(2)], &build(3));
        assert_eq!((c.identical, c.different), (2, 0), "{c:?}");
        assert!(c.different_paths.is_empty(), "{c:?}");
        assert_eq!(c.varies, ["a.gif"]);
        assert_eq!(builds, 2);
    }

    #[test]
    fn a_picture_11ty_always_writes_one_way_is_different() {
        let (c, builds) =
            against_11ty_builds(&[&[("a.gif", picture(1))]], &[("a.gif", picture(2))]);
        assert_eq!((c.identical, c.different), (0, 1), "{c:?}");
        assert!(c.varies.is_empty(), "{c:?}");
        // A picture that seldom varies gets more builds to show it.
        assert_eq!(builds, PICTURE_REBUILDS);
    }

    #[test]
    fn a_picture_that_varies_is_not_counted_beside_a_page_that_differs() {
        let build = |gif, page: &str| [("a.gif", picture(gif)), ("a.html", page.into())];
        let (c, builds) =
            against_11ty_builds(&[&build(1, "page"), &build(2, "page")], &build(3, "wrong"));
        assert_eq!((c.identical, c.different), (1, 1), "{c:?}");
        assert_eq!(c.different_paths, ["a.html"]);
        assert_eq!(c.varies, ["a.gif"]);
        assert_eq!(builds, REBUILDS);
    }

    #[test]
    fn a_picture_far_from_the_size_of_any_11ty_wrote_is_different() {
        let (c, _) = against_11ty_builds(
            &[&[("a.gif", picture(1))], &[("a.gif", picture(2))]],
            &[("a.gif", vec![0; 500])],
        );
        assert_eq!((c.identical, c.different), (0, 1), "{c:?}");
    }

    #[test]
    fn a_matched_rebuild_sets_the_reference_file_count() {
        // The chart calls a site identical when `identical` is this count.
        let mut r = SiteResult {
            reference_files: Some(3),
            ..SiteResult::default()
        };
        let matched = Compare {
            identical: 2,
            varies: vec!["a.js".into()],
            ..Compare::default()
        };
        settle(&mut r, matched);
        assert_eq!(r.reference_files, Some(2));
    }

    #[test]
    fn a_mix_of_two_11ty_builds_is_different() {
        let (c, builds) = against_alternating_11ty(["a", "b"]);
        assert_eq!((c.identical, c.different), (2, 1), "{c:?}");
        assert_eq!(c.different_paths, ["index.html"]);
        assert!(c.varies.is_empty(), "{c:?}");
        assert_eq!(builds, REBUILDS);
    }

    /// One native corpus run in `dir`, on stand-ins for 11ty (the body of a
    /// script that writes to `out`) and Brrrty (shell that writes to `$2`), of
    /// a site that also has `files`. Gives the folder of the builds' outputs.
    fn stand_in_run(dir: &Path, eleventy: &str, brrrty: &str, files: &[(&str, &str)]) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let repo = dir.join("repo");
        let cmd = format!(
            "const fs = require('fs');\n\
             const out = process.argv.find((a) => a.startsWith('--output=')).slice(9);\n\
             fs.mkdirSync(out, {{ recursive: true }});\n\
             {eleventy}\n"
        );
        let own = [
            (
                "package.json",
                r#"{"devDependencies":{"@11ty/eleventy":"file:./stand-in"}}"#,
            ),
            (
                "stand-in/package.json",
                r#"{"name":"@11ty/eleventy","version":"3.0.0"}"#,
            ),
            ("stand-in/cmd.cjs", &cmd),
        ];
        for (name, text) in own.iter().chain(files) {
            let file = repo.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        let user = ["-c", "user.name=t", "-c", "user.email=t@t"];
        for args in [
            &["init", "-q"][..],
            &["add", "."],
            &[&user[..], &["commit", "-qm", "t"]].concat(),
        ] {
            let ok = Command::new("git").arg("-C").arg(&repo).args(args).status();
            assert!(ok.unwrap().success());
        }
        let stub = dir.join("brrrty");
        fs::write(
            &stub,
            format!(
                r#"#!/bin/sh
case "$1" in
  init)
    # As `brrrty init` does: a new package.json over the site's, and its config.
    echo '{{"devDependencies":{{"brrrty":"0.0.0"}}}}' > "$4/package.json.new"
    mv "$4/package.json.new" "$4/package.json"
    : > "$4/brrrty.config.rhai" ;;
  doctor) echo '{{"verdict":"ok","builds":true,"pages_total":1,"pages_building":1,"groups":[]}}' ;;
  build)
    while [ "$1" != --output ]; do shift; done
    mkdir -p "$2"
    {brrrty} ;;
esac
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        let list = dir.join("sites.toml");
        fs::write(
            &list,
            format!(
                "[[site]]\nrepo = \"o/a\"\nurl = \"file://{}\"\n",
                repo.display()
            ),
        )
        .unwrap();
        run_corpus(
            Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap(),
            Options {
                list,
                sites_dir: dir.join("sites"),
                work_dir: dir.join("work"),
                output_dir: dir.join("out"),
                results: dir.join("results.json"),
                brrrty: Some(stub),
                linux_brrrty: None,
                only: Vec::new(),
                limit: None,
                time_limit: Duration::from_secs(120),
                runs: 1,
                remove_images: false,
                keep_outputs: true,
                runner: Runner::Native,
            },
        )
        .unwrap();
        dir.join("out/o__a")
    }

    /// A site can print the folder it is built in, as a source map does.
    #[test]
    fn both_builds_run_in_the_same_project_folder() {
        let dir = tempfile::tempdir().unwrap();
        let out = stand_in_run(
            dir.path(),
            "fs.writeFileSync(`${out}/where.txt`, process.cwd());",
            r#"printf %s "$(pwd -P)" > "$2/where.txt""#,
            &[],
        );
        let wrote = |name: &str| fs::read_to_string(out.join(name).join("where.txt")).unwrap();
        assert_eq!(wrote("_ref"), wrote("_brrrty"));
    }

    /// A site can print its `package.json`, which `brrrty init` adds Brrrty to.
    #[test]
    fn both_builds_read_the_sites_own_package_json() {
        let dir = tempfile::tempdir().unwrap();
        let out = stand_in_run(
            dir.path(),
            "fs.copyFileSync('package.json', `${out}/register.js`);",
            r#"test -f brrrty.config.rhai && cp package.json "$2/register.js""#,
            &[],
        );
        let wrote = |name: &str| fs::read_to_string(out.join(name).join("register.js")).unwrap();
        assert_eq!(wrote("_brrrty"), wrote("_ref"));
    }

    #[test]
    fn a_page_with_front_matter_is_edited_before_one_without() {
        let dir = tempfile::tempdir().unwrap();
        let write = |rel: &str, text: &str| {
            let p = dir.path().join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let page = || {
            let p = page_to_edit(dir.path())?;
            Some(p.strip_prefix(dir.path()).unwrap().display().to_string())
        };
        // More of them than any folder of pages has.
        write("README.md", "read me\n");
        write("LICENSE.md", "a license\n");
        write("node_modules/a/b.md", "---\n---\n");
        write("_includes/b.md", "---\n---\n");
        assert_eq!(page(), None);
        write("src/one/index.md", "no front matter\n");
        assert_eq!(page().as_deref(), Some("src/one/index.md"));
        write("src/z.md", "---\ntitle: z\n---\n");
        assert_eq!(page().as_deref(), Some("src/z.md"));
    }

    /// A first build finds an empty cache folder, and the one after it the first one's cache and
    /// a page with one more line. The build that is compared is a first one too. The timed ones
    /// are run the way people run them: by an npm script, through the npm package's launcher. One
    /// more after an edit calls the binary itself, to tell what the launcher adds.
    #[test]
    fn first_builds_and_builds_after_an_edit_are_timed_apart() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("builds.txt");
        let eleventy = dir.path().join("eleventy.txt");
        stand_in_run(
            dir.path(),
            &format!(
                "fs.writeFileSync(`${{out}}/a.txt`, 'a');\n\
                 fs.appendFileSync({:?}, `${{process.env.npm_lifecycle_event || 'direct'}}\\n`);",
                eleventy.to_string_lossy()
            ),
            &format!(
                r#"printf a > "$2/a.txt"; mkdir -p "$XDG_CACHE_HOME"; echo x >> "$XDG_CACHE_HOME/seen"
    echo "$(grep -c x "$XDG_CACHE_HOME/seen") $(grep -c more posts/a.md) ${{npm_lifecycle_event:-direct}}${{BRRRTY_LAUNCHER_PID:+ launcher}}" >> {}"#,
                sh_quote(&log.to_string_lossy())
            ),
            &[
                ("README.md", "read me\n"),
                ("about.md", "---\ntitle: x\n---\n"),
                ("posts/a.md", "---\ntitle: a\n---\n"),
                ("posts/b.md", "---\ntitle: b\n---\n"),
            ],
        );
        let builds = fs::read_to_string(log).unwrap();
        // The compared build, a timed first one, the two after an edit, and those three traced.
        // The number is how many builds the cache folder has seen: the direct call finds what the
        // first build left, as the npm one did, and nothing that one found out.
        assert_eq!(
            builds,
            "1 0 direct\n\
             1 0 brrrty launcher\n\
             2 1 brrrty launcher\n\
             2 1 direct\n\
             1 0 brrrty launcher\n\
             2 1 brrrty launcher\n\
             2 1 direct\n"
        );
        // 11ty's compared build, and its timed one from an npm script too.
        assert_eq!(fs::read_to_string(eleventy).unwrap(), "direct\neleventy\n");
        let results = fs::read_to_string(dir.path().join("results.json")).unwrap();
        let results: Vec<SiteResult> = serde_json::from_str(&results).unwrap();
        let t = results[0].timing.as_ref().unwrap();
        assert_eq!((t.brrrty_host_ms.len(), t.brrrty_edit_ms.len()), (1, 1));
        assert_eq!(t.brrrty_edit_direct_ms.len(), 1);
    }

    /// The cache the first build left goes with the files it wrote into the project: a build after an edit
    /// that finds one another build wrote runs the order check again.
    #[test]
    fn both_builds_after_an_edit_find_the_files_the_first_one_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("found.txt");
        stand_in_run(
            dir.path(),
            "fs.writeFileSync(`${out}/a.txt`, 'a');",
            &format!(
                r#"printf a > "$2/a.txt"; mkdir -p "$XDG_CACHE_HOME"; echo x >> "$XDG_CACHE_HOME/seen"
    seen=$(grep -c x "$XDG_CACHE_HOME/seen"); test $seen = 1 || cat tools/index.json >> {}
    mkdir -p tools; echo "by build $seen" > tools/index.json"#,
                sh_quote(&log.to_string_lossy())
            ),
            &[("posts/a.md", "---\ntitle: a\n---\n")],
        );
        // Timed, then traced: through the launcher, and the binary itself.
        assert_eq!(fs::read_to_string(log).unwrap(), "by build 1\n".repeat(4));
    }

    /// With seeded `crypto` both builds make up the same names for temporary
    /// folders, and the second must not find the first one's.
    #[test]
    fn each_build_starts_with_an_empty_temporary_folder() {
        let dir = tempfile::tempdir().unwrap();
        let name = format!("made{}", dir.path().file_name().unwrap().display());
        let out = stand_in_run(
            dir.path(),
            &format!(
                "const tmp = require('os').tmpdir();\n\
                 fs.mkdirSync(`${{tmp}}/{name}`);\n\
                 fs.writeFileSync(`${{out}}/tmp.txt`, tmp);"
            ),
            &format!(
                r#"tmp="${{TMPDIR:-/tmp}}"; mkdir "$tmp/{name}" && printf %s "$tmp" > "$2/tmp.txt""#
            ),
            &[],
        );
        let wrote = |name: &str| {
            fs::read_to_string(out.join(name).join("tmp.txt"))
                .unwrap_or_else(|_| panic!("{name} could not make its temporary folder"))
        };
        assert_eq!(wrote("_ref"), wrote("_brrrty"));
    }

    /// Brrrty's worker makes nanoid draw each id's bytes by itself, so 11ty
    /// must run a nanoid that does too.
    #[test]
    fn both_builds_run_a_nanoid_without_its_pool() {
        let dir = tempfile::tempdir().unwrap();
        let nanoid = "const POOL_SIZE_MULTIPLIER = 128\n\
             if (!pool || pool.length < bytes) {\n\
             pool = Buffer.allocUnsafe(bytes * POOL_SIZE_MULTIPLIER)\n}\n";
        // Packed, since npm only links to a folder and never copies it.
        let (repo, package) = (dir.path().join("repo"), dir.path().join("package"));
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"name":"nanoid","version":"5.0.0"}"#,
        )
        .unwrap();
        fs::write(package.join("index.js"), nanoid).unwrap();
        let packed = Command::new("tar")
            .arg("-czf")
            .arg(repo.join("nanoid.tgz"))
            .arg("-C")
            .arg(dir.path())
            .arg("package")
            .status();
        assert!(packed.unwrap().success());
        let out = stand_in_run(
            dir.path(),
            "fs.copyFileSync('node_modules/nanoid/index.js', `${out}/nanoid.txt`);",
            r#"cp node_modules/nanoid/index.js "$2/nanoid.txt""#,
            &[(
                "package.json",
                r#"{"devDependencies":{"@11ty/eleventy":"file:./stand-in","nanoid":"file:./nanoid.tgz"}}"#,
            )],
        );
        let ran = |name: &str| fs::read_to_string(out.join(name).join("nanoid.txt")).unwrap();
        assert!(!ran("_ref").contains("= 128"), "{}", ran("_ref"));
        assert_eq!(ran("_ref"), ran("_brrrty"));
    }

    #[test]
    fn both_builds_write_to_the_same_output_path() {
        let dir = tempfile::tempdir().unwrap();
        let outs = dir.path();
        let mut seen = Vec::new();
        for name in ["_ref", "_brrrty"] {
            // A site that prints where it was built, as a template can.
            let step = build_into(outs, name, |out| {
                seen.push(out.to_path_buf());
                fs::create_dir_all(out).unwrap();
                fs::write(out.join("index.html"), out.display().to_string()).unwrap();
                Step {
                    ok: true,
                    ..Step::default()
                }
            });
            assert!(step.ok, "{step:?}");
        }
        assert_eq!(seen[0], seen[1]);
        let page = |name: &str| fs::read_to_string(outs.join(name).join("index.html")).unwrap();
        assert_eq!(page("_ref"), page("_brrrty"));
    }

    /// The timed 11ty and Brrrty commands, run on stand-ins for both that
    /// write down the conditions they were given.
    #[test]
    fn timed_builds_leave_math_random_unseeded_on_both_sides() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let site = dir.path().join("site");
        let bin = site.join("node_modules/@11ty/eleventy");
        fs::create_dir_all(&bin).unwrap();
        let seen = |name: &str| fs::read_to_string(site.join(name)).unwrap();
        fs::write(
            bin.join("cmd.cjs"),
            "const { SOURCE_DATE_EPOCH: e, BRRRTY_JS_RANDOM_SEED: s = 'none' } = process.env;\n\
             const fs = require('fs');\n\
             fs.appendFileSync('eleventy.txt', `clock=${e} seed=${s}\\n`);\n\
             fs.appendFileSync('draws.txt', `${Math.random()}\\n`);\n",
        )
        .unwrap();
        let stub = dir.path().join("brrrty");
        fs::write(
            &stub,
            "#!/bin/sh\necho \"clock=$SOURCE_DATE_EPOCH seed=${BRRRTY_JS_RANDOM_SEED-none}\" >> brrrty.txt\n",
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();

        let shims = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let npm = dir.path().join("npm");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        npm_project(root, &stub, &eleventy_script("", &shims), &npm).unwrap();
        let mut eleventy = Command::new("sh");
        let ok = bare_env(&mut eleventy)
            .args(["-c", &timed_eleventy_npm(2, &npm)])
            .env("T", dir.path().join("t"))
            .current_dir(&site)
            .status()
            .unwrap();
        assert!(ok.success());
        for _ in 0..2 {
            let cache = dir.path().join("cache");
            let ok = timed_brrrty(&npm, false, &dir.path().join("t"), &site, &cache)
                .status()
                .unwrap();
            assert!(ok.success());
        }
        assert_eq!(seen("eleventy.txt"), seen("brrrty.txt"));
        assert!(seen("eleventy.txt").contains("seed=none"));
        // Not just the variable: 11ty's draws are the real ones.
        let draws = seen("draws.txt");
        let draws: Vec<&str> = draws.lines().collect();
        assert_ne!(draws[0], draws[1]);
    }

    #[test]
    fn both_builds_see_the_same_git_state() {
        let dir = tempfile::tempdir().unwrap();
        let [clone, build, host] = ["clone", "build", "host"].map(|n| dir.path().join(n));
        fs::create_dir_all(&clone).unwrap();
        fs::write(clone.join("package.json"), "{}\n").unwrap();
        fs::write(clone.join("package-lock.json"), "{}\n").unwrap();
        fs::write(clone.join(".gitignore"), "node_modules\n").unwrap();
        let git = |root: &Path, args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        git(&clone, &["init", "-q"]);
        git(&clone, &["add", "."]);
        git(&clone, &["commit", "-qm", "site"]);
        assert!(native_trees(&clone, &build, &host));
        let status = |root: &Path| git(root, &["status", "--porcelain", "-uall"]);
        // As `brrrty init` does in Brrrty's tree: a changed tracked file, and new ones.
        fs::remove_file(host.join("package.json")).unwrap();
        fs::write(host.join("package.json"), "{\"devDependencies\":{}}\n").unwrap();
        fs::write(host.join("brrrty.config.rhai"), "// ported\n").unwrap();
        fs::write(host.join("new [1].js"), "\n").unwrap();

        same_git_state(&build, &git_status(&build).unwrap(), &host).unwrap();
        assert_eq!(status(&host), "");
        git(&host, &["diff", "--quiet", "HEAD"]);
        // Only git's view changed: Brrrty still reads what init wrote.
        assert!(
            fs::read_to_string(host.join("package.json"))
                .unwrap()
                .contains("devDependencies")
        );
        assert!(host.join("brrrty.config.rhai").is_file());

        // An install that rewrote the lockfile and left a file made 11ty's tree dirty.
        fs::remove_file(build.join("package-lock.json")).unwrap();
        fs::write(build.join("package-lock.json"), "{\"v\":3}\n").unwrap();
        fs::write(build.join("installed.txt"), "\n").unwrap();
        let theirs = git_status(&build).unwrap();
        // What 11ty's build writes afterwards isn't handed to Brrrty.
        fs::write(build.join("generated.css"), "\n").unwrap();
        same_git_state(&build, &theirs, &host).unwrap();
        fs::remove_file(build.join("generated.css")).unwrap();
        assert!(!host.join("generated.css").exists());
        assert_eq!(status(&host), status(&build));
        // The clone the trees are linked to is untouched.
        assert_eq!(
            fs::read_to_string(clone.join("package-lock.json")).unwrap(),
            "{}\n"
        );
        assert_eq!(status(&clone), "");
    }

    #[test]
    fn a_file_the_reference_wrote_into_is_restored_for_brrrty() {
        let dir = std::env::temp_dir().join(format!("xtask-restore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let [clone, build, host] = ["clone", "build", "host"].map(|n| dir.join(n));
        fs::create_dir_all(&clone).unwrap();
        fs::write(clone.join("data.json"), "committed\n").unwrap();
        fs::write(clone.join("page.md"), "Hi\n").unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .arg("-C")
                .arg(&clone)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "site"]);
        assert!(native_trees(&clone, &build, &host));
        let before = file_stamps(&clone);
        // As a data file's `writeFileSync` does.
        fs::write(build.join("data.json"), "written by the build\n").unwrap();
        restore_written(&clone, &host, &before).unwrap();
        let read = |p: &Path| fs::read_to_string(p).unwrap();
        assert_eq!(read(&host.join("data.json")), "committed\n");
        assert_eq!(read(&clone.join("data.json")), "committed\n");
        assert_eq!(read(&build.join("data.json")), "written by the build\n");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keep_reference_copies_only_matching_pages() {
        let dir = tempfile::tempdir().unwrap();
        let (refd, out) = (dir.path().join("ref"), dir.path().join("out"));
        fs::create_dir_all(refd.join("blog/post-a")).unwrap();
        fs::write(refd.join("blog/post-a/index.html"), "A").unwrap();
        fs::write(refd.join("index.html"), "home").unwrap();
        keep_reference(&refd, &out, "post-a, nothing-here");
        assert_eq!(
            fs::read_to_string(out.join("blog/post-a/index.html")).unwrap(),
            "A"
        );
        assert!(!out.join("index.html").exists());
        keep_reference(&refd, &dir.path().join("none"), "");
        assert!(!dir.path().join("none").exists());
    }

    #[test]
    fn write_order_lists_files_oldest_first() {
        let dir = std::env::temp_dir().join(format!("brrrty-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH;
        for (name, secs) in [("b.html", 20), ("sub/a.html", 10), ("c.html", 30)] {
            let f = fs::File::create(dir.join(name)).unwrap();
            f.set_modified(t + std::time::Duration::from_secs(secs))
                .unwrap();
        }
        assert_eq!(write_order(&dir), "sub/a.html\nb.html\nc.html\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn site_dir_and_pnpm_are_chosen() {
        let list: SiteList = toml::from_str(
            "[[site]]\nrepo = \"o/a\"\ndir = \"packages/web\"\n[[site]]\nrepo = \"o/b\"\ndir = \"../x\"\n[[site]]\nrepo = \"o/c\"\n",
        )
        .unwrap();
        assert_eq!(list.site[0].sub().unwrap(), Path::new("packages/web"));
        assert!(list.site[1].sub().is_err());
        assert_eq!(list.site[2].sub().unwrap(), Path::new(""));

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(Installer::choose(root), Installer::NpmInstall);
        fs::write(root.join("pnpm-lock.yaml"), "").unwrap();
        assert_eq!(Installer::choose(root), Installer::Pnpm);
        assert!(install_script(Installer::Pnpm).contains("pn install --frozen-lockfile"));
        fs::write(root.join("package-lock.json"), "{}").unwrap();
        assert_eq!(Installer::choose(root), Installer::NpmCi);
    }

    #[test]
    fn reference_flags_come_from_the_build_script() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(reference_flags(root), "");
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"scripts":{"build":"eleventy --config sub/eleventy.config.js --input=sub dir"},"devDependencies":{"@11ty/eleventy":"^3.0.0"}}"#,
        )
        .unwrap();
        assert_eq!(
            reference_flags(root),
            " --config='sub/eleventy.config.js' --input='sub'"
        );
    }

    #[test]
    fn slugs_and_docker_names() {
        assert_eq!(slug("Owner/Repo.site"), "Owner__Repo.site");
        assert_eq!(
            docker_name("ref", "Owner__Repo.site"),
            "brrrty-corpus-ref-owner__repo.site"
        );
    }

    #[test]
    fn commits_are_full_hex_ids() {
        assert!(is_commit("39ce2706c2a48b99868dda2c41f881077f683b70"));
        assert!(!is_commit("39ce270"));
        assert!(!is_commit("--upload-pack=x-----------------------------"));
    }

    #[test]
    fn merge_keeps_the_list_order() {
        let d = std::env::temp_dir().join(format!("xtask-corpus-merge-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let one = |repo: &str| SiteResult {
            slug: slug(repo),
            repo: repo.into(),
            ..SiteResult::default()
        };
        fs::write(
            d.join("b.json"),
            serde_json::to_string(&[one("o/b")]).unwrap(),
        )
        .unwrap();
        fs::write(
            d.join("a.json"),
            serde_json::to_string(&[one("o/a")]).unwrap(),
        )
        .unwrap();
        fs::write(
            d.join("sites.toml"),
            "[[site]]\nrepo = \"o/a\"\n[[site]]\nrepo = \"o/b\"\n",
        )
        .unwrap();
        let out = d.join("all.json");
        merge(
            &[d.join("b.json"), d.join("a.json")],
            Some(&d.join("sites.toml")),
            &out,
        )
        .unwrap();
        let all: Vec<SiteResult> =
            serde_json::from_str(&fs::read_to_string(&out).unwrap()).unwrap();
        let slugs: Vec<&str> = all.iter().map(|r| r.slug.as_str()).collect();
        assert_eq!(slugs, ["o__a", "o__b"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn old_results_still_load() {
        let r: SiteResult = serde_json::from_str(
            r#"{"slug":"o__a","repo":"o/a","license":null,"commit":null,"branch":null,"node_image":null,"installer":null,"eleventy_version":null,"clone":null,"install":null,"reference":null,"reference_files":null,"init":null,"init_todos":[],"doctor":null,"doctor_error":null,"build":null,"compare":null,"timing":{"eleventy_docker_ms":[1],"brrrty_docker_ms":[],"brrrty_host_ms":[2]},"timed_out":null,"secs":0.0,"brrrty":"x"}"#,
        )
        .unwrap();
        assert!(r.timing.unwrap().eleventy_native_ms.is_empty());
        assert!(r.runner.is_none());
    }

    #[test]
    fn df_output() {
        let out = b"Filesystem 1K-blocks Used Available Use% Mounted on\noverlay 61234567 38000000 20971520 67% /\n";
        assert_eq!(df_free_gib(out), Some(20.0));
    }

    #[test]
    fn node_versions() {
        assert_eq!(node_major("20.11.1\n"), Some(20));
        assert_eq!(node_major("v22"), Some(22));
        assert_eq!(node_major("lts/iron"), Some(20));
        assert_eq!(node_major("lts/*"), Some(24));
        assert_eq!(node_major("node"), Some(24));
        assert_eq!(node_major("banana"), None);
    }

    #[test]
    fn todos_name_the_config_method() {
        let cfg = "// TODO: port this filter to Rhai with config.add_filter.\n// See https://x\n// eleventy.config.js, line 15:\n//       eleventyConfig.addFilter(\"shout\", (s) => s);\n\n// TODO: port this plugin.\n// See https://y\n// eleventy.config.js, lines 3-4:\n//   eleventyConfig.addPlugin(pluginThing, {\n//   });\n\n// TODO: port all of this file by hand: it has a parse error.\n// See https://z\n";
        let t = parse_todos(cfg);
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].why, "port this filter to Rhai with config.add_filter");
        assert_eq!(t[0].api.as_deref(), Some("addFilter"));
        assert_eq!(t[1].plugin.as_deref(), Some("pluginThing"));
        assert_eq!(t[2].api, None);
    }

    #[test]
    fn cause_keys() {
        let v: Value =
            serde_json::from_str(r#"{"kind":"template-language","extension":"11ty.js"}"#).unwrap();
        assert_eq!(cause_key(&v), "template-language: extension=11ty.js");
        let v: Value = serde_json::from_str(r#"{"kind":"follows"}"#).unwrap();
        assert_eq!(cause_key(&v), "follows");
        let v: Value =
            serde_json::from_str(r#"{"kind":"problem","code":"liquid-syntax","message":"x"}"#)
                .unwrap();
        assert_eq!(cause_family(&v), "problem: liquid-syntax");
    }

    #[test]
    fn build_times_only_count_clean_runs() {
        let d = std::env::temp_dir().join(format!("xtask-corpus-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let log = d.join("t.log");
        fs::write(
            &log,
            "BUILD_MS 120 rc=0\nnoise\nBUILD_MS 99 rc=1\nBUILD_MS 80 rc=0\n",
        )
        .unwrap();
        assert_eq!(build_ms(&log), [120, 80]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_slow_command_times_out() {
        let d = std::env::temp_dir().join(format!("xtask-corpus-to-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let mut c = Command::new("sleep");
        c.arg("5");
        let s = run(&mut c, Duration::from_millis(200), None, &d.join("log"));
        assert!(s.timed_out && !s.ok);
        assert!(s.secs < 4.0);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn split_run_keeps_stderr_out_of_the_stdout_log() {
        let d = std::env::temp_dir().join(format!("xtask-corpus-sp-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let mut c = Command::new("sh");
        c.args(["-c", "echo note >&2; echo '{}'"]);
        let (out, err) = (d.join("out"), d.join("err"));
        let s = run_to(&mut c, Duration::from_secs(5), None, &out, Some(&err));
        assert!(s.ok);
        assert_eq!(fs::read_to_string(&out).unwrap(), "{}\n");
        assert_eq!(fs::read_to_string(&err).unwrap(), "note\n");
        fs::remove_dir_all(&d).unwrap();
    }
}

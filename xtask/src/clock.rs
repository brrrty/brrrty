//! A frozen clock for both builds, through `SOURCE_DATE_EPOCH`.
//!
//! Brrrty reads the variable itself. 11ty runs under `node --require` with
//! `freeze-time.cjs`, which makes `Date.now()` and `new Date()` return it, so
//! a site that prints the build time gives the same bytes in both.

use std::path::{Path, PathBuf};

/// The preload script, also hashed into the reference stamp.
pub const SHIM: &str = include_str!("freeze-time.cjs");

/// The preload that seeds 11ty's `Math.random`, also hashed into the stamp.
pub const SEED_SHIM: &str = include_str!("seed-random.cjs");

/// The instant both compat builds run at: 2026-01-01T12:00:00Z. Noon, so the
/// date is the same in every time zone.
pub const COMPAT_EPOCH: u64 = 1_767_268_800;

/// What both builds seed JavaScript's `Math.random` with.
pub const RANDOM_SEED: u64 = 1;

/// What a pair of builds, 11ty's and Brrrty's, is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Build {
    /// The two outputs are compared.
    Compared,
    /// Only the time counts and the output is thrown away. `Math.random` isn't
    /// seeded: the seeded one reads a stack trace on every call, and that time
    /// is the harness's, not the site's.
    Timed,
}

/// One thing held the same in 11ty's build and Brrrty's. Each entry has both
/// sides' halves, so neither side can get a condition the other lacks.
struct Condition {
    /// The variable both sides read the value from.
    env: (&'static str, String),
    /// The script in `xtask/src` that applies it to 11ty, by `node --require`.
    preload: &'static str,
    /// What else tells Brrrty's Node worker to apply it.
    brrrty_switch: Option<(&'static str, &'static str)>,
}

impl Build {
    /// The only place that says which conditions a build runs under.
    fn conditions(self) -> Vec<Condition> {
        let clock = Condition {
            env: ("SOURCE_DATE_EPOCH", COMPAT_EPOCH.to_string()),
            preload: "freeze-time.cjs",
            brrrty_switch: Some(("BRRRTY_JS_FREEZE_CLOCK", "1")),
        };
        let random = Condition {
            env: ("BRRRTY_JS_RANDOM_SEED", RANDOM_SEED.to_string()),
            preload: "seed-random.cjs",
            brrrty_switch: None,
        };
        match self {
            Build::Compared => vec![clock, random],
            Build::Timed => vec![clock],
        }
    }

    /// The environment of 11ty's build.
    pub fn eleventy_env(self) -> Vec<(&'static str, String)> {
        self.conditions().into_iter().map(|c| c.env).collect()
    }

    /// The preloads of 11ty's build, from the folder `shims`.
    pub fn eleventy_preloads(self, shims: &Path) -> Vec<PathBuf> {
        self.conditions()
            .iter()
            .map(|c| shims.join(c.preload))
            .collect()
    }

    /// The environment of Brrrty's build.
    pub fn brrrty_env(self) -> Vec<(&'static str, String)> {
        self.conditions()
            .into_iter()
            .flat_map(|c| {
                let switch = c.brrrty_switch.map(|(k, v)| (k, v.to_string()));
                std::iter::once(c.env).chain(switch)
            })
            .collect()
    }
}

/// The local zone both compat builds run in. A zone with daylight saving
/// time exercises the local-date code, and it is the zone the first
/// references were made in.
pub const COMPAT_TZ: &str = "America/Chicago";

/// The locale both compat builds run in. Node's no-argument
/// `localeCompare` and `toLocaleString` follow it; Brrrty's ports are
/// en-US's.
pub const COMPAT_LOCALE: &str = "en_US.UTF-8";

/// A bare environment for a corpus build, shared by the 11ty reference and
/// Brrrty so the two sides cannot drift: nothing from the runner (tokens,
/// `GITHUB_*`, `CI`) reaches the site's JavaScript. Only what is needed to
/// find tools stays: `PATH` and `HOME`.
pub fn bare_env(cmd: &mut std::process::Command) -> &mut std::process::Command {
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", std::env::var_os("HOME").unwrap_or_default());
    pin_env(cmd)
}

/// Pins the zone and locale on a compat build's command.
pub fn pin_env(cmd: &mut std::process::Command) -> &mut std::process::Command {
    cmd.env("TZ", COMPAT_TZ).env("LC_ALL", COMPAT_LOCALE)
}

/// The command for a Brrrty build on the host: the zone, locale and clock
/// pinned. No preload: `BRRRTY_JS_FREEZE_CLOCK=1` makes the Node worker that
/// runs config JS freeze its own clock at `SOURCE_DATE_EPOCH`, and a preload
/// would make it walk the data files' values after every call (it can't vouch
/// they stay frozen). Only the harnesses set that switch; `SOURCE_DATE_EPOCH`
/// alone leaves JavaScript's clock live, as 11ty's is. `build` picks the
/// conditions, the same ones 11ty's side of the pair gets.
pub fn brrrty_build(brrrty: &Path, build: Build) -> std::process::Command {
    brrrty_build_in(brrrty, false, build)
}

/// `brrrty_build`, and with `offline` inside a network namespace with no
/// network (`unshare -rn`), where 11ty's reference builds run. A site's own
/// JavaScript in Brrrty's Node worker (eleventy-img fetching a remote image)
/// then fails as it does for 11ty, rather than succeeding and differing.
pub fn brrrty_build_in(brrrty: &Path, offline: bool, build: Build) -> std::process::Command {
    let mut c = brrrty_in(brrrty, offline);
    c.envs(build.brrrty_env());
    c
}

/// A `brrrty doctor` run: the same network as the builds. Doctor runs the site's
/// JavaScript too, so online it would fetch remote images into `.cache` (and write image
/// files), and the offline build after it would read them, rewriting tags 11ty kept.
pub fn brrrty_doctor_in(brrrty: &Path, offline: bool) -> std::process::Command {
    brrrty_in(brrrty, offline)
}

fn brrrty_in(brrrty: &Path, offline: bool) -> std::process::Command {
    let mut c = if offline {
        let mut c = std::process::Command::new("unshare");
        c.arg("-rn").arg(brrrty);
        c
    } else {
        std::process::Command::new(brrrty)
    };
    bare_env(&mut c);
    // Where Brrrty finds node, when the caller set it.
    if let Some(node) = std::env::var_os("BRRRTY_NODE") {
        c.env("BRRRTY_NODE", node);
    }
    // The phase trace, when the caller asked for it (a corpus run with `trace`).
    if let Some(trace) = std::env::var_os("BRRRTY_JS_TRACE") {
        c.env("BRRRTY_JS_TRACE", trace);
    }
    c
}

/// The preload script's path in the repo.
pub fn shim_path(root: &Path) -> PathBuf {
    shims_dir(root).join("freeze-time.cjs")
}

/// The folder in the repo with the preload scripts.
pub fn shims_dir(root: &Path) -> PathBuf {
    root.join("xtask").join("src")
}

/// `NODE_OPTIONS` that preload the shim into every Node process.
pub fn node_options(root: &Path) -> String {
    format!("--require \"{}\"", shim_path(root).display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compat_builds_pin_the_zone_and_locale() {
        let mut cmd = std::process::Command::new("true");
        pin_env(&mut cmd);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.contains(&("TZ".as_ref(), Some(COMPAT_TZ.as_ref()))));
        assert!(envs.contains(&("LC_ALL".as_ref(), Some(COMPAT_LOCALE.as_ref()))));
    }

    #[test]
    fn brrrty_builds_freeze_the_clock_without_a_node_preload() {
        let cmd = brrrty_build(Path::new("brrrty"), Build::Compared);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.iter().all(|(k, _)| *k != "NODE_OPTIONS"));
        assert!(envs.contains(&("SOURCE_DATE_EPOCH".as_ref(), Some("1767268800".as_ref()))));
        assert!(envs.contains(&("BRRRTY_JS_FREEZE_CLOCK".as_ref(), Some("1".as_ref()))));
    }

    #[test]
    fn both_builds_seed_math_random() {
        let shim = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/seed-random.cjs");
        let draw = || {
            let out = std::process::Command::new("node")
                .arg("--require")
                .arg(&shim)
                .args(["-p", "[Math.random(), Math.random()].join()"])
                .env("BRRRTY_JS_RANDOM_SEED", RANDOM_SEED.to_string())
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(draw(), draw());
        let cmd = brrrty_build(Path::new("brrrty"), Build::Compared);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.contains(&("BRRRTY_JS_RANDOM_SEED".as_ref(), Some("1".as_ref()))));
    }

    #[test]
    fn a_dependencys_draws_do_not_shift_the_sites() {
        // 11ty's own dependencies call `Math.random` as they load, which Brrrty never runs.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("dep.js"), "Math.random();\n").unwrap();
        std::fs::write(
            dir.path().join("site.js"),
            "module.exports = () => Math.random();\n",
        )
        .unwrap();
        let shim = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/seed-random.cjs");
        let draw = |script: &str| {
            let out = std::process::Command::new("node")
                .arg("--require")
                .arg(&shim)
                .args(["-p", script])
                .current_dir(dir.path())
                .env("BRRRTY_JS_RANDOM_SEED", RANDOM_SEED.to_string())
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(
            draw("require('./site.js')()"),
            draw("require('./dep.js'); require('./site.js')()")
        );
    }

    /// What `script` prints under the seed preload, run from `dir`.
    fn seeded_node(dir: &Path, script: &str) -> String {
        let shim = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/seed-random.cjs");
        let out = std::process::Command::new("node")
            .arg("--require")
            .arg(&shim)
            .args(["-e", script])
            .current_dir(dir)
            .env("BRRRTY_JS_RANDOM_SEED", RANDOM_SEED.to_string())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    #[test]
    fn the_worker_and_the_preload_seed_with_the_same_code() {
        let block = |text: &'static str| {
            let start = text.find("// seeded: start").unwrap();
            &text[start..text.find("// seeded: end").unwrap()]
        };
        let worker = include_str!("../../crates/brrrty-node/src/worker/main.mjs");
        assert_eq!(block(worker), block(SEED_SHIM));
    }

    #[test]
    fn both_builds_seed_crypto() {
        let dir = tempfile::tempdir().unwrap();
        // Every draw on its own line, the ESM import of `node:crypto` among them.
        std::fs::write(
            dir.path().join("draws.mjs"),
            "import c, { randomBytes, randomUUID } from 'node:crypto';\n\
             console.log(randomBytes(8).toString('hex'));\n\
             console.log(randomUUID());\n\
             console.log(c.randomFillSync(new Uint32Array(4), 1, 2).join());\n\
             console.log(c.getRandomValues(new Uint8Array(8)).join());\n\
             console.log(globalThis.crypto.getRandomValues(new Uint16Array(4)).join());\n\
             console.log(globalThis.crypto.randomUUID());\n\
             console.log(c.randomInt(5, 1000000));\n\
             randomBytes(8, (e, b) => console.log(b.toString('hex')));\n\
             c.randomFill(new Uint8Array(8), (e, b) => console.log(b.join()));\n\
             c.randomInt(1000000, (e, n) => console.log(n));\n",
        )
        .unwrap();
        let draw = || {
            let out = seeded_node(dir.path(), "import('./draws.mjs')");
            let mut lines: Vec<String> = out.lines().map(str::to_string).collect();
            // The callbacks may finish in any order.
            lines[7..].sort();
            lines
        };
        let first = draw();
        assert_eq!(first.len(), 10);
        assert_eq!(first, draw());
        // Seeded, not constant: the next draw of a place is another one.
        let twice = seeded_node(
            dir.path(),
            "const f = () => require('crypto').randomUUID(); console.log(f()); console.log(f())",
        );
        let ids: Vec<&str> = twice.lines().collect();
        assert_ne!(ids[0], ids[1]);
        assert_eq!(ids[0].len(), 36);
        assert_eq!(&ids[0][14..15], "4");
    }

    #[test]
    fn a_dependencys_crypto_draws_do_not_shift_the_sites() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("dep.js"),
            "require('crypto').randomBytes(3);\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("site.js"),
            "module.exports = () => require('crypto').randomBytes(8).toString('hex');\n",
        )
        .unwrap();
        assert_eq!(
            seeded_node(dir.path(), "console.log(require('./site.js')())"),
            seeded_node(
                dir.path(),
                "require('./dep.js'); console.log(require('./site.js')())"
            )
        );
    }

    /// On Node 22 a load hook of ours breaks a site that adds its own loader.
    #[test]
    fn the_preloads_add_no_module_hooks() {
        for shim in [SHIM, SEED_SHIM] {
            assert!(!shim.contains("registerHooks"));
        }
    }

    /// nanoid fills a pool for 128 ids and cuts each one from it. Brrrty's
    /// worker draws every id's bytes by itself (so ids don't follow the order
    /// of the calls), and 11ty's build must do the same to draw the same ones.
    #[test]
    fn nanoid_ids_follow_the_place_that_asks_for_them() {
        let dir = tempfile::tempdir().unwrap();
        let nanoid = dir.path().join("node_modules/nanoid");
        std::fs::create_dir_all(&nanoid).unwrap();
        std::fs::write(
            nanoid.join("index.js"),
            "const crypto = require('crypto');\n\
             const POOL_SIZE_MULTIPLIER = 128\n\
             let pool, poolOffset;\n\
             module.exports = (bytes = 8) => {\n\
               if (!pool || pool.length < bytes) {\n\
                 pool = Buffer.allocUnsafe(bytes * POOL_SIZE_MULTIPLIER)\n\
                 crypto.randomFillSync(pool); poolOffset = 0;\n\
               } else if (poolOffset + bytes > pool.length) {\n\
                 crypto.randomFillSync(pool); poolOffset = 0;\n\
               }\n\
               poolOffset += bytes;\n\
               return pool.subarray(poolOffset - bytes, poolOffset).toString('hex');\n\
             };\n",
        )
        .unwrap();
        for (file, name) in [("a.js", "a"), ("b.js", "b")] {
            std::fs::write(
                dir.path().join(file),
                format!("exports.{name} = () => require('nanoid')();\n"),
            )
            .unwrap();
        }
        let a_alone = seeded_node(dir.path(), "console.log(require('./a.js').a())");
        let a_second = seeded_node(
            dir.path(),
            "require('./b.js').b(); console.log(require('./a.js').a())",
        );
        assert_eq!(a_alone, a_second);
    }

    #[test]
    fn offline_brrrty_builds_run_in_a_network_namespace_with_the_same_env() {
        let cmd = brrrty_build_in(Path::new("/bin/brrrty"), true, Build::Compared);
        assert_eq!(cmd.get_program(), "unshare");
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, ["-rn", "/bin/brrrty"]);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.contains(&("SOURCE_DATE_EPOCH".as_ref(), Some("1767268800".as_ref()))));
        let online = brrrty_build_in(Path::new("/bin/brrrty"), false, Build::Compared);
        assert_eq!(online.get_program(), "/bin/brrrty");
    }

    #[test]
    fn offline_doctor_runs_in_a_network_namespace_so_it_leaves_no_fetch_cache() {
        // `brrrty doctor` runs the site's JavaScript, so eleventy-img fetches remote images
        // and writes `.cache`; the offline build then reads it and rewrites tags 11ty kept.
        let cmd = brrrty_doctor_in(Path::new("/bin/brrrty"), true);
        assert_eq!(cmd.get_program(), "unshare");
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, ["-rn", "/bin/brrrty"]);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.contains(&("TZ".as_ref(), Some(COMPAT_TZ.as_ref()))));
        let online = brrrty_doctor_in(Path::new("/bin/brrrty"), false);
        assert_eq!(online.get_program(), "/bin/brrrty");
    }

    #[test]
    fn brrrty_commands_carry_no_runner_variables() {
        use std::os::unix::fs::PermissionsExt;
        // A stand-in for `brrrty` that prints the environment it was given.
        let dir = std::env::temp_dir().join(format!("xtask-bare-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("brrrty");
        std::fs::write(&stub, "#!/bin/sh\nenv\n").unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: only this test touches these names, and they are removed again.
        unsafe { std::env::set_var("GITHUB_REPOSITORY", "o/corpus") };
        unsafe { std::env::set_var("ACTIONS_RUNTIME_TOKEN", "secret") };
        for mut cmd in [
            brrrty_build_in(&stub, false, Build::Compared),
            brrrty_doctor_in(&stub, false),
        ] {
            let out = cmd.output().unwrap();
            let env = String::from_utf8_lossy(&out.stdout);
            assert!(!env.contains("GITHUB_"), "{env}");
            assert!(!env.contains("ACTIONS_"), "{env}");
            assert!(env.contains("TZ=America/Chicago"), "{env}");
            assert!(env.contains("PATH="), "{env}");
        }
        unsafe { std::env::remove_var("GITHUB_REPOSITORY") };
        unsafe { std::env::remove_var("ACTIONS_RUNTIME_TOKEN") };
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_shim_is_in_the_repo_and_generic() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert_eq!(std::fs::read_to_string(shim_path(root)).unwrap(), SHIM);
        assert!(SHIM.contains("SOURCE_DATE_EPOCH"));
    }

    #[test]
    fn brrrty_doctor_ships_the_same_shim() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let shipped = root.join("crates/brrrty/src/doctor/freeze-time.cjs");
        assert_eq!(std::fs::read_to_string(shipped).unwrap(), SHIM);
    }
}

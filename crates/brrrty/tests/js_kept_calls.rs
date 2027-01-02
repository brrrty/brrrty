//! What a proven filter gave is kept in the user's cache folder, so the next build doesn't call it
//! again for the same arguments (#1766).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// How many different texts the page gives the filter.
const TEXTS: usize = 400;

fn has_node() -> bool {
    let has = Command::new("node")
        .args([
            "-p",
            "typeof require('node:module').registerHooks === 'function'",
        ])
        .output()
        .is_ok_and(|o| o.stdout.starts_with(b"true"));
    if !has {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node 22.15");
        eprintln!("skipped: no Node with module hooks on PATH");
    }
    has
}

struct Site {
    dir: tempfile::TempDir,
    cache: tempfile::TempDir,
}

impl Site {
    /// A site with the filter `mark`, which `config` defines, called once for each text.
    fn new(config: &str) -> Site {
        let site = Site {
            dir: tempfile::tempdir().unwrap(),
            cache: tempfile::tempdir().unwrap(),
        };
        site.config(config);
        site.write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
        site.write(
            "index.njk",
            &format!(
                "{{% for i in range(0, {TEXTS}) %}}{{{{ ('a&' + i) | mark | safe }}}}\n{{% endfor %}}"
            ),
        );
        site
    }

    fn write(&self, rel: &str, text: &str) {
        fs::write(self.dir.path().join(rel), text).unwrap();
    }

    fn config(&self, before: &str) {
        self.write(
            "eleventy.config.js",
            &format!("{before}\nmodule.exports = (c) => {{ c.addFilter('mark', mark); }};\n"),
        );
    }

    fn build(&self) -> (usize, Vec<String>) {
        self.build_with(&[])
    }

    fn run(&self, env: &[(&str, &str)]) -> Output {
        // A file written just before a build ends the record it makes: it may have been read before.
        std::thread::sleep(std::time::Duration::from_millis(40));
        Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(self.dir.path())
            .arg("build")
            .env("XDG_CACHE_HOME", self.cache.path())
            .env("BRRRTY_JS_TRACE", "1")
            .env("BRRRTY_JS_PROOF_MS", "0")
            .env_remove("BRRRTY_NODE")
            .envs(env.iter().copied())
            .output()
            .expect("run brrrty")
    }

    /// How many calls went to Node, and the lines of the page.
    fn build_with(&self, env: &[(&str, &str)]) -> (usize, Vec<String>) {
        let o = self.run(env);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{err}");
        let (_, end) = err
            .split_once("the pages' calls ended")
            .unwrap_or_else(|| panic!("{err}"));
        let calls = end
            .lines()
            .find_map(|l| l.strip_prefix("note:   call: ")?.split(' ').next())
            .map_or(0, |n| n.parse().unwrap());
        let page = fs::read_to_string(self.dir.path().join("_site/index.html")).unwrap();
        (calls, page.lines().map(str::to_string).collect())
    }

    fn kept(&self) -> Vec<PathBuf> {
        fs::read_dir(self.cache.path().join("brrrty/kept-calls"))
            .map(|d| d.map(|f| f.unwrap().path()).collect())
            .unwrap_or_default()
    }
}

/// Build with `before` twice, which keeps what its filter gives, then with `after`: that page has to
/// be the one a build without a cache writes.
fn changes(before: &str, after: &str) {
    let site = Site::new(before);
    let (first, _) = site.build();
    assert!(first >= TEXTS, "{first}");
    let (again, was) = site.build();
    assert!(again < 20, "kept nothing of {before}: {again}");
    site.config(after);
    let (_, now) = site.build();
    let (_, fresh) = Site::new(after).build();
    assert_eq!(now, fresh, "{after}");
    assert_ne!(now, was, "{after}");
}

#[test]
fn a_later_build_makes_no_call_an_earlier_one_made() {
    if !has_node() {
        return;
    }
    let site = Site::new("const mark = (s) => s.replace(/&/g, '&amp;');");
    let (first, page) = site.build();
    assert!(first >= TEXTS, "{first}");
    assert_eq!(page[7], "a&amp;7");
    let (second, again) = site.build();
    assert!(second < 20, "{second} calls");
    assert_eq!(again, page);

    // Only what is new is asked for.
    site.write(
        "other.md",
        "---\npermalink: other.txt\ntemplateEngineOverride: njk\n---\n{{ 'b&' | mark | safe }}",
    );
    let (third, _) = site.build();
    assert!(third > second && third < second + 20, "{third} calls");
    let other = || fs::read_to_string(site.dir.path().join("_site/other.txt")).unwrap();
    assert_eq!(other(), "b&amp;");
    let (fourth, _) = site.build();
    assert_eq!((fourth, other().as_str()), (second, "b&amp;"));
}

/// How many calls a proof is worth is a guess from how long they take, and a fast machine makes many of
/// them first. A build after an edit knows which functions were proven, and doesn't wait for it.
#[test]
fn a_filter_proven_before_is_proven_at_its_first_call() {
    if !has_node() {
        return;
    }
    // (A name from around it, so the proof isn't from its text alone.)
    let site = Site::new("const end = '!';\nconst mark = (s) => s + end;");
    let page = "{% for i in range(0, 4000) %}{{ ('a&' + i) | mark | safe }}\n{% endfor %}";
    site.write("index.njk", page);
    // One call saves 50 us at most, so this takes 100 of them.
    let env = [("BRRRTY_JS_PROOF_MS", "5")];
    let (first, page) = site.build_with(&env);
    assert!(first >= 4000, "{first}");
    let (second, again) = site.build_with(&env);
    assert!(second < 20, "{second} calls");
    assert_eq!(again, page);
}

/// One that gets what another filter gave isn't proven while the pages render, as it is called as often
/// either way. The next build needn't call it.
#[test]
fn a_filter_in_a_chain_is_proven_for_the_next_build() {
    if !has_node() {
        return;
    }
    let site = Site::new("const end = '!';\nconst mark = (s) => s + end;");
    site.write(
        "index.njk",
        &format!("{{% for i in range(0, {TEXTS}) %}}{{{{ ('a&' + i) | mark | mark | safe }}}}\n{{% endfor %}}"),
    );
    let env = [("BRRRTY_JS_PROOF_MS", "15")];
    let (first, page) = site.build_with(&env);
    assert!(first >= 2 * TEXTS, "{first}");
    assert_eq!(page[7], "a&7!!");
    let (second, again) = site.build_with(&env);
    assert!(second < 20, "{second} calls");
    assert_eq!(again, page);
}

/// One that can't be proven is only tried once.
#[test]
fn a_filter_that_cannot_be_proven_is_called_in_every_build() {
    if !has_node() {
        return;
    }
    let site = Site::new("let n = 0;\nconst mark = (s) => s + (n += 1, '!');");
    let (_, page) = site.build();
    for _ in 0..2 {
        let (calls, again) = site.build();
        assert!(calls >= TEXTS, "{calls} calls");
        assert_eq!(again, page);
    }
}

#[test]
fn every_kind_of_answer_comes_back_as_it_was() {
    if !has_node() {
        return;
    }
    let site = Site::new(
        "const mark = (s) => { const n = Number(s.slice(2)); return n % 5 === 0 ? n / 2 : n % 5 === 1 ? n > 9 : n % 5 === 2 ? null : n % 5 === 3 ? s : ''; };",
    );
    site.write(
        "index.njk",
        &format!("{{% for i in range(0, {TEXTS}) %}}{{% set v = ('a&' + i) | mark %}}{{{{ v }}}} {{{{ v === null }}}} {{{{ v === '' }}}} {{{{ v === true }}}}\n{{% endfor %}}"),
    );
    let (_, page) = site.build();
    let (second, again) = site.build();
    assert!(second < 20, "{second} calls");
    assert_eq!(again, page);
}

#[test]
fn a_filter_that_changed_is_called_again() {
    if !has_node() {
        return;
    }
    changes(
        "const mark = (s) => s + '!';",
        "const mark = (s) => s + '?';",
    );
}

#[test]
fn what_a_filter_reads_from_around_it_counts() {
    if !has_node() {
        return;
    }
    for (before, after) in [
        // A constant, by its value and its kind.
        (
            "const end = '1';\nconst mark = (s) => s + end;",
            "const end = '2';\nconst mark = (s) => s + end;",
        ),
        (
            "const one = 1;\nconst mark = (s) => s + (one + one);",
            "const one = '1';\nconst mark = (s) => s + (one + one);",
        ),
        // A helper, and what that one reads.
        (
            "const end = () => '1';\nconst mark = (s) => s + end();",
            "const end = () => '2';\nconst mark = (s) => s + end();",
        ),
        (
            "const last = '1';\nconst end = () => last;\nconst mark = (s) => s + end();",
            "const last = '2';\nconst end = () => last;\nconst mark = (s) => s + end();",
        ),
        // A table and a regex.
        (
            "const ends = { a: '1' };\nconst mark = (s) => s + ends.a;",
            "const ends = { a: '2' };\nconst mark = (s) => s + ends.a;",
        ),
        (
            "const has = /7$/;\nconst mark = (s) => s + (has.test(s) ? '!' : '');",
            "const has = /8$/;\nconst mark = (s) => s + (has.test(s) ? '!' : '');",
        ),
    ] {
        changes(before, after);
    }
}

/// The filter's text is the same, and so is all that the proof looks at around it.
#[test]
fn a_built_in_by_a_name_of_the_sites_own_counts() {
    if !has_node() {
        return;
    }
    let filter = "const mark = (s) => s + String(1);";
    let site = Site::new(&format!("const String = (n) => 'x' + n;\n{filter}"));
    site.build();
    site.build();
    site.config(&format!("const String = (n) => 'y' + n;\n{filter}"));
    assert_eq!(site.build().1[7], "a&7y1");
    site.config(filter);
    assert_eq!(site.build().1[7], "a&71");
}

/// The filter's text and all around it are the same, and each built-in it uses is still one of
/// JavaScript's own: another one.
#[test]
fn a_built_in_put_in_anothers_place_counts() {
    if !has_node() {
        return;
    }
    for (swap, filter) in [
        (
            "Math.round = Math.floor;",
            "const mark = (s) => Math.round(Number(s.slice(2)) + 0.5);",
        ),
        (
            "parseInt = parseFloat;",
            "const mark = (s) => s + parseInt('1.5');",
        ),
        (
            "Date.parse = Date.UTC;",
            "const mark = (s) => s + Date.parse('2024-02-01');",
        ),
        // (Not one of JavaScript's own, and the proof doesn't look at it.)
        (
            "const all = Object.getPrototypeOf(''[Symbol.iterator]());\nconst { next } = all;\nall.next = function () { const r = next.call(this); return r.value === '&' ? { value: '+', done: false } : r; };",
            "const mark = (s) => Array.from(s).join('');",
        ),
    ] {
        changes(filter, &format!("{swap}\n{filter}"));
    }
}

/// The same where it was done before any of Brrrty's code ran: `NODE_OPTIONS` names the file, not what
/// is in it.
#[test]
fn a_built_in_that_a_preload_changes_counts() {
    if !has_node() {
        return;
    }
    let site = Site::new("const mark = (s) => Math.round(Number(s.slice(2)) + 0.5);");
    let preload = site.dir.path().join("preload.cjs");
    let options = format!("--require={}", preload.display());
    let env = [("NODE_OPTIONS", options.as_str())];
    site.write("preload.cjs", "");
    assert_eq!(site.build_with(&env).1[7], "8");
    site.build_with(&env);
    site.write("preload.cjs", "Math.round = Math.floor;");
    assert_eq!(site.build_with(&env).1[7], "7");
}

#[test]
fn a_member_the_site_adds_to_every_object_counts() {
    if !has_node() {
        return;
    }
    let filter = "const ends = { a: 1 };\nconst mark = (s) => s + ends[s];";
    let site = Site::new(filter);
    site.build();
    site.build();
    site.config(&format!("Object.prototype['a&7'] = 'mine';\n{filter}"));
    assert_eq!(site.build().1[7], "a&7mine");
}

#[test]
fn the_time_zone_counts() {
    if !has_node() {
        return;
    }
    let site = Site::new("const mark = (s) => new Date(Number(s.slice(2)) * 36e5).getHours();");
    let (_, utc) = site.build_with(&[("TZ", "UTC")]);
    let (second, again) = site.build_with(&[("TZ", "UTC")]);
    assert!(second < 20, "{second} calls");
    assert_eq!((again[0].as_str(), &again), ("0", &utc));
    let (_, tokyo) = site.build_with(&[("TZ", "Asia/Tokyo")]);
    assert_eq!(tokyo[0], "9");
}

/// An answer for a `Date` goes by the time zone, also where it is one from an earlier build: a zone that
/// changes while pages render stops the build, as it does without such answers.
#[test]
fn a_zone_that_changes_after_a_kept_answer_for_a_date_stops_the_build() {
    if !has_node() {
        return;
    }
    let site = Site::new("");
    site.write(
        "eleventy.config.js",
        "module.exports = (c) => {
  c.addFilter('mark', (d, i) => d.getHours() + '-' + i);
  c.addFilter('zone', (z) => { process.env.TZ = z; return z; });
};
",
    );
    let page = |zone: &str| {
        let text = format!(
            "---\ndate: 2024-01-02\n---\n{{% for i in range(0, {TEXTS}) %}}{{{{ page.date | mark(i) }}}}\n{{% endfor %}}{{{{ '{zone}' | zone }}}}"
        );
        site.write("index.njk", &text);
    };
    page("UTC");
    let utc = [("TZ", "UTC")];
    site.build_with(&utc);
    let (second, _) = site.build_with(&utc);
    assert!(second < 20, "{second} calls");
    page("Asia/Tokyo");
    let o = site.run(&utc);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{err}");
    assert!(err.contains("process.env.TZ"), "{err}");
}

#[test]
fn a_damaged_file_is_not_used() {
    if !has_node() {
        return;
    }
    let site = Site::new("const mark = (s) => s.replace(/&/g, '&amp;');");
    let (_, page) = site.build();
    let files = site.kept();
    assert_eq!(files.len(), 1);
    let whole = fs::read(&files[0]).unwrap();
    let mut changed = whole.clone();
    // The last of an answer's text: a digit.
    *changed.last_mut().unwrap() ^= 1;
    for bytes in [
        &changed[..],
        &whole[..whole.len() - 1],
        &vec![0; whole.len()],
        &[],
    ] {
        fs::write(&files[0], bytes).unwrap();
        let (calls, again) = site.build();
        assert!(calls >= TEXTS, "{calls}");
        assert_eq!(again, page);
    }
}

#[test]
fn a_few_calls_are_not_kept() {
    if !has_node() {
        return;
    }
    let site = Site::new("const mark = (s) => s + '!';");
    site.write("index.njk", "{{ 'a' | mark }}\n");
    site.build();
    assert_eq!(site.kept(), Vec::<PathBuf>::new());
}

/// The cache is in the project only where `XDG_CACHE_HOME` says so.
#[test]
fn nothing_is_kept_in_the_project() {
    if !has_node() {
        return;
    }
    let site = Site::new("const mark = (s) => s + '!';");
    let inside: &Path = &site.dir.path().join("cache");
    site.build_with(&[("XDG_CACHE_HOME", inside.to_str().unwrap())]);
    assert!(!inside.join("brrrty/kept-calls").exists());
}

/// The parts of Luxon that the filter below uses, in the shape of its own file.
const LUXON: &str = r#"const DATE_MED = { month: "short" };
let now = () => Date.now(), defaultZone = "system", defaultLocale = null;
class Settings {
  static get now() { return now; }
  static get defaultZone() { return defaultZone; }
  static get defaultLocale() { return defaultLocale; }
  static set defaultLocale(l) { defaultLocale = l; }
}
class DateTime {
  constructor(ts) { this.ts = ts; }
  static now() { return new DateTime(Settings.now()); }
  static get DATE_MED() { return DATE_MED; }
  static fromISO(text) { Settings.now(); return new DateTime(Date.parse(text)); }
  toISO() { return new Date(this.ts).toISOString(); }
  toISODate() { return this.toISO().slice(0, 10); }
  toLocaleString(format) { return `${format.month} ${new Date(this.ts).getUTCFullYear()}`; }
  toFormat(format) { return `${format}:${new Date(this.ts).toISOString().slice(0, 16)}:${Settings.defaultLocale}`; }
}
exports.DateTime = DateTime;
exports.Settings = Settings;
"#;

#[test]
fn what_a_luxon_filter_gives_follows_luxon_too() {
    if !has_node() {
        return;
    }
    let filter = "const { DateTime } = require('luxon');\nconst mark = (s) => s === 'now' ? DateTime.now().ts : DateTime.fromISO(s).toFormat('y');";
    let site = Site::new(filter);
    let luxon = site.dir.path().join("node_modules/luxon");
    fs::create_dir_all(luxon.join("build/node")).unwrap();
    let write = |text: &str| fs::write(luxon.join("build/node/luxon.js"), text).unwrap();
    fs::write(
        luxon.join("package.json"),
        r#"{"name":"luxon","version":"3.7.2","main":"build/node/luxon.js"}"#,
    )
    .unwrap();
    write(LUXON);
    site.write("package.json", r#"{"type":"commonjs"}"#);
    site.write(
        "index.njk",
        &format!("{{% for i in range(0, {TEXTS}) %}}{{{{ ((1700 + i) ~ '-05-06') | mark }}}}\n{{% endfor %}}{{{{ 'now' | mark }}}}"),
    );
    let (first, page) = site.build();
    assert!(first >= TEXTS, "{first}");
    assert_eq!(page[324], "y:2024-05-06T00:00:null");
    let (second, again) = site.build();
    assert!(second < 20, "{second} calls");
    assert_eq!(again[..TEXTS], page[..TEXTS]);
    // The time now is another one.
    let now = |page: &[String]| page[TEXTS].parse::<u64>().unwrap();
    assert!(now(&again) > now(&page), "{} {}", now(&again), now(&page));

    site.config(&format!(
        "require('luxon').Settings.defaultLocale = 'fr';\n{filter}"
    ));
    assert_eq!(site.build().1[324], "y:2024-05-06T00:00:fr");
    site.config(filter);
    // A patched Luxon keeps its version.
    write(&LUXON.replace("slice(0, 16)", "slice(0, 10)"));
    assert_eq!(site.build().1[324], "y:2024-05-06:null");
}

/// A site whose filter `mark` uses `LUXON`, given 400 dates: it is kept after the second build.
fn luxon_site(filter: &str) -> Site {
    let site = Site::new(filter);
    let luxon = site.dir.path().join("node_modules/luxon");
    fs::create_dir_all(luxon.join("build/node")).unwrap();
    fs::write(luxon.join("build/node/luxon.js"), LUXON).unwrap();
    fs::write(
        luxon.join("package.json"),
        r#"{"name":"luxon","version":"3.7.2","main":"build/node/luxon.js"}"#,
    )
    .unwrap();
    site.write("package.json", r#"{"type":"commonjs"}"#);
    site.write(
        "index.njk",
        &format!("{{% for i in range(0, {TEXTS}) %}}{{{{ ((1700 + i) ~ '-05-06') | mark }}}}\n{{% endfor %}}"),
    );
    site
}

const PRESET: &str = "const { DateTime } = require('luxon');\nconst mark = (s) => DateTime.fromISO(s).toLocaleString(DateTime.DATE_MED);";
const METHOD: &str =
    "const { DateTime } = require('luxon');\nconst mark = (s) => DateTime.fromISO(s).toISODate();";

/// Luxon's formats and methods are its own, and the site's code can change them: in the config, in a
/// file it requires, or only where the environment says so.
#[test]
fn a_change_to_luxons_own_objects_counts() {
    if !has_node() {
        return;
    }
    let preset = "require('luxon').DateTime.DATE_MED.month = '2-digit';";
    let method = "const P = require('luxon').DateTime.prototype;\nP.toISODate = P.toISO;";
    for (filter, change, was, is) in [
        (PRESET, preset, "short 2024", "2-digit 2024"),
        (METHOD, method, "2024-05-06", "2024-05-06T00:00:00.000Z"),
    ] {
        let kept = || {
            let site = luxon_site(filter);
            site.write("setup.js", "");
            site.config(&format!("require('./setup.js');\n{filter}"));
            site.build();
            let (again, page) = site.build();
            assert!(again < 20, "{again} calls");
            assert_eq!(page[324], was);
            site
        };
        let site = kept();
        site.config(&format!("require('./setup.js');\n{{ {change} }}\n{filter}"));
        assert_eq!(site.build().1[324], is, "in the config: {change}");
        let site = kept();
        site.write("setup.js", change);
        assert_eq!(site.build().1[324], is, "in a required file: {change}");

        let site = luxon_site(filter);
        site.config(&format!("if (process.env.CHANGE) {{ {change} }}\n{filter}"));
        site.build();
        assert!(site.build().0 < 20);
        let (_, page) = site.build_with(&[("CHANGE", "1")]);
        assert_eq!(page[324], is, "by the environment: {change}");
    }
}

/// An edit to content is what answers are kept for; the page's other texts are asked for.
#[test]
fn an_edit_to_content_uses_the_kept_answers() {
    if !has_node() {
        return;
    }
    let site = Site::new("const mark = (s) => s + '!';");
    site.write("post.md", "---\npermalink: post.txt\n---\none");
    site.build();
    let (second, page) = site.build();
    site.write("post.md", "---\npermalink: post.txt\n---\n{{ 'b' | mark }}");
    let (third, again) = site.build();
    assert!(third <= second + 2, "{third} calls");
    assert_eq!(again, page);
}

/// A date on every page is a new call each time, which the order check makes too. The first build after
/// an edit needn't make them all again.
#[test]
fn the_first_edit_uses_the_answers_of_calls_made_once() {
    if !has_node() {
        return;
    }
    let site = Site::new("const END = '!';\nconst mark = (s) => s + END;");
    let proof = [("BRRRTY_JS_PROOF_MS", "1")];
    let (first, page) = site.build_with(&proof);
    assert!(first >= TEXTS, "{first}");
    site.write("post.md", "---\npermalink: post.txt\n---\none");
    let (second, again) = site.build_with(&proof);
    assert!(second < TEXTS / 2, "{second} calls");
    assert_eq!(again, page);
}

/// Answers belong to the order check's record they were made with. Another build's, or those of a build
/// whose record is gone, are not used.
#[test]
fn answers_without_their_record_are_not_used() {
    if !has_node() {
        return;
    }
    let site = Site::new("const mark = (s) => s + '!';");
    let (_, page) = site.build();
    assert!(site.build().0 < 20);
    fs::remove_dir_all(site.cache.path().join("brrrty/order-check")).unwrap();
    let (calls, again) = site.build();
    assert!(calls >= TEXTS, "{calls}");
    assert_eq!(again, page);
    // That build kept its own.
    assert!(site.build().0 < 20);
    // An older file, put back beside a newer record.
    let old = site.kept().pop().unwrap();
    let bytes = fs::read(&old).unwrap();
    site.config("const mark = (s) => s + '?';");
    site.build();
    site.config("const mark = (s) => s + '!';");
    site.build();
    fs::write(&old, bytes).unwrap();
    assert!(site.build().0 >= TEXTS);
}

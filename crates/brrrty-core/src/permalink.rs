//! Permalink resolution: where a page is written and what its URL is.

use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use brrrty_js::Value;
use brrrty_js::runtime::Hook;

use crate::frontmatter::Data;
use crate::options::{CustomExtension, normalize};
use crate::problem::{Problem, codes};
use crate::render::DataEngine;
use crate::templates::{Langs, PageText, TplError};

/// The outcome of resolving a page's permalink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Permalink {
    /// Write the page to `output_rel` (relative to the output folder), served at `url`.
    Write { url: String, output_rel: PathBuf },
    /// `permalink: false`: write nothing.
    Skip,
}

/// Resolve the URL and output path for a page from its `permalink` as
/// written, with no template rendered. [`Locator`] renders one first.
///
/// `rel_to_input` is the source file path relative to the input directory.
pub fn resolve_permalink(rel_to_input: &Path, front_matter: &Data) -> Result<Permalink, Problem> {
    resolve_value(
        rel_to_input,
        front_matter.get("permalink"),
        allows_missing_extension(front_matter),
        None,
        None,
        &[],
    )
}

/// Which pages may be written to a path without an extension, by the site's 11ty version.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExtensionCheck {
    /// That version checks at all.
    refuses: bool,
}

impl ExtensionCheck {
    pub fn of(version: &brrrty_js::EleventyVersion) -> Self {
        ExtensionCheck {
            refuses: version.refuses_missing_extensions(),
        }
    }

    /// Whether the page with this data may be.
    pub fn allows(self, data: &Data) -> bool {
        !self.refuses || allows_missing_extension(data)
    }
}

/// The page's `eleventyAllowMissingExtension` flag alone: [`ExtensionCheck::allows`] is what to
/// ask. 11ty checks it with JavaScript truthiness, so `"yes"` and `1` count too.
fn allows_missing_extension(data: &Data) -> bool {
    data.get("eleventyAllowMissingExtension")
        .is_some_and(crate::js::js_truthy)
}

/// Resolve a rendered `permalink` value. `allow_missing`: a path without an
/// extension is fine. `subdir` is a generated page's number, the folder 11ty
/// adds before the file name, of a default permalink or of a rendered one.
fn resolve_value(
    rel: &Path,
    permalink: Option<&Value>,
    allow_missing: bool,
    subdir: Option<usize>,
    output_ext: Option<&str>,
    added: &[CustomExtension],
) -> Result<Permalink, Problem> {
    let default_permalink = |rel: &Path| default_permalink(rel, subdir, output_ext, added);
    match permalink {
        None => Ok(default_permalink(rel)),
        Some(Value::Bool(false)) => Ok(Permalink::Skip),
        Some(Value::Bool(true)) => Err(Problem::error(
            codes::PERMALINK_INVALID,
            "`permalink: true` is not valid",
        )
        .with_path(rel)
        .with_help("Did you mean `permalink: false`?")),
        Some(Value::Null) => Ok(default_permalink(rel)),
        Some(Value::String(s)) if s.is_empty() => Ok(default_permalink(rel)),
        Some(Value::String(s)) => explicit_permalink(rel, s, subdir, allow_missing),
        // A map: `build` is the path; with none, nothing is written (probed).
        Some(Value::Object(o)) if o.is_empty() => Ok(default_permalink(rel)),
        Some(Value::Object(o)) => match o.get("build") {
            None => Ok(Permalink::Skip),
            Some(Value::String(s)) if s.is_empty() => {
                Err(empty_permalink("`permalink.build`", rel))
            }
            Some(Value::String(s)) => explicit_permalink(rel, s, subdir, allow_missing),
            Some(_) => Err(map_unsupported(rel)),
        },
        Some(other) => Err(Problem::error(
            codes::PERMALINK_INVALID,
            format!(
                "`permalink` must be a string or `false`, found {}",
                kind(other)
            ),
        )
        .with_path(rel)),
    }
}

/// What Brrrty doesn't follow of a `templateEngineOverride` that names the extension `ext`.
pub(crate) fn override_unsupported(ext: &str, why: &str) -> Problem {
    Problem::error(
        codes::TEMPLATE_ENGINE_UNSUPPORTED,
        format!(
            "`templateEngineOverride` names the `.{ext}` extension, but {why}, which Brrrty doesn't follow yet"
        ),
    )
    .with_help("Remove `templateEngineOverride` from this page's data.")
}

/// 11ty crashes writing a permalink that renders to nothing (probed).
fn empty_permalink(what: &str, rel: &Path) -> Problem {
    Problem::error(
        codes::PERMALINK_INVALID,
        format!("{what} rendered to an empty string"),
    )
    .with_path(rel)
    .with_help("11ty stops the whole build here. To skip writing a page, use `permalink: false`.")
}

fn map_unsupported(rel: &Path) -> Problem {
    Problem::error(
        codes::PERMALINK_UNSUPPORTED,
        "This `permalink` map isn't supported: only `build` and other keys set to a string work",
    )
    .with_path(rel)
    .with_help("Write `permalink` as a string, or a map whose values are strings. 11ty itself writes a file named `false` for `build: false`; use `permalink: false` to skip a page.")
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "a map",
        Value::Undefined => "undefined",
        Value::Date(d) if d.time().is_none() => "an Invalid Date",
        Value::Date(_) => "a date",
        Value::Map(_) => "a Map",
        Value::Function(_) => "a function",
        Value::Url(_) => "a URL",
        Value::Printable(_) => "an object",
        Value::Refused(_) => "a value that can't cross",
    }
}

fn build(segments: &[String], trailing_slash: bool) -> Permalink {
    let mut url = String::from("/");
    url.push_str(&segments.join("/"));
    if trailing_slash && !segments.is_empty() {
        url.push('/');
    }
    // 11ty's `normalizePathToUrl`: a URL never ends in `index.html` or a
    // bare `index` (probed: `permalink: /a/index.html` has the URL `/a/`).
    for tail in ["/index.html", "/index"] {
        if let Some(stem) = url.strip_suffix(tail) {
            url = format!("{stem}/");
            break;
        }
    }
    let mut output_rel: PathBuf = segments.iter().collect();
    if trailing_slash {
        output_rel.push("index.html");
    }
    Permalink::Write { url, output_rel }
}

fn default_permalink(
    rel: &Path,
    subdir: Option<usize>,
    output_ext: Option<&str>,
    added: &[CustomExtension],
) -> Permalink {
    let mut segments: Vec<String> = rel
        .parent()
        .into_iter()
        .flat_map(|p| p.components())
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    // 11ty's `_hasDuplicateFolder`: `posts/posts.md` is the folder's index.
    let stem = rel
        .file_name()
        .map(|n| crate::page::stem(n, added).to_string_lossy().into_owned());
    // A custom extension writes `<name>.<outputFileExtension>` next to its source.
    if let (Some(ext), Some(stem)) = (output_ext, &stem) {
        if let Some(n) = subdir {
            segments.push(n.to_string());
        }
        segments.push(format!("{stem}.{ext}"));
        return build(&segments, false);
    }
    if let Some(stem) = stem
        && stem != "index"
        && segments.last() != Some(&stem)
    {
        segments.push(stem);
    }
    // Pagination's extra folder goes before `index.html`.
    if let Some(n) = subdir {
        segments.push(n.to_string());
    }
    build(&segments, true)
}

fn explicit_permalink(
    rel: &Path,
    raw: &str,
    subdir: Option<usize>,
    allow_missing: bool,
) -> Result<Permalink, Problem> {
    let is_drive = |seg: &str| {
        let b = seg.as_bytes();
        b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
    };
    if raw.contains('\\') || raw.split('/').any(is_drive) {
        return Err(Problem::error(
            codes::PERMALINK_INVALID,
            format!("Permalink `{raw}` contains a backslash or drive letter"),
        )
        .with_path(rel)
        .with_help(
            "Permalinks use forward slashes and can't contain backslashes or drive letters.",
        ));
    }
    let last = raw.rsplit('/').next().unwrap_or("");
    let mut trailing_slash = last.is_empty() || last == "." || last == "..";
    // Resolve like URL normalization, clamped at the root.
    let mut segments: Vec<String> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            s => segments.push(s.to_string()),
        }
    }
    if segments.is_empty() {
        trailing_slash = true;
    }
    if !trailing_slash
        && !allow_missing
        && !matches!(
            segments[segments.len() - 1].as_str(),
            "_redirects" | ".htaccess" | "_headers"
        )
        && Path::new(&segments[segments.len() - 1])
            .extension()
            .is_none()
    {
        return Err(Problem::error(
            codes::PERMALINK_NO_EXTENSION,
            format!("Permalink `{raw}` has no file extension"),
        )
        .with_path(rel)
        .with_help(
            "Add a file extension (like /dir/noext.html), end it with / to write an index.html, or set `eleventyAllowMissingExtension: true` to write the file as named.",
        ));
    }
    if let Some(n) = subdir {
        // Before the file name, which for a folder is the `index.html` that `build` adds.
        let at = segments.len() - usize::from(!trailing_slash);
        segments.insert(at, n.to_string());
    }
    Ok(build(&segments, trailing_slash))
}

/// Where a page is written, and what `page.url` and `page.outputPath` hold.
#[derive(Debug, Clone)]
pub(crate) struct Located {
    pub permalink: Permalink,
    /// `page.url`: the URL, or `false` when nothing is written.
    pub url: Value,
    /// `page.outputPath`: the path as 11ty spells it, or `false`.
    pub output_path: Value,
    /// What `pagination.links` lists for the page: `"/"` and the output
    /// path as the permalink spells it, or `None` when nothing is written.
    pub link: Option<String>,
}

/// The custom extension whose `compile` renders a page's permalink strings, and the page's file.
#[derive(Debug, Clone)]
pub(crate) enum PermalinkCompiler {
    /// The page's own extension, before 11ty 3. When its `compile` gives nothing, the page goes
    /// to its default path.
    Own { ext: String, file: PathBuf },
    /// The extension a Markdown or HTML page's `templateEngineOverride` names. 11ty compiles the
    /// permalink for `page.url` and not for where the page is written, so a string is refused.
    Override { ext: String },
    /// The one a Markdown or HTML page runs through first (`markdownTemplateEngine`,
    /// `htmlTemplateEngine`). 11ty calls what its `compile` gives, so nothing is an error.
    First { ext: String, file: PathBuf },
}

/// What a permalink string becomes.
enum Text {
    Rendered(String),
    AsWritten,
    /// Nothing came back: the page goes to its default path.
    Default,
}

/// Renders a page's permalink against its data and resolves it. Built once
/// per page; pagination calls [`Locator::locate`] again for each page it
/// generates, with that page's data.
#[derive(Clone)]
pub(crate) struct Locator<'a> {
    pub langs: &'a Langs<'a>,
    /// What renders the permalink.
    pub data_engine: DataEngine,
    /// The page has computed data, which renders other strings too.
    pub computed: bool,
    /// The source file, relative to the input folder.
    pub rel: &'a Path,
    /// The source file as problems show it.
    pub shown: &'a Path,
    /// The output folder as 11ty spells it in `page.outputPath`.
    pub output_shown: &'a str,
    /// `addUrlTransform`: what changes `page.url`, never where the page is written.
    pub url_transforms: Option<&'a crate::options::JsUrlTransforms>,
    /// The data file or layout `permalink` comes from, when not the page.
    pub from: Option<String>,
    /// The line of `permalink:` in the page's front matter.
    pub line: Option<usize>,
    /// For a generated page after the first, when no `permalink` places
    /// it: its number, the folder 11ty adds to the default permalink.
    pub subdir: Option<usize>,
    /// The page's top-level keys Brrrty can't supply, and why: a
    /// `permalink` function that reads one is refused.
    pub traps: &'a [(String, String)],
    /// The collections made so far, for a template that paginates one: 11ty places its pages with
    /// them in the data. `None` elsewhere: which ones are there then follows 11ty's template order.
    pub collections: Option<&'a Value>,
    /// A custom extension's `outputFileExtension` (not `html`): the default permalink is
    /// `<name>.<it>`, with no folder of its own.
    pub output_ext: Option<&'a str>,
    /// The name of the page's custom extension (`addExtension`), if it has one.
    pub custom: Option<&'a str>,
    /// Every extension the config added: the default permalink takes the page's off its name.
    pub added: &'a [CustomExtension],
    /// The page's source file, when its extension's `compileOptions.permalink` is a function:
    /// the permalink renders the way that function says.
    pub hook: Option<PathBuf>,
    /// The custom extension whose `compile` renders every permalink string.
    pub compiler: Option<PermalinkCompiler>,
    pub extensions: ExtensionCheck,
    /// Where a permalink without an extension is noted instead of refused.
    pub late: Option<&'a LateExtensions>,
}

/// The pages whose permalink has no file extension, on a site whose config collections run in Node:
/// 11ty checks only once the collections are made, and their functions may move a page before that
/// (`item.outputPath = ...`). Each has its problem, by source file and `page.url`.
#[derive(Default)]
pub(crate) struct LateExtensions(Mutex<HashMap<(PathBuf, String), Problem>>);

impl LateExtensions {
    fn note(&self, shown: &Path, url: &str, problem: Problem) {
        let mut noted = self.0.lock().unwrap_or_else(|e| e.into_inner());
        noted.insert((shown.to_path_buf(), url.to_string()), problem);
    }

    /// The problem noted for the page of `shown` at `url`.
    pub fn problem(&self, shown: &Path, url: &str) -> Option<Problem> {
        let noted = self.0.lock().unwrap_or_else(|e| e.into_inner());
        noted.get(&(shown.to_path_buf(), url.to_string())).cloned()
    }
}

/// Where a config collection's function moved a page: the file `output_path` names (what it set
/// `item.outputPath` to), relative to the output folder, which 11ty spells `output_shown`.
/// `allow_missing`: the page allows a path without an extension.
pub(crate) fn moved_to(
    shown: &Path,
    output_shown: &str,
    output_path: &str,
    allow_missing: bool,
) -> Result<PathBuf, Problem> {
    // The function may write the folder another way than 11ty does, like with or without a `./`.
    let named = normalize(Path::new(output_path));
    let rel = named.strip_prefix(normalize(Path::new(output_shown))).ok();
    let inside = |r: &&Path| {
        r.components().all(|c| matches!(c, Component::Normal(_)))
            && (r.components().next().is_some() || output_path.ends_with('/'))
    };
    let Some(rel) = rel.filter(inside) else {
        return Err(Problem::error(
            codes::OUTPUT_ESCAPES,
            format!("a collection function set this page's `outputPath` to `{output_path}`, outside the output folder"),
        )
        .with_path(shown)
        .with_help(format!("Brrrty only writes inside the output folder: keep the path under `{output_shown}`.")));
    };
    if output_path.ends_with('/') || (rel.extension().is_none() && !allow_missing) {
        return Err(Problem::error(
            codes::PERMALINK_NO_EXTENSION,
            format!("a collection function set this page's `outputPath` to `{output_path}`, which has no file extension"),
        )
        .with_path(shown)
        .with_help("11ty stops the whole build here. Give the path a file extension."));
    }
    Ok(rel.to_path_buf())
}

impl Locator<'_> {
    /// Render and resolve the permalink in `data`, which is what 11ty's
    /// template data holds at that point: `permalink` is the template as
    /// written, and `page.url` and `page.outputPath` are not set yet.
    /// Variables read but undefined are added to `undefined`.
    pub fn locate(
        &self,
        data: &Data,
        undefined: &mut BTreeSet<String>,
    ) -> Result<Located, Problem> {
        self.locate_in(data, undefined, None)
    }

    /// [`Locator::locate`], with the page's data kept in the JavaScript
    /// runtime by its computed data: a `permalink` function is called with
    /// that object, as 11ty calls it with the page's live data.
    pub fn locate_in(
        &self,
        data: &Data,
        undefined: &mut BTreeSet<String>,
        page: Option<&mut crate::data::JsPage<'_>>,
    ) -> Result<Located, Problem> {
        self.locate_placed(data, undefined, page, None)
    }

    /// [`Locator::locate_in`], where `computed_permalink` says the `permalink` in `data` is the
    /// result of an `eleventyComputed` function or template string, over the page's own `permalink`
    /// (inner option).
    pub fn locate_placed(
        &self,
        data: &Data,
        undefined: &mut BTreeSet<String>,
        page: Option<&mut crate::data::JsPage<'_>>,
        computed_permalink: Option<Option<&Value>>,
    ) -> Result<Located, Problem> {
        self.locate_inner(data, undefined, page, computed_permalink)
            .map_err(|p| self.placed(p))
    }

    /// `p`, at the permalink it is about.
    fn placed(&self, mut p: Problem) -> Problem {
        p.path = Some(self.shown.to_path_buf());
        if p.line.is_none() && self.from.is_none() {
            p.line = self.line;
        }
        p
    }

    fn locate_inner(
        &self,
        data: &Data,
        undefined: &mut BTreeSet<String>,
        page: Option<&mut crate::data::JsPage<'_>>,
        computed_permalink: Option<Option<&Value>>,
    ) -> Result<Located, Problem> {
        if data
            .get("permalinkBypassOutputDir")
            .is_some_and(crate::js::js_truthy)
        {
            return Err(Problem::error(
                codes::PERMALINK_UNSUPPORTED,
                "`permalinkBypassOutputDir` writes outside the output folder",
            )
            .with_help("Brrrty only writes inside the output folder. Remove the key."));
        }
        // 11ty reads `permalink ?? eleventyComputed.permalink`.
        let value = match data.get("permalink") {
            // `Some(raw)`: the page's own `permalink` (`raw`), before a computed function or
            // template string had its say. It is kept when that returned `undefined`, else the
            // hook gets `undefined`.
            Some(Value::Null | Value::Undefined) | None
                if computed_permalink.is_some() && self.hook.is_some() =>
            {
                computed_permalink.flatten()
            }
            Some(_) if computed_permalink.is_some() && self.hook.is_some() => None,
            None | Some(Value::Null | Value::Undefined) => match data.get("eleventyComputed") {
                Some(Value::Object(c)) => c.get("permalink"),
                _ => None,
            },
            // What a computed function (or template string) gives is not in the data 11ty's
            // `_getLink` reads when it places a page of an extension with a
            // `compileOptions.permalink` function: the function gets `undefined`, whatever the
            // computed entry returned (probed: corpus `probes/ext-hook-false`, `ext-hook-computed`).
            // A literal computed value is in that data.
            v => v,
        };
        // `dynamicPermalink: false` writes the permalink as it is.
        let render = !matches!(data.get("dynamicPermalink"), Some(Value::Bool(false)));
        // 11ty's `renderPermalink`, for every permalink string (a front matter string, each
        // value of an object): through the extension's `compileOptions.permalink` when it has
        // one, else rendered when it has template syntax.
        let text = |s: &str, undefined: &mut BTreeSet<String>| -> Result<Text, Problem> {
            if !render {
                return Ok(Text::AsWritten);
            }
            if self.hook.is_some() {
                return self.render_hook(s, data).map(Text::Rendered);
            }
            if let Some(compiler) = &self.compiler {
                return self.render_compiler(compiler, s, data);
            }
            if self.data_engine.compiles(s, self.computed)? {
                return self.render(s, data, undefined).map(Text::Rendered);
            }
            Ok(Text::AsWritten)
        };
        let rendered = match value {
            // No `permalink` (none, null, undefined, `false`, `""`: all falsy): 11ty still asks
            // the extension's `compileOptions.permalink`, with `false` for `false` and
            // `undefined` for the rest, and what it returns is the permalink as it is.
            None | Some(Value::Null | Value::Undefined | Value::Bool(false))
                if render && self.hook.is_some() =>
            {
                self.default_hook(data, value)?
            }
            Some(Value::String(s)) if s.is_empty() && render && self.hook.is_some() => {
                self.default_hook(data, value)?
            }
            // `""` is falsy: 11ty renders nothing.
            Some(Value::String(s)) if s.is_empty() && self.compiler.is_some() => value.cloned(),
            Some(Value::String(s)) => match text(s, undefined)? {
                Text::Rendered(out) if out.is_empty() => {
                    return Err(empty_permalink("`permalink`", self.rel));
                }
                Text::Rendered(out) => Some(Value::String(out.into())),
                Text::AsWritten => value.cloned(),
                Text::Default => None,
            },
            Some(Value::Object(o)) if !o.is_empty() => {
                let mut out = Data::with_capacity(o.len());
                for (key, v) in Value::js_entries(o) {
                    let Value::String(s) = v else {
                        return Err(map_unsupported(self.rel));
                    };
                    let made = match text(s, undefined)? {
                        Text::Rendered(made) => made,
                        Text::AsWritten => s.to_string(),
                        Text::Default => return Err(map_unsupported(self.rel)),
                    };
                    out.insert(key.clone(), Value::String(made.into()));
                }
                Some(Value::Object(Arc::new(out)))
            }
            Some(Value::Function(f)) => {
                if !render {
                    return Err(Problem::error(
                        codes::PERMALINK_UNSUPPORTED,
                        "`permalink` is a function and `dynamicPermalink` is false, so 11ty uses the function itself as the permalink",
                    )
                    .with_help("Remove `dynamicPermalink: false`, or make `permalink` a string."));
                }
                self.call(*f, data, page)?
            }
            other => other.cloned(),
        };
        let resolve = |allow_missing: bool| {
            resolve_value(
                self.rel,
                rendered.as_ref(),
                allow_missing,
                self.subdir,
                self.output_ext,
                self.added,
            )
        };
        let permalink = match (resolve(self.extensions.allows(data)), self.late) {
            (Err(p), Some(late)) if p.code == codes::PERMALINK_NO_EXTENSION => {
                let permalink = self.transformed(resolve(true)?)?;
                if let Permalink::Write { url, .. } = &permalink {
                    late.note(self.shown, url, self.placed(p));
                }
                permalink
            }
            (resolved, _) => self.transformed(resolved?)?,
        };
        let (url, output_path) = match &permalink {
            Permalink::Write { url, output_rel } => {
                let path: Vec<String> = output_rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                (
                    Value::String(url.clone().into()),
                    Value::String(format!("{}{}", self.output_shown, path.join("/")).into()),
                )
            }
            Permalink::Skip => (Value::Bool(false), Value::Bool(false)),
        };
        let link = link(rendered.as_ref(), &permalink, self.subdir);
        Ok(Located {
            permalink,
            url,
            output_path,
            link,
        })
    }

    /// `permalink` with its URL as the config's `addUrlTransform` functions give it, from the
    /// output path, as 11ty's `TemplatePermalink.toHref` does.
    fn transformed(&self, permalink: Permalink) -> Result<Permalink, Problem> {
        let (Some(transforms), Permalink::Write { output_rel, .. }) =
            (self.url_transforms, &permalink)
        else {
            return Ok(permalink);
        };
        let path: Vec<_> = output_rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect();
        let url = (transforms.run)(&format!("/{}", path.join("/")))
            .map_err(|why| Problem::error(codes::PERMALINK_INVALID, why))?;
        Ok(Permalink::Write {
            url,
            output_rel: output_rel.clone(),
        })
    }

    /// Call a `permalink` function with the page's data, as 11ty's
    /// `renderPermalink` does: its result is the permalink, not rendered
    /// again.
    fn call(
        &self,
        f: brrrty_js::FnHandle,
        data: &Data,
        page: Option<&mut crate::data::JsPage<'_>>,
    ) -> Result<Option<Value>, Problem> {
        let hook = self
            .hook
            .as_deref()
            .zip(self.custom)
            .map(|(file, ext)| Hook { ext, file });
        let result = match (page, hook) {
            (Some(p), Some(h)) => p.call_permalink(f, h)?,
            (Some(p), None) => p.call(f, None)?,
            (None, hook) => {
                let calls = crate::data::js_calls().ok_or_else(|| {
                    Problem::error(
                        codes::JS_DATA_FUNCTION,
                        "`permalink` is a function, and JavaScript data isn't running",
                    )
                })?;
                calls.page_once(
                    &Value::Object(Arc::new(data.clone())),
                    self.traps,
                    f,
                    hook,
                    self.shown,
                )?
            }
        };
        let returned = |what: &str| {
            Problem::error(
                codes::PERMALINK_INVALID,
                format!("the `permalink` function returned {what}"),
            )
            .with_help("Return a string, `false` to write nothing, or `undefined` for the default permalink.")
        };
        match result {
            // 11ty's default permalink when the function gives nothing.
            Value::Undefined => Ok(None),
            Value::String(s) if s.is_empty() => Err(empty_permalink(
                "the `permalink` function's result",
                self.rel,
            )),
            v @ (Value::String(_) | Value::Bool(_) | Value::Object(_)) => Ok(Some(v)),
            other => Err(returned(kind(&other))),
        }
    }

    /// The extension's `compileOptions.permalink` for a page with no `permalink`. `None`: the
    /// default permalink (`current`, the falsy value, stays).
    fn default_hook(&self, data: &Data, current: Option<&Value>) -> Result<Option<Value>, Problem> {
        let (Some(ext), Some(file)) = (self.custom, self.hook.as_deref()) else {
            unreachable!("a hook has an extension");
        };
        let calls = crate::data::js_calls().ok_or_else(|| {
            Problem::error(
                codes::JS_DATA_FUNCTION,
                "this page's permalink comes from its extension's `compileOptions.permalink`, and JavaScript data isn't running",
            )
        })?;
        let scope = Value::Object(Arc::new(data.clone()));
        let content = if matches!(current, Some(Value::Bool(false))) {
            brrrty_js::runtime::Contents::False
        } else {
            brrrty_js::runtime::Contents::Undefined
        };
        match calls.default_permalink(ext, file, content, &scope, self.traps, self.shown)? {
            Value::Undefined => Ok(current.cloned()),
            // 11ty takes the result as the permalink itself: `{}` has no `build`, so nothing is
            // written; `""` has no link, which 11ty crashes on.
            Value::Object(o) if o.is_empty() => Ok(Some(Value::Bool(false))),
            Value::String(s) if s.is_empty() => Err(empty_permalink(
                "the extension's permalink result",
                self.rel,
            )),
            v @ (Value::String(_) | Value::Bool(_) | Value::Object(_)) => Ok(Some(v)),
            other @ (Value::Null
            | Value::Number(_)
            | Value::Array(_)
            | Value::Date(_)
            | Value::Map(_)
            | Value::Function(_)
            | Value::Url(_)
            | Value::Printable(_)
            | Value::Refused(_)) => Err(Problem::error(
                codes::PERMALINK_INVALID,
                format!("the extension's permalink returned {}", kind(&other)),
            )
            .with_help("Return a string, `false` to write nothing, or `undefined` for the default permalink.")),
        }
    }

    /// A permalink string rendered by the `compile` of a custom extension.
    fn render_compiler(
        &self,
        compiler: &PermalinkCompiler,
        template: &str,
        data: &Data,
    ) -> Result<Text, Problem> {
        let (ext, file) = match compiler {
            PermalinkCompiler::Own { ext, file } | PermalinkCompiler::First { ext, file } => {
                (ext, file)
            }
            PermalinkCompiler::Override { ext } => {
                return Err(override_unsupported(
                    ext,
                    "the page has a computed `permalink` that gives a string",
                ));
            }
        };
        let calls = crate::data::js_calls().ok_or_else(|| {
            Problem::error(
                codes::JS_DATA_FUNCTION,
                "this page's permalink is rendered by the custom template engine's `compile`, and JavaScript data isn't running",
            )
            .with_path(self.shown)
        })?;
        let scope = Value::Object(Arc::new(data.clone()));
        match calls.render_string(ext, file, template, &scope, self.traps, self.shown)? {
            Value::String(s) => Ok(Text::Rendered(s.to_string())),
            Value::Undefined if matches!(compiler, PermalinkCompiler::Own { .. }) => {
                Ok(Text::Default)
            }
            // value-wildcard-ok: any value that is not a string is the same error
            other => Err(Problem::error(
                codes::PERMALINK_INVALID,
                format!(
                    "the custom template engine's permalink rendered {}",
                    kind(&other)
                ),
            )
            .with_help("11ty needs a string here.")),
        }
    }

    /// Render a permalink with the page's extension, as its `compileOptions.permalink` says.
    fn render_hook(&self, template: &str, data: &Data) -> Result<String, Problem> {
        let (Some(ext), Some(file)) = (self.custom, self.hook.as_deref()) else {
            unreachable!("a hook has an extension");
        };
        let calls = crate::data::js_calls().ok_or_else(|| {
            Problem::error(
                codes::JS_DATA_FUNCTION,
                "this page's permalink is rendered by its extension's `compileOptions.permalink`, and JavaScript data isn't running",
            )
        })?;
        let scope = Value::Object(Arc::new(data.clone()));
        match calls.render_permalink(ext, file, template, &scope, self.traps, self.shown)? {
            Value::String(s) => Ok(s.to_string()),
            other @ (Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::Array(_)
            | Value::Object(_)
            | Value::Undefined
            | Value::Date(_)
            | Value::Map(_)
            | Value::Function(_)
            | Value::Url(_)
            | Value::Printable(_)
            | Value::Refused(_)) => Err(Problem::error(
                codes::PERMALINK_INVALID,
                format!("the extension's permalink rendered {}", kind(&other)),
            )
            .with_help("11ty needs a string here.")),
        }
    }

    fn render(
        &self,
        template: &str,
        data: &Data,
        undefined: &mut BTreeSet<String>,
    ) -> Result<String, Problem> {
        let fail = |e: TplError| {
            let mut p = self.langs.problem(&e, self.shown.to_path_buf(), 0, None);
            // The line is inside the permalink, not the file.
            p.line = None;
            p.column = None;
            p.message = match &self.from {
                Some(from) => format!("{} in `permalink` from {from}", p.message),
                None => format!("{} in `permalink`", p.message),
            };
            if p.code == codes::LIQUID_UNKNOWN_FILTER {
                let note = "Filters from your 11ty config aren't available yet: custom filters come with the Rhai config.";
                p.help = Some(match p.help.take() {
                    Some(hint) => format!("{hint} {note}"),
                    None => note.to_string(),
                });
            }
            p
        };
        let lang = self
            .data_engine
            .lang
            .expect("only a page with a template language compiles");
        let scope = crate::data::scope_with(data, self.collections);
        self.langs
            .render_string(
                lang,
                PageText {
                    name: "permalink",
                    page: self.shown,
                    source: template,
                },
                &scope,
                self.traps,
                undefined,
            )
            .map_err(fail)
    }
}

/// `"/"` plus 11ty's `toOutputPath()`: the permalink as written, with
/// `index.html` after a final `/` and Node's path normalization, so `/a/`
/// gives `//a/index.html` (probed). A default permalink is the output path. `subdir`, a
/// generated page's number, goes before the file name, as in the output path.
fn link(rendered: Option<&Value>, permalink: &Permalink, subdir: Option<usize>) -> Option<String> {
    let Permalink::Write { output_rel, .. } = permalink else {
        return None;
    };
    let build = match rendered {
        Some(Value::String(s)) if !s.is_empty() => Some(s.as_ref()),
        Some(Value::Object(o)) => match o.get("build") {
            Some(Value::String(s)) if !s.is_empty() => Some(s.as_ref()),
            _ => None,
        },
        _ => None,
    };
    let spelled = build.map(|s| {
        let path = if s.ends_with('/') {
            node_normalize(&format!("{s}index.html"))
        } else {
            node_normalize(s)
        };
        match (subdir, path.rsplit_once('/')) {
            (Some(n), Some((dir, name))) => format!("{dir}/{n}/{name}"),
            (Some(n), None) => format!("{n}/{path}"),
            (None, _) => path,
        }
    });
    let path = match spelled {
        Some(path) => path,
        // `output_rel` already has the folder.
        None => output_rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    };
    Some(format!("/{path}"))
}

/// Node's `path.normalize` with eleventy-utils' trailing-slash trim: `.`
/// steps go, `..` steps remove the one before (or stay at the start of a
/// relative path), and runs of `/` are one.
fn node_normalize(p: &str) -> String {
    let absolute = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let joined = parts.join("/");
    match (absolute, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".to_string(),
        (false, false) => joined,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value as Json, json};

    fn w(url: &str, out: &str) -> Permalink {
        Permalink::Write {
            url: url.into(),
            output_rel: out.into(),
        }
    }
    fn fm(v: Json) -> Data {
        let mut m = Data::new();
        m.insert("permalink".into(), Value::from_json(&v));
        m
    }
    fn r(v: Json) -> Result<Permalink, Problem> {
        resolve_permalink(Path::new("c.md"), &fm(v))
    }

    /// Probed: a file named like its folder is the folder's index, matched
    /// with case, and not at the top of the input folder.
    #[test]
    fn a_file_named_like_its_folder_is_its_index() {
        let none = Data::new();
        for (rel, url, out) in [
            ("posts/posts.md", "/posts/", "posts/index.html"),
            ("a/b/b.md", "/a/b/", "a/b/index.html"),
            ("a/a.liquid", "/a/", "a/index.html"),
            ("Up/up.md", "/Up/up/", "Up/up/index.html"),
            (
                "x/2020-01-01-x.md",
                "/x/2020-01-01-x/",
                "x/2020-01-01-x/index.html",
            ),
            ("src.md", "/src/", "src/index.html"),
        ] {
            assert_eq!(
                resolve_permalink(Path::new(rel), &none).unwrap(),
                w(url, out),
                "{rel}"
            );
        }
    }

    /// Probed: `pagination.links` spellings.
    #[test]
    fn links_follow_the_permalink_as_written() {
        let s = |x: &str| Value::String(x.into());
        let w = |out: &str| Permalink::Write {
            url: String::new(),
            output_rel: out.into(),
        };
        let l = |v: Option<Value>, out: &str| link(v.as_ref(), &w(out), None);
        assert_eq!(
            l(Some(s("/blog/")), "blog/index.html").unwrap(),
            "//blog/index.html"
        );
        assert_eq!(
            l(Some(s("rel/x0.html")), "rel/x0.html").unwrap(),
            "/rel/x0.html"
        );
        assert_eq!(
            l(Some(s("/up/../d/0/")), "d/0/index.html").unwrap(),
            "//d/0/index.html"
        );
        assert_eq!(
            l(Some(s("../0/q.html")), "0/q.html").unwrap(),
            "/../0/q.html"
        );
        assert_eq!(l(None, "list/1/index.html").unwrap(), "/list/1/index.html");
        assert_eq!(l(Some(s("")), "c/index.html").unwrap(), "/c/index.html");
        assert_eq!(
            link(Some(&Value::Bool(false)), &Permalink::Skip, None),
            None
        );
    }

    #[test]
    fn default_permalinks_take_the_page_folder() {
        assert_eq!(
            default_permalink(Path::new("list.liquid"), Some(2), None, &[]),
            w("/list/2/", "list/2/index.html")
        );
        assert_eq!(
            default_permalink(Path::new("index.liquid"), Some(1), None, &[]),
            w("/1/", "1/index.html")
        );
        assert_eq!(
            default_permalink(Path::new("posts/posts.md"), Some(1), None, &[]),
            w("/posts/1/", "posts/1/index.html")
        );
    }

    #[test]
    fn defaults_match_11ty() {
        let none = Data::new();
        assert_eq!(
            resolve_permalink(Path::new("about.md"), &none).unwrap(),
            w("/about/", "about/index.html")
        );
        assert_eq!(
            resolve_permalink(Path::new("index.md"), &none).unwrap(),
            w("/", "index.html")
        );
        assert_eq!(
            resolve_permalink(Path::new("sub/deep/index.html"), &none).unwrap(),
            w("/sub/deep/", "sub/deep/index.html")
        );
        assert_eq!(
            resolve_permalink(Path::new("posts/2026/2026-11-08-hello-world.md"), &none).unwrap(),
            w(
                "/posts/2026/2026-11-08-hello-world/",
                "posts/2026/2026-11-08-hello-world/index.html"
            )
        );
    }

    #[test]
    fn explicit_permalinks() {
        assert_eq!(
            r("/custom/path.html".into()).unwrap(),
            w("/custom/path.html", "custom/path.html")
        );
        assert_eq!(
            r("custom/noslash.html".into()).unwrap(),
            w("/custom/noslash.html", "custom/noslash.html")
        );
        assert_eq!(r("blog/".into()).unwrap(), w("/blog/", "blog/index.html"));
        assert_eq!(r("/".into()).unwrap(), w("/", "index.html"));
        assert_eq!(
            r("/space dir/".into()).unwrap(),
            w("/space dir/", "space dir/index.html")
        );
        assert_eq!(r(false.into()).unwrap(), Permalink::Skip);
    }

    /// Probed: the URL drops a final `index.html` or `index`; the file stays.
    #[test]
    fn index_files_have_directory_urls() {
        assert_eq!(r("/a/index.html".into()).unwrap(), w("/a/", "a/index.html"));
        assert_eq!(r("/index.html".into()).unwrap(), w("/", "index.html"));
        assert_eq!(
            r("/a/index/".into()).unwrap(),
            w("/a/index/", "a/index/index.html")
        );
        assert_eq!(
            r_flag("/a/index", true.into()).unwrap(),
            w("/a/", "a/index")
        );
        assert_eq!(
            r("/a/myindex.html".into()).unwrap(),
            w("/a/myindex.html", "a/myindex.html")
        );
    }

    #[test]
    fn dot_dot_is_clamped_to_root() {
        assert_eq!(r("/x/../y/".into()).unwrap(), w("/y/", "y/index.html"));
        assert_eq!(
            r("/../etc/x.html".into()).unwrap(),
            w("/etc/x.html", "etc/x.html")
        );
        assert_eq!(
            r("/a/./b//c.html".into()).unwrap(),
            w("/a/b/c.html", "a/b/c.html")
        );
        assert_eq!(r("/../../".into()).unwrap(), w("/", "index.html"));
    }

    #[test]
    fn no_extension_is_an_error() {
        let e = r("/dir/noext".into()).unwrap_err();
        assert_eq!(e.code, codes::PERMALINK_NO_EXTENSION);
        assert!(e.message.contains("/dir/noext"));
        assert_eq!(
            e.help.as_deref(),
            Some(
                "Add a file extension (like /dir/noext.html), end it with / to write an index.html, or set `eleventyAllowMissingExtension: true` to write the file as named."
            )
        );
    }

    fn r_flag(permalink: &str, flag: Json) -> Result<Permalink, Problem> {
        let mut m = fm(permalink.into());
        m.insert(
            "eleventyAllowMissingExtension".into(),
            Value::from_json(&flag),
        );
        resolve_permalink(Path::new("c.md"), &m)
    }

    #[test]
    fn allow_missing_extension_flag_permits_extensionless() {
        assert_eq!(r_flag("/feed", true.into()).unwrap(), w("/feed", "feed"));
    }

    #[test]
    fn allow_missing_extension_flag_is_truthy_like_javascript() {
        for flag in [
            json!("yes"),
            json!(1),
            json!([1]),
            json!({"a": 1}),
            json!([]),
        ] {
            assert_eq!(r_flag("/feed", flag).unwrap(), w("/feed", "feed"));
        }
        for flag in [json!(false), json!(0), json!(""), json!(null)] {
            assert_eq!(
                r_flag("/feed", flag).unwrap_err().code,
                codes::PERMALINK_NO_EXTENSION
            );
        }
    }

    #[test]
    fn extensionless_without_flag_is_an_error() {
        assert_eq!(
            r("/CNAME".into()).unwrap_err().code,
            codes::PERMALINK_NO_EXTENSION
        );
        assert_eq!(
            r_flag("/CNAME", false.into()).unwrap_err().code,
            codes::PERMALINK_NO_EXTENSION
        );
    }

    #[test]
    fn well_known_extensionless_files_need_no_flag() {
        assert_eq!(
            r("/_redirects".into()).unwrap(),
            w("/_redirects", "_redirects")
        );
        assert_eq!(
            r("/.htaccess".into()).unwrap(),
            w("/.htaccess", ".htaccess")
        );
        assert_eq!(r("/_headers".into()).unwrap(), w("/_headers", "_headers"));
        assert_eq!(
            r("/sub/.htaccess".into()).unwrap(),
            w("/sub/.htaccess", "sub/.htaccess")
        );
    }

    #[test]
    fn invalid_types_are_errors() {
        let e = r(true.into()).unwrap_err();
        assert_eq!(e.code, codes::PERMALINK_INVALID);
        assert_eq!(e.help.as_deref(), Some("Did you mean `permalink: false`?"));
        assert_eq!(r(Json::from(5)).unwrap_err().code, codes::PERMALINK_INVALID);
    }

    #[test]
    fn null_and_empty_use_the_default() {
        assert_eq!(r(Json::Null).unwrap(), w("/c/", "c/index.html"));
        assert_eq!(r("".into()).unwrap(), w("/c/", "c/index.html"));
    }

    #[test]
    fn trailing_dot_dot_is_a_directory() {
        assert_eq!(r("/a/..".into()).unwrap(), w("/", "index.html"));
    }

    #[test]
    fn backslashes_and_drive_letters_are_rejected() {
        let help = "Permalinks use forward slashes and can't contain backslashes or drive letters.";
        for bad in [
            "/..\\..\\x.html",
            "/a\\b.html",
            "/C:/x.html",
            "c:/x.html",
            "/a/z:/x.html",
        ] {
            let e = r(bad.into()).unwrap_err();
            assert_eq!(e.code, codes::PERMALINK_INVALID, "{bad}");
            assert_eq!(e.help.as_deref(), Some(help), "{bad}");
        }
        assert!(r("/a:b/x.html".into()).is_ok());
    }
}

#[cfg(test)]
mod moved_tests {
    use super::*;

    /// 11ty writes the page where the path leads, however it spells the output folder.
    #[test]
    fn a_moved_page_may_spell_the_output_folder_either_way() {
        for shown in ["_site/", "./_site/"] {
            for path in ["_site/x.html", "./_site/x.html", "./_site/y/../x.html"] {
                let to = moved_to(Path::new("a.md"), shown, path, false).unwrap();
                assert_eq!(to, Path::new("x.html"), "{shown} {path}");
            }
            for path in [
                "_site",
                "./_site",
                "x.html",
                "./_site/../x.html",
                "_site2/x.html",
            ] {
                let refused = moved_to(Path::new("a.md"), shown, path, true);
                assert!(refused.is_err(), "{shown} {path}");
            }
        }
        let to = moved_to(Path::new("a.md"), "./", "x.html", false).unwrap();
        assert_eq!(to, Path::new("x.html"));
    }
}

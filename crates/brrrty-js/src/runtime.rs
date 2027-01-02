//! What crosses from a JavaScript runtime (the site's own Node, run by
//! `brrrty-node`) into a build: decoded values, function handles, errors,
//! and the trait a build drives the runtime through.

use std::path::{Path, PathBuf};

use crate::Value;
pub use crate::functions::{Settle, This};

pub use crate::value::FnHandle;

/// How [`JsRuntime::eval_expression`] runs its code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExprMode {
    /// The keys of the page's data are variables.
    pub page_data: bool,
    /// The code is a `<script webc:type="js">`'s: `type` is `"js"` where nothing else has the name.
    pub type_js: bool,
}

/// One step of a path inside a data file's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathPart {
    Key(String),
    Index(usize),
    /// The value at one key of a Map, as its text: `.get("o")`.
    Entry(String),
}

/// What the worker's encoding says of a plain object it refused for holding
/// properties templates could see but Brrrty can't list.
pub const UNLISTED_OBJECT: &str = "an object with properties Brrrty can't list";

/// Whether a refusal is of a plain object, which 11ty merges as data, as
/// opposed to a value 11ty ignores as a data file's whole result.
pub fn refused_plain_object(what: &str) -> bool {
    what.starts_with(UNLISTED_OBJECT)
}

/// A path inside a data file's value, shown as `data.posts[3].date`.
pub fn path_text(path: &[PathPart]) -> String {
    // A very deep path keeps its first and last parts.
    const KEEP: usize = 6;
    let mut out = String::from("data");
    for (n, part) in path.iter().enumerate() {
        if path.len() > 3 * KEEP && n >= KEEP && n < path.len() - KEEP {
            if n == KEEP {
                out.push_str(&format!("<{} levels>", path.len() - 2 * KEEP));
            }
            continue;
        }
        match part {
            PathPart::Index(i) => out.push_str(&format!("[{i}]")),
            PathPart::Entry(text) => out.push_str(text),
            PathPart::Key(k) => {
                let plain = k
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
                    && k.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
                if plain {
                    out.push('.');
                    out.push_str(k);
                } else {
                    out.push('[');
                    out.push_str(&serde_json::Value::String(k.clone()).to_string());
                    out.push(']');
                }
            }
        }
    }
    out
}

/// A value from the runtime. A function is a [`Value::Function`] in
/// `value`; a refused value is [`Value::Undefined`]. Both are listed by
/// path.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub value: Value,
    /// Every function value, by its path from the value's root.
    pub functions: Vec<(Vec<PathPart>, FnHandle)>,
    /// Every value that can't cross exactly, by path, with what it is
    /// ("a Map object").
    pub refused: Vec<(Vec<PathPart>, String)>,
    /// The value is the text of a Nunjucks `SafeString` a filter returned: Nunjucks
    /// doesn't escape it.
    pub safe: bool,
    /// The value is the text of a Buffer a template's `render` resolved to (a page's render
    /// only): 11ty hands the page's first transform that Buffer when no layout wraps the page.
    pub buffer: bool,
    /// A computed function gave back the very list or object its key already held.
    pub kept: bool,
}

impl Decoded {
    /// True when the whole value crossed: no functions and nothing refused.
    pub fn is_exact(&self) -> bool {
        self.functions.is_empty() && self.refused.is_empty()
    }
}

/// An exception thrown (or a promise rejected) by the site's code.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JsError {
    /// `TypeError`, or empty when a non-Error value was thrown.
    pub name: String,
    pub message: String,
    pub stack: String,
    /// Where the error is reported: the first stack frame inside the
    /// project and outside `node_modules`, else the first frame.
    pub file: Option<PathBuf>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    /// 11ty's own refusal of a JavaScript template ("No JavaScript template
    /// returned from ..."), not the site's code throwing.
    pub invalid: bool,
}

/// Why the runtime can't go on at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeFailure {
    /// What happened, in one line (`Node exited with status 3`).
    pub message: String,
    /// The last lines Node wrote to stderr.
    pub stderr_tail: Vec<String>,
    /// Brrrty stopped the runtime itself (Ctrl-C, SIGTERM): not a failure
    /// of the data.
    pub stopped: bool,
    /// The runtime asks for the build to be run again: it took a shortcut
    /// it can't stand behind for this site, and the next runtime won't.
    pub again: bool,
}

/// The outcome of one request: a value, the site's own exception, a value
/// Brrrty refused to hand on, or a runtime that stopped.
#[derive(Debug, Clone, PartialEq)]
pub enum JsResult<T> {
    Ok(T),
    Thrown(JsError),
    /// The request ran, but its outcome can't be used exactly.
    Refused(Refusal),
    Failed(RuntimeFailure),
}

/// Why a call's outcome can't be used exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The reason, naming the function: it reads what Brrrty can't hand
    /// it, changes its arguments, or returns something that can't cross.
    pub why: String,
    /// The function gave different results for the same data: it keeps
    /// state between calls, so any page's result from it may differ from
    /// 11ty's.
    pub impure: bool,
}

/// A member the calls added to a built-in prototype, which only code that
/// names it can see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedMember {
    pub name: String,
    /// As messages show it: `Array.prototype.last`.
    pub label: String,
}

/// Why the build is refused for members the calls added, if a template or the
/// site's own code names one; the paths are every file the runtime read.
pub type WhoNames<'a> = dyn Fn(&[AddedMember], &[PathBuf]) -> Option<String> + 'a;

impl Refusal {
    pub fn new(why: impl Into<String>) -> Refusal {
        Refusal {
            why: why.into(),
            impure: false,
        }
    }
}

/// Runs one of Brrrty's filters for a JavaScript template's `this`:
/// `(name, arguments)`. `Err` refuses the render, with why.
pub type FilterCall<'a> = dyn FnMut(&str, &[Value]) -> Result<Value, String> + 'a;

/// The start of the name under which the worker asks for `getBundleManagers()[..].addToPage()`,
/// followed by the bundle's name. It writes to the build rather than giving a template a value,
/// so it is answered by the installed [`Filters`] in every request, whatever filters that
/// request's caller has.
pub const ADD_TO_PAGE: &str = "addToPage:";

/// The start of the name under which the worker asks for a bundle's paired shortcode on a
/// `.11ty.js` template's `this` (`this.css(code)`), followed by the bundle's name.
pub const BUNDLE_THIS: &str = "bundleThis:";

/// Brrrty's filters by name, shared: see [`JsRuntime::set_filters`].
pub type Filters = std::sync::Arc<dyn Fn(&str, &[Value]) -> Result<Value, String> + Send + Sync>;

/// A JavaScript template or layout (`.11ty.js`) loaded in the runtime: its
/// instance stays there, by this id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TemplateId(pub u64);

/// What loading a JavaScript template gave: its id, and its data (what
/// 11ty takes as its front matter).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedTemplate {
    pub id: TemplateId,
    pub data: Decoded,
    /// The instance turns into text its own way (`toString`, ...), not as `[object Object]`.
    pub own_text: bool,
    /// For a layout: what loading it waits for.
    pub load: LoadTime,
}

/// What loading a JavaScript layout waits for, which decides where 11ty adds its pages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LoadTime {
    /// Its own file only: a known number of microtasks.
    #[default]
    Known,
    /// Modules it imports too, none of which awaits as it loads: more microtasks, but still no
    /// wait for the disk or a timer.
    Longer,
    /// Maybe a timer, the disk or the network: a promise in its data, or a top-level `await` in it
    /// or in a module it imports (or in one that can't be read). So it may also be done after what
    /// waits for the disk.
    Outside,
}

/// Where a JavaScript data file waits for more than other promises: for a timer, the disk or the
/// network. That decides which of its templates 11ty holds up together. In order of how little is
/// then known of their places, so a file that does both has the greater.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum DataWait {
    /// Nowhere.
    #[default]
    None,
    /// As it loads (a top-level `await`), which it does once: all its templates wait as long.
    Load,
    /// In the function it exports, which 11ty calls for each template: each waits for its own call.
    Call,
}

/// What `render_string` renders: a string or, for a permalink call on a page with no permalink,
/// what 11ty gives the extension's `compileOptions.permalink` then.
#[derive(Debug, Clone, Copy)]
pub enum Contents<'a> {
    Text(&'a str),
    /// The text of a file that `renderFile` renders: 11ty compiles it anew each time.
    File(&'a str),
    /// `undefined`: no `permalink`, `null` or `""`.
    Undefined,
    /// `false`: `permalink: false`.
    False,
}

/// An operation the pages make while they build, for [`JsRuntime::begin`].
#[derive(Debug, Clone, Copy)]
pub enum Op<'a> {
    /// [`JsRuntime::call`].
    Call {
        f: FnHandle,
        this: This<'a>,
        args: &'a [Value],
        settle: Settle,
    },
    /// Call each function in turn with `this` and `args`, awaiting it: the first with
    /// `args[0]`, each one after it with the text the one before gave. The results are one for
    /// each function that ran, and only the last holds its value.
    Chain {
        fns: &'a [FnHandle],
        this: This<'a>,
        args: &'a [Value],
    },
    /// The render `unit` ([`crate::functions::Unit::id`]) is over: refused when one of its calls
    /// changed what its page was given before.
    RenderOver { unit: u64 },
    /// [`JsRuntime::page_once`].
    PageOnce {
        data: &'a Value,
        traps: &'a [(String, String)],
        defaults: &'a [String],
        f: FnHandle,
        hook: Option<Hook<'a>>,
    },
    /// [`JsRuntime::page_open_with_vars`]: the results are the open's and
    /// each function's list, or the one that failed.
    PageOpenWithVars {
        data: &'a Value,
        traps: &'a [(String, String)],
        defaults: &'a [String],
        functions: &'a [FnHandle],
        keys: &'a [String],
    },
    /// [`JsRuntime::page_run`].
    PageRun {
        page: PageId,
        steps: &'a [PageStep<'a>],
    },
    /// [`JsRuntime::render`].
    Render {
        template: TemplateId,
        data: &'a Value,
        first: Option<&'a Value>,
        traps: &'a [(String, String)],
    },
    /// [`JsRuntime::render_string`].
    RenderString {
        ext: &'a str,
        file: &'a Path,
        content: Contents<'a>,
        data: &'a Value,
        traps: &'a [(String, String)],
        permalink: bool,
    },
}

/// An operation begun (see [`JsRuntime::begin`]).
pub enum Begun {
    /// It is over already.
    Done(Finished),
    /// It was sent: wait for it without holding the runtime, then hand
    /// what came to [`JsRuntime::finish`].
    Sent(Box<dyn Pending>),
}

/// An operation on its way.
pub trait Pending: Send {
    /// Wait for it, answering the runtime's questions (a filter a
    /// JavaScript template calls on `this`) with `filters`.
    fn wait(self: Box<Self>, filters: &mut FilterCall<'_>) -> Waited;
}

/// What came of a [`Pending`] operation, for the runtime that sent it.
pub struct Waited(pub Box<dyn std::any::Any + Send>);

/// How an operation ended.
pub enum Finished {
    /// Its results, and the page it opened.
    Results {
        results: Vec<JsResult<Decoded>>,
        page: Option<PageId>,
    },
    /// The runtime lost the values it referred to before it ran (another
    /// page's call changed one): begin it again.
    Again,
}

/// The custom extension (`addExtension`) whose `compileOptions.permalink` function a permalink
/// goes through, and the template file it is for.
#[derive(Debug, Clone, Copy)]
pub struct Hook<'a> {
    pub ext: &'a str,
    pub file: &'a std::path::Path,
}

/// One step of a page's computed data, for [`JsRuntime::page_run`].
#[derive(Debug, Clone, Copy)]
pub enum PageStep<'a> {
    /// Call the permalink function with the page's data, as 11ty's `renderPermalink` does: the
    /// extension's hook gets the function first.
    Permalink(FnHandle, Hook<'a>),
    /// Call the function with the page's data, and set its result at the
    /// dotted key.
    Call(FnHandle, Option<&'a str>),
    /// Set the dotted key to the value.
    Set(&'a str, &'a Value),
}

/// One page's data, kept in the runtime while its computed values run, as
/// 11ty keeps one data object per page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageId(pub u64);

/// A JavaScript runtime that loads data files and calls the functions in
/// them, one request at a time.
/// The filters of 11ty's own that the worker runs itself, with JavaScript twins of Brrrty's Rust
/// ones (`url`, `slug`, `slugify`), so a template that calls them asks Brrrty nothing.
#[derive(Debug, Default, Clone)]
pub struct Twins {
    /// The names whose filter in Brrrty's table is still 11ty's own: a name a config, a plugin or
    /// the i18n plugin replaced is not here.
    pub names: Vec<String>,
    /// The config's `pathPrefix`, which the `url` filter adds.
    pub path_prefix: String,
}

/// Whether a function's result follows from its arguments alone (see [`JsRuntime::purity`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purity {
    /// It may not: call it every time.
    Unknown,
    /// Proven from its own text, which uses nothing but its own names and stateless built-ins.
    /// The proof is about plain arguments: text, numbers, booleans, and lists and objects of
    /// those.
    Proven,
    /// Proven for arguments with `Date`s in them too: it can't change one.
    ProvenDates,
    /// The site says so (`{ brrrtyPure: true }`), for any argument.
    Declared,
    /// Its text only looks up the template's variable named by its argument, as
    /// `this.getVariables()[name]`: it follows the arguments and what that variable holds.
    LooksUp,
    /// It may be proven, but that takes the debugger and a parse of its file: ask with `prove` once
    /// the calls it would have saved took longer.
    Unproven,
}

/// With more orders than this to start the computed functions in, they aren't checked (see
/// [`JsRuntime::starts`]).
pub const MOST_STARTS: usize = 32;

/// See [`JsRuntime::kept_calls`].
pub struct KeptFile {
    pub file: PathBuf,
    /// Writes the file whole or not at all; whether it did.
    pub write: fn(&Path, &[u8]) -> bool,
}

/// See [`JsRuntime::reads_of_this`].
#[derive(Clone, Debug, Default)]
pub struct ThisReads {
    /// The names it reads as `this.page.name`, all it reads of its `this`.
    pub names: Vec<String>,
    /// The arguments it reads a member by: only a call where each is a text that isn't in `not`
    /// may be answered from before.
    pub keys: Vec<usize>,
    pub not: std::collections::HashSet<String>,
}

pub trait JsRuntime: Send {
    /// The data 11ty hands an exported function (`addGlobalData` values and
    /// `eleventy`), sent once before any file loads.
    fn set_argument(&mut self, arg: &Value) -> JsResult<()>;
    /// Import `file` (absolute) as 11ty does; when `call` and the export is
    /// a function, call it with the argument and await it.
    fn load(&mut self, file: &Path, call: bool) -> JsResult<Decoded>;
    /// What the data file `file` waited for in any [`JsRuntime::load`] so far.
    fn waited(&self, _file: &Path) -> DataWait {
        DataWait::None
    }
    /// Whether the function `file` exports gave other lists and objects on a second
    /// [`JsRuntime::load`], equal or not.
    fn made_anew(&self, _file: &Path) -> bool {
        false
    }
    /// Evaluate the `---js` front matter `code` of `file` as 11ty 3 does: top-level
    /// declarations become the data (a block starting with `{` is an object literal).
    fn front_matter(&mut self, _code: &str, _file: &Path, _input_path: &str) -> JsResult<Decoded> {
        JsResult::Refused(Refusal::new(
            "this runtime can't evaluate front matter".to_string(),
        ))
    }

    /// Keep `data` (a page's data) as page `id` until [`JsRuntime::scope_close`],
    /// for the expressions of its WebC components: it crosses once per page
    /// render, not once per expression.
    fn scope_open(&mut self, _id: u64, _data: &Value) -> JsResult<()> {
        JsResult::Refused(Refusal::new(
            "this runtime can't evaluate expressions".to_string(),
        ))
    }

    /// Forget page `id`.
    fn scope_close(&mut self, _id: u64) -> JsResult<()> {
        JsResult::Ok(())
    }

    /// Run the `<script webc:setup>` `code` of the component `key` (read from `file`) for page
    /// `id`, over the page's data. What it declares at the top level stays in the runtime, as
    /// the data of that component's expressions (`setup` in [`JsRuntime::eval_expression`]).
    fn eval_setup(&mut self, _id: u64, _key: &str, _file: &str, _code: &str) -> JsResult<Decoded> {
        JsResult::Refused(Refusal::new(
            "this runtime can't run a `webc:setup` script".to_string(),
        ))
    }

    /// Evaluate the JavaScript expression `code` for page `id`, with the keys of the object
    /// `local` as its variables, over what the component `setup` declared (see
    /// [`JsRuntime::eval_setup`]), the keys of `under`, and the page's data (its keys too when
    /// [`ExprMode::page_data`]; `$data` is always the page's data) (WebC's `@text`, `:attr`, `webc:if` and
    /// `webc:for` read data this way). A throw refuses, naming the expression.
    fn eval_expression(
        &mut self,
        _id: u64,
        _mode: ExprMode,
        _code: &str,
        _local: &Value,
        _under: &Value,
        _setup: Option<&str>,
    ) -> JsResult<Decoded> {
        JsResult::Refused(Refusal::new(
            "this runtime can't evaluate expressions".to_string(),
        ))
    }

    /// Parse the YAML front matter `text` of `file` with the config's `engines.yaml.parse`
    /// (`setFrontMatterParsingOptions`); the result is the page's data.
    fn front_matter_yaml(
        &mut self,
        _text: &str,
        _file: &Path,
        _input_path: &str,
    ) -> JsResult<Decoded> {
        JsResult::Refused(Refusal::new(
            "this runtime can't parse front matter".to_string(),
        ))
    }

    /// Import the site's 11ty config file (absolute) as 11ty does and call
    /// its export with a recording `eleventyConfig`. The value is
    /// `{ returned, values, functions, unsupported }`.
    fn load_config(&mut self, _file: &Path) -> JsResult<Decoded> {
        JsResult::Refused(Refusal::new(
            "this runtime can't load an 11ty config".to_string(),
        ))
    }
    /// The text of `f`, a function of a page's data, as a tree of the parts Brrrty can follow by
    /// itself (`worker/plain.mjs` makes it). `None` when it can't follow any.
    fn plain_tree(&mut self, _f: FnHandle) -> Option<Value> {
        None
    }
    /// Whether the same arguments always give `f`'s same result, and how that is known.
    /// Without `prove` it is only looked at when that is quick ([`Purity::Unproven`]).
    fn purity(&mut self, _f: FnHandle, _prove: bool) -> Purity {
        Purity::Unknown
    }
    /// Whether all `f` does is give JavaScript's own `JSON.stringify` of its first argument.
    fn only_gives_json(&mut self, _f: FnHandle) -> bool {
        false
    }
    /// All that the results of `f`, a [`Purity::Proven`] function, follow from besides its arguments: its
    /// text, what it uses from around it, Node and where it runs. In a build where this is the same,
    /// the same call gives the same. `None` when unsure. `dated`: it is for calls given a `Date`, whose
    /// results follow from the time zone, so it mustn't change from then on.
    fn print_of(&mut self, _f: FnHandle, _dated: bool) -> Option<String> {
        None
    }
    /// Where results may be kept for the next build, if anywhere.
    fn kept_calls(&self) -> Option<KeptFile> {
        None
    }
    /// Whether what [`JsRuntime::purity`] proves holds for a Nunjucks `SafeString` among the arguments
    /// too: the class has no code but Nunjucks's own.
    fn proof_takes_safe_strings(&mut self) -> bool {
        false
    }
    /// Whether the functions' calls are run again in another order, to see that they give the same.
    fn checks_order(&self) -> bool {
        true
    }
    /// The pages are about to render: what [`JsRuntime::reads_of_this`] goes by of the site's
    /// code is what is known of it now, whatever their calls return later.
    fn pages_begin(&mut self) {}

    /// Whether a call of `f` may be answered with what the same call gave before, whatever was
    /// called in between: then what that takes. `None` when unsure. See [`ThisReads`].
    fn reads_of_this(&mut self, _f: FnHandle) -> Option<ThisReads> {
        None
    }
    /// The names `f` reads as `this.ctx.name`, when that is all it reads of `this.ctx`. `None` when
    /// unsure.
    fn reads_of_ctx(&mut self, _f: FnHandle) -> Option<Vec<String>> {
        None
    }
    /// Whether the check that runs calls again in another order leaves this transform's calls
    /// out, as they provably touch no state other calls share. `false` when there is no check.
    fn skips_check(&mut self, _f: FnHandle) -> bool {
        false
    }
    /// Call a function value from a template with `this` and `args`.
    fn call(
        &mut self,
        f: FnHandle,
        this: This<'_>,
        args: &[Value],
        settle: Settle,
    ) -> JsResult<Decoded>;
    /// Keep `data` as a page's data object. Each of `traps` (a top-level
    /// key and why) is a key Brrrty can't supply: reading it refuses the
    /// call. Each of `defaults` (a dotted computed key) that is undefined
    /// is set to `""`, as 11ty's computed data proxy does.
    fn page_open(
        &mut self,
        data: &Value,
        traps: &[(String, String)],
        defaults: &[String],
    ) -> JsResult<PageId>;
    /// The keys `f` reads of the page's data, as 11ty's
    /// `ComputedDataProxy.findVarsUsed` finds them (`keys` are the page's
    /// computed keys).
    fn page_vars(&mut self, page: PageId, f: FnHandle, keys: &[String]) -> JsResult<Vec<String>>;
    /// Call `f` with the page's data, as 11ty calls a computed function or
    /// a permalink function, awaiting it; with `set`, store the result at
    /// that dotted key of the page's data.
    fn page_call(&mut self, page: PageId, f: FnHandle, set: Option<&str>) -> JsResult<Decoded>;
    /// Set a dotted key of the page's data, as 11ty's `lodash.set` does.
    fn page_set(&mut self, page: PageId, key: &str, value: &Value) -> JsResult<()>;
    /// Forget the page's data.
    fn page_close(&mut self, page: PageId);
    /// Begin an operation. A runtime that can run several at once sends it
    /// and gives back [`Begun::Sent`]: the render threads then wait for
    /// their results at the same time, and the runtime never waits on
    /// Brrrty between one request and the next. Any other runs it here.
    fn begin(&mut self, op: Op<'_>, filters: &mut FilterCall<'_>) -> Begun {
        let results = match op {
            Op::Call {
                f,
                this,
                args,
                settle,
            } => vec![self.call(f, this, args, settle)],
            Op::Chain { fns, this, args } => {
                let mut args = args.to_vec();
                let mut results = Vec::with_capacity(fns.len());
                for f in fns {
                    let r = self.call(*f, this, &args, Settle::Await);
                    let text = match &r {
                        JsResult::Ok(d) if matches!(d.value, Value::String(_)) => d.value.clone(),
                        JsResult::Ok(_)
                        | JsResult::Thrown(_)
                        | JsResult::Refused(_)
                        | JsResult::Failed(_) => {
                            results.push(r);
                            break;
                        }
                    };
                    results.push(r);
                    args[0] = text;
                    args.truncate(2);
                }
                results
            }
            Op::RenderOver { unit: _ } => vec![JsResult::Ok(Decoded {
                value: Value::Null,
                functions: Vec::new(),
                refused: Vec::new(),
                safe: false,
                buffer: false,
                kept: false,
            })],
            Op::PageOnce {
                data,
                traps,
                defaults,
                f,
                hook: _,
            } => vec![self.page_once(data, traps, defaults, f)],
            Op::PageOpenWithVars {
                data,
                traps,
                defaults,
                functions,
                keys,
            } => {
                return Begun::Done(
                    match self.page_open_with_vars(data, traps, defaults, functions, keys) {
                        JsResult::Ok((page, found)) => Finished::Results {
                            results: std::iter::once(Value::Null)
                                .chain(found.into_iter().map(|list| {
                                    Value::Array(std::sync::Arc::new(
                                        list.into_iter().map(|s| Value::String(s.into())).collect(),
                                    ))
                                }))
                                .map(|value| {
                                    JsResult::Ok(Decoded {
                                        value,
                                        functions: Vec::new(),
                                        refused: Vec::new(),
                                        safe: false,
                                        buffer: false,
                                        kept: false,
                                    })
                                })
                                .collect(),
                            page: Some(page),
                        },
                        JsResult::Thrown(e) => Finished::Results {
                            results: vec![JsResult::Thrown(e)],
                            page: None,
                        },
                        JsResult::Refused(r) => Finished::Results {
                            results: vec![JsResult::Refused(r)],
                            page: None,
                        },
                        JsResult::Failed(f) => Finished::Results {
                            results: vec![JsResult::Failed(f)],
                            page: None,
                        },
                    },
                );
            }
            Op::PageRun { page, steps } => self.page_run(page, steps),
            Op::Render {
                template,
                data,
                first,
                traps,
            } => vec![self.render(template, data, first, traps, filters)],
            Op::RenderString {
                ext,
                file,
                content,
                data,
                traps,
                permalink,
            } => vec![self.render_string(ext, file, content, data, traps, permalink, filters)],
        };
        Begun::Done(Finished::Results {
            results,
            page: None,
        })
    }
    /// What came of an operation [`JsRuntime::begin`] sent.
    fn finish(&mut self, _waited: Waited) -> Finished {
        Finished::Results {
            results: vec![JsResult::Failed(RuntimeFailure {
                message: "this runtime sends nothing ahead".into(),
                stderr_tail: Vec::new(),
                stopped: false,
                again: false,
            })],
            page: None,
        }
    }
    /// [`JsRuntime::page_open`], one [`JsRuntime::page_call`] of `f` with
    /// nothing set, and [`JsRuntime::scope_close`]: a permalink function
    /// called for a page with no computed data open.
    fn page_once(
        &mut self,
        data: &Value,
        traps: &[(String, String)],
        defaults: &[String],
        f: FnHandle,
    ) -> JsResult<Decoded> {
        let page = match self.page_open(data, traps, defaults) {
            JsResult::Ok(p) => p,
            JsResult::Thrown(e) => return JsResult::Thrown(e),
            JsResult::Refused(r) => return JsResult::Refused(r),
            JsResult::Failed(f) => return JsResult::Failed(f),
        };
        let r = self.page_call(page, f, None);
        self.page_close(page);
        r
    }
    /// [`JsRuntime::page_open`], then [`JsRuntime::page_vars`] of each of
    /// `functions` in order: the page, and what each reads. When one of
    /// them gives no list, the page is closed and that is the result.
    fn page_open_with_vars(
        &mut self,
        data: &Value,
        traps: &[(String, String)],
        defaults: &[String],
        functions: &[FnHandle],
        keys: &[String],
    ) -> JsResult<(PageId, Vec<Vec<String>>)> {
        let page = match self.page_open(data, traps, defaults) {
            JsResult::Ok(p) => p,
            JsResult::Thrown(e) => return JsResult::Thrown(e),
            JsResult::Refused(r) => return JsResult::Refused(r),
            JsResult::Failed(f) => return JsResult::Failed(f),
        };
        let mut found = Vec::with_capacity(functions.len());
        for f in functions {
            match self.page_vars(page, *f, keys) {
                JsResult::Ok(list) => found.push(list),
                other => {
                    self.page_close(page);
                    return match other {
                        JsResult::Thrown(e) => JsResult::Thrown(e),
                        JsResult::Refused(r) => JsResult::Refused(r),
                        JsResult::Failed(f) => JsResult::Failed(f),
                        JsResult::Ok(_) => unreachable!("handled above"),
                    };
                }
            }
        }
        JsResult::Ok((page, found))
    }
    /// The `steps` in order, each as [`JsRuntime::page_call`] or
    /// [`JsRuntime::page_set`] would run it. The list ends with the first
    /// result that isn't a value (a runtime may have run the steps after
    /// it all the same: nothing is made of them).
    fn page_run(&mut self, page: PageId, steps: &[PageStep<'_>]) -> Vec<JsResult<Decoded>> {
        let mut out = Vec::with_capacity(steps.len());
        for step in steps {
            let r = match step {
                PageStep::Call(f, set) => self.page_call(page, *f, *set),
                PageStep::Permalink(f, _) => self.page_call(page, *f, None),
                PageStep::Set(key, value) => match self.page_set(page, key, value) {
                    JsResult::Ok(()) => JsResult::Ok(Decoded {
                        value: Value::Undefined,
                        functions: Vec::new(),
                        refused: Vec::new(),
                        safe: false,
                        buffer: false,
                        kept: false,
                    }),
                    JsResult::Thrown(e) => JsResult::Thrown(e),
                    JsResult::Refused(r) => JsResult::Refused(r),
                    JsResult::Failed(f) => JsResult::Failed(f),
                },
            };
            let stop = !matches!(r, JsResult::Ok(_));
            out.push(r);
            if stop {
                break;
            }
        }
        out
    }
    /// Every file the site's code read or loaded so far, absolute.
    fn reads(&mut self) -> JsResult<Vec<PathBuf>>;
    /// The files Node loaded as code (or as JSON, with `require` or `import`) so far, absolute.
    /// `None` where that can't be told.
    fn loaded(&mut self) -> Option<Vec<PathBuf>> {
        None
    }
    /// The global data files are loaded: each of their values that a later
    /// one changed (by its file), as it is now, which is what 11ty's pages
    /// see.
    fn loads_changed(&mut self) -> JsResult<Vec<(PathBuf, Decoded)>>;
    /// The data files are loaded; what follows are the pages' calls.
    /// `Refused` when a template or directory data file changed a value
    /// another file gave, or a built-in prototype.
    fn begin_calls(&mut self) -> JsResult<()>;
    /// Brrrty's filters, which JavaScript calls on `this` (a template, a
    /// computed or permalink function): `(name, arguments)`.
    fn set_filters(&mut self, filters: Filters);
    /// The names 11ty puts on a JavaScript template's `this` as functions
    /// (its filters and shortcodes), in its order. Sent before any template
    /// loads.
    fn template_setup(
        &mut self,
        filters: &[String],
        node: &[(String, u32)],
        bundles: &[String],
        twins: &Twins,
    ) -> JsResult<()>;
    /// Set up the config's markdown library (`library` renders with it) as 11ty does when it reads
    /// the first `.md` template: before any page's call, as the site's filters may share it.
    fn markdown_setup(&mut self, library: FnHandle) -> JsResult<()>;
    /// Import the JavaScript template or layout `file` (absolute) as 11ty
    /// does, make its instance, and read its `data`.
    fn load_template(&mut self, file: &Path, layout: bool) -> JsResult<LoadedTemplate>;
    /// Make a template of `file` (absolute), a file of the custom extension `ext` the JS config
    /// added (`addExtension`): its `content` (the file without its front matter) goes to the
    /// extension's `compile`, and the page's data to the render function that makes.
    fn load_custom_template(
        &mut self,
        file: &Path,
        ext: &str,
        content: &str,
        layout: bool,
    ) -> JsResult<LoadedTemplate>;
    /// Render a loaded template with the page's `data` (for a layout, with
    /// `content`), as 11ty's JavaScript engine does: `first` is the `page`
    /// 11ty's first render of it set as `this.page`. Each of `traps` (a
    /// top-level key and why) is a key Brrrty can't supply. A filter the
    /// template calls on `this` runs as `filters(name, arguments)`; `Err`
    /// refuses the render with why.
    fn render(
        &mut self,
        template: TemplateId,
        data: &Value,
        first: Option<&Value>,
        traps: &[(String, String)],
        filters: &mut FilterCall<'_>,
    ) -> JsResult<Decoded>;
    /// Render `content` with the `compile` of the custom extension `ext` (`addExtension`), as
    /// 11ty does an `eleventyComputed` string of a page of that extension: `compile(content,
    /// file)` makes the render function (once per extension, file and content), which `data`
    /// goes to. With `permalink`, `content` is a permalink: the extension's
    /// `compileOptions.permalink(content, file)` decides how it renders (a function it returns is
    /// called with `data`; a string goes through `compile`).
    #[allow(clippy::too_many_arguments)]
    fn render_string(
        &mut self,
        ext: &str,
        file: &Path,
        content: Contents<'_>,
        data: &Value,
        traps: &[(String, String)],
        permalink: bool,
        filters: &mut FilterCall<'_>,
    ) -> JsResult<Decoded>;
    /// The data of every page is computed, and no page has rendered: what comes after is never
    /// called before what came so far, in 11ty either. As [`JsRuntime::contents_done`].
    fn data_done(&mut self) {}
    /// One of Brrrty's own templates looked at a property that a call set on a collection item
    /// ([`crate::traps::item_write_seen`] says `why`): asks for the build to be run again with such
    /// calls refused, which is the failure this gives.
    fn item_write_seen(&mut self, _why: &str) -> JsResult<Decoded> {
        JsResult::Ok(Decoded {
            value: Value::Undefined,
            functions: Vec::new(),
            refused: Vec::new(),
            safe: false,
            buffer: false,
            kept: false,
        })
    }
    /// Once every template has rendered: each computed key whose function returned a list or object
    /// that changed afterwards, with why that refuses a build where a page shows the key.
    fn returned_changed(&mut self) -> JsResult<Vec<(String, String)>> {
        JsResult::Ok(Vec::new())
    }
    /// The content of every page has rendered, and no layout has: what comes after is never
    /// called before what came so far, in 11ty either. The check [`JsRuntime::verify`] makes
    /// can begin.
    fn contents_done(&mut self) {}
    /// Whether the calls of `units` ([`crate::functions::Unit::id`]), the transforms of some pages,
    /// show nothing that keeps the others' from being checked before they are made
    /// ([`JsRuntime::plan`]). Of no units, just before the first of
    /// them: whether it may be so.
    fn can_plan(&mut self, _units: &[u64]) -> bool {
        false
    }
    /// `op` will be made, in the render this thread is in ([`crate::functions::unit`]), and is the
    /// last of its calls.
    fn plan(&mut self, _op: Op<'_>) {}
    /// Everything there is to call has been called or planned: check it while the planned calls are
    /// made. The renders of the planned ones, in the order to make them in; `None` when nothing is
    /// checked ahead, and any order will do.
    fn check_planned(&mut self) -> Option<Vec<u64>> {
        None
    }
    /// Whether a computed function called with a [`crate::traps::computed_page`] waited: it returned
    /// a promise that hadn't settled.
    fn computed_waited(&self) -> bool {
        false
    }
    /// Whether a computed function read another page's key after it had waited (see
    /// [`crate::traps::LateReads::Steps`]): only the order check tells what it holds then.
    fn computed_read_late(&self) -> bool {
        false
    }
    /// Calls made with [`crate::traps::FollowWrites::Add`] wrote onto other pages' data, one of the
    /// computed functions waited ([`JsRuntime::computed_waited`]), a page has two, or the order 11ty
    /// adds the pages in isn't known. 11ty starts them all at once, in an order of the pages like
    /// these: the check does too, in each. None, or more than
    /// [`MOST_STARTS`]: the orders can't be told, or tried, and the check fails.
    fn starts(&mut self, _orders: Vec<Vec<usize>>) {}
    /// Further orders for [`JsRuntime::starts`], tried where none wrote onto other pages' data and
    /// without loading the data again: one in which the calls give something else is then tried as
    /// those of `starts` are.
    fn starts_again(&mut self, _orders: Vec<Vec<usize>>) {}
    /// Check that no call's result depended on the calls made before it:
    /// run the same calls again, in fresh runtimes, in other orders, and
    /// compare every result. `Refused` (marked impure) names the first
    /// difference.
    ///
    /// `names` is asked first when the calls added members to the built-in
    /// prototypes that only code naming them can see.
    ///
    /// Each render of `left` ([`crate::functions::Unit::id`]) is given the lists in the order it left
    /// them, but for the first to reorder a list. Gives those that then showed something else, or
    /// reordered a list again, or that weren't checked: where 11ty rendered another page before them
    /// that left the lists so, they may not be as in 11ty.
    fn verify_with(&mut self, left: &[u64], names: &WhoNames<'_>) -> JsResult<Vec<u64>>;
    /// [`Self::verify_with`] with no such render, for a caller that can't say
    /// what names an added member: any is refused.
    fn verify(&mut self) -> JsResult<()> {
        let names: &WhoNames<'_> = &|added, _| {
            added
                .first()
                .map(|m| format!("a function the pages call adds `{}`", m.label))
        };
        match self.verify_with(&[], names) {
            JsResult::Ok(_) => JsResult::Ok(()),
            JsResult::Thrown(e) => JsResult::Thrown(e),
            JsResult::Refused(r) => JsResult::Refused(r),
            JsResult::Failed(f) => JsResult::Failed(f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_read_like_javascript() {
        let p = [
            PathPart::Key("posts".into()),
            PathPart::Index(3),
            PathPart::Key("a b".into()),
            PathPart::Key("$ok_1".into()),
        ];
        assert_eq!(path_text(&p), r#"data.posts[3]["a b"].$ok_1"#);
        assert_eq!(path_text(&[]), "data");
    }

    #[test]
    fn a_very_deep_path_keeps_its_ends() {
        let p: Vec<PathPart> = (0..40).map(|_| PathPart::Key("c".into())).collect();
        assert_eq!(path_text(&p), "data.c.c.c.c.c.c<28 levels>.c.c.c.c.c.c");
    }
}

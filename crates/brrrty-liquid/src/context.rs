//! Render-time values and state: LiquidJS's drops, scopes and registers.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};

use indexmap::IndexMap;
use std::rc::Rc;
use std::sync::Arc;

use brrrty_js::{Value, js_number_to_string};

use crate::lexer::json_string;

/// A value during rendering. LiquidJS keeps `nil`, `empty`, `blank`,
/// `forloop` and `block` as drops, objects with their own comparison and
/// printing rules, until a tag or filter needs a plain value.
#[derive(Debug, Clone)]
pub(crate) enum Val {
    V(Value),
    /// `nil` and `null`: equal to null and undefined only, and never
    /// greater or less than anything.
    Nil,
    /// `empty`: equal to empty strings, arrays and objects, but not to
    /// another `empty`.
    Empty,
    /// `blank`: like `empty`, and also equal to `false`, null, undefined
    /// and whitespace-only strings.
    Blank,
    /// `forloop` or `tablerowloop`. Shared, so a copy made by `assign`
    /// sees the loop advance.
    Loop(Rc<LoopDrop>),
    /// `block` inside `{% block %}`, and what its `super` renders.
    Block(crate::tags::layout::Parent),
}

impl Val {
    pub fn undefined() -> Val {
        Val::V(Value::Undefined)
    }

    pub fn string(s: impl Into<Arc<str>>) -> Val {
        Val::V(Value::String(s.into()))
    }

    pub fn number(n: f64) -> Val {
        Val::V(Value::Number(n))
    }

    pub fn bool(b: bool) -> Val {
        Val::V(Value::Bool(b))
    }

    /// LiquidJS's `toValue`: a drop's `valueOf()`.
    pub fn to_value(&self) -> Value {
        match self {
            Val::V(v) => v.clone(),
            Val::Nil => Value::Null,
            Val::Empty | Val::Blank => Value::String("".into()),
            Val::Loop(d) => Value::String(d.json().into()),
            // BlockDrop's valueOf is Object.prototype.valueOf: the drop itself.
            Val::Block(_) => Value::Object(Default::default()),
        }
    }

    /// JavaScript truthiness of the value as it is, so every drop is
    /// truthy. This is what `||` sees in LiquidJS's tag code.
    pub fn js_truthy(&self) -> bool {
        match self {
            Val::V(v) => v.js_truthy(),
            _ => true,
        }
    }

    pub fn is_undefined(&self) -> bool {
        matches!(self, Val::V(Value::Undefined))
    }

    /// Whether this is one of LiquidJS's comparable drops, which decide
    /// `==`, `<` and the rest themselves.
    pub fn is_comparable(&self) -> bool {
        matches!(self, Val::Nil | Val::Empty | Val::Blank)
    }

    /// `JSON.stringify(v)`, where `undefined` gives `None`.
    pub fn json(&self) -> Option<String> {
        match self {
            Val::V(v) => json(v),
            Val::Loop(d) => Some(d.json()),
            // Drops have no own enumerable properties worth printing.
            Val::Nil | Val::Empty | Val::Blank | Val::Block(_) => Some("{}".into()),
        }
    }
}

/// LiquidJS's `ForloopDrop` and `TablerowloopDrop`.
#[derive(Debug)]
pub(crate) struct LoopDrop {
    pub i: Cell<usize>,
    pub length: usize,
    /// `variable-collection`, as written.
    pub name: String,
    /// `Some` for `tablerowloop`.
    pub cols: Option<Val>,
}

impl LoopDrop {
    pub fn new(length: usize, name: String, cols: Option<Val>) -> LoopDrop {
        LoopDrop {
            i: Cell::new(0),
            length,
            name,
            cols,
        }
    }

    pub fn next(&self) {
        self.i.set(self.i.get() + 1);
    }

    fn cols_number(&self) -> f64 {
        self.cols
            .as_ref()
            .map_or(f64::NAN, |c| c.to_value().to_js_number())
    }

    /// `Math.floor(i / cols) + 1`.
    pub fn row(&self) -> f64 {
        (self.i.get() as f64 / self.cols_number()).floor() + 1.0
    }

    /// `i % cols`.
    pub fn col0(&self) -> f64 {
        self.i.get() as f64 % self.cols_number()
    }

    /// A property, as `readProperty` finds it on the drop: own fields and
    /// methods, which it calls. Anything else is undefined.
    pub fn get(&self, key: &str) -> Val {
        let i = self.i.get() as f64;
        let len = self.length as f64;
        let tablerow = self.cols.is_some();
        match key {
            "i" => Val::number(i),
            "length" => Val::number(len),
            "name" => Val::string(self.name.as_str()),
            "index0" => Val::number(i),
            "index" => Val::number(i + 1.0),
            "first" => Val::bool(i == 0.0),
            "last" => Val::bool(i == len - 1.0),
            "rindex" => Val::number(len - i),
            "rindex0" => Val::number(len - i - 1.0),
            "next" => {
                self.next();
                Val::undefined()
            }
            "valueOf" => Val::string(self.json()),
            "cols" if tablerow => self.cols.clone().unwrap_or_else(Val::undefined),
            "row" if tablerow => Val::number(self.row()),
            "col0" if tablerow => Val::number(self.col0()),
            "col" if tablerow => Val::number(self.col0() + 1.0),
            "col_first" if tablerow => Val::bool(self.col0() == 0.0),
            "col_last" if tablerow => Val::bool(matches!(
                self.cols,
                Some(Val::V(Value::Number(c))) if self.col0() + 1.0 == c
            )),
            _ => Val::undefined(),
        }
    }

    /// `JSON.stringify(this)`, which is also its `valueOf()`.
    pub fn json(&self) -> String {
        let mut out = format!(
            "{{\"i\":{},\"length\":{},\"name\":{}",
            self.i.get(),
            self.length,
            json_str(&self.name)
        );
        if let Some(cols) = &self.cols
            && let Some(c) = cols.json()
        {
            out.push_str(",\"cols\":");
            out.push_str(&c);
        }
        out.push('}');
        out
    }
}

fn json_str(s: &str) -> String {
    json_string(&s.encode_utf16().collect::<Vec<_>>())
}

/// `JSON.stringify(v)` without spacing. `None` for undefined, and for a
/// value holding a collection item, which can't be read whole.
pub fn json(v: &Value) -> Option<String> {
    Some(match v {
        // JSON.stringify gives undefined for a function, as for undefined.
        Value::Undefined | Value::Function(_) => return None,
        // Only printing a URL crosses; serializing it is a trap.
        Value::Url(_) => {
            brrrty_js::functions::used_url("serializes");
            return None;
        }
        Value::Printable(_) => {
            brrrty_js::functions::used_printable("serializes");
            return None;
        }
        Value::Refused(what) => {
            brrrty_js::functions::used_refused(what, "serializes");
            return None;
        }
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) if n.is_finite() => js_number_to_string(*n),
        Value::Number(_) => "null".into(),
        Value::String(s) => json_str(s),
        Value::Array(a) => {
            let items: Vec<String> = a
                .iter()
                .map(|x| json(x).unwrap_or_else(|| "null".into()))
                .collect();
            format!("[{}]", items.join(","))
        }
        Value::Map(_) => "{}".into(),
        Value::Object(o) => {
            // A trap (a collection item) refuses the page: stop there.
            let items: Vec<String> = Value::js_entries_or_trap(o)?
                .into_iter()
                .filter_map(|(k, v)| Some(format!("{}:{}", json_str(k), json(v)?)))
                .collect();
            format!("{{{}}}", items.join(","))
        }
        // `toJSON` of an Invalid Date is `null`.
        Value::Date(d) if d.time().is_none() => "null".into(),
        Value::Date(d) => {
            // `toISOString`: a year outside 0-9999 has a sign and six digits.
            let utc = d.time().expect("a valid Date").with_timezone(&chrono::Utc);
            let year = chrono::Datelike::year(&utc);
            let year = if (0..=9999).contains(&year) {
                format!("{year:04}")
            } else {
                format!(
                    "{}{:06}",
                    if year < 0 { '-' } else { '+' },
                    year.unsigned_abs()
                )
            };
            format!("\"{year}-{}\"", utc.format("%m-%dT%H:%M:%S%.3fZ"))
        }
    })
}

/// LiquidJS's `globals` as 11ty 4 fills them from the data of the whole render (see
/// [`crate::Engine::set_eleventy_globals`]). Every context of one render shares them, and with
/// them what was looked up and is missing: a `{% render %}` partial's own context is dropped, and
/// this must reach the render's result from there.
#[derive(Clone)]
pub(crate) struct Globals<'a> {
    data: &'a Value,
    missing: std::rc::Rc<RefCell<BTreeSet<String>>>,
}

impl<'a> Globals<'a> {
    pub fn new(data: &'a Value) -> Globals<'a> {
        Globals {
            data,
            missing: Default::default(),
        }
    }

    /// A template's lookup of `key`. One of 11ty's names that the data doesn't have, or has only a
    /// marker for, is noted as missing.
    fn read(&self, key: &str) -> Option<Value> {
        if !Self::has(key) {
            return None;
        }
        let found = self.peek(key);
        if matches!(found, None | Some(Value::Undefined)) {
            self.missing.borrow_mut().insert(key.to_string());
        }
        found
    }

    /// `key` for what no template asked for, so nothing is noted.
    fn peek(&self, key: &str) -> Option<Value> {
        if !Self::has(key) {
            return None;
        }
        brrrty_js::traps::get_top(self.data, key)
    }

    fn has(key: &str) -> bool {
        matches!(key, "page" | "eleventy" | "buildawesome" | "collections")
    }

    /// The names noted as missing, in any context of the render.
    pub fn take_missing(&self) -> BTreeSet<String> {
        self.missing.take()
    }
}

/// Rendering state: LiquidJS's `Context`.
pub(crate) struct Context<'a> {
    /// `scopes[0]` is where `assign` and `capture` write. Later scopes are
    /// pushed by loops and blocks.
    pub scopes: Vec<HashMap<String, Val>>,
    /// The render's data: LiquidJS's `environments`.
    pub data: &'a Value,
    /// 11ty 4's `globals`, which a `{% render %}` partial keeps. `None` before 11ty 4.
    pub globals: Option<Globals<'a>>,
    /// What `increment` and `decrement` wrote into the data. LiquidJS
    /// writes into the data object itself; this keeps the caller's data
    /// unchanged.
    pub env: IndexMap<String, crate::Counter>,
    /// `cycle` positions by fingerprint.
    pub cycles: HashMap<String, usize>,
    /// LiquidJS's `blocks` register: what `layout` and `block` keep.
    pub blocks: HashMap<String, std::rc::Rc<crate::tags::layout::Stored>>,
    /// Its `blockMode` register: whether a `block` is stored or printed.
    pub store_blocks: bool,
    /// Its `blockStack` register: the block bodies being rendered.
    pub open_blocks: Vec<crate::tags::layout::Body>,
    /// `offset: continue` positions by `continue-variable-collection`.
    pub continues: HashMap<String, Value>,
    /// Where `data` and `env` are LiquidJS's `environments`, the keys `data` lacks. `None` in a
    /// `{% render %}` partial, whose parameters Brrrty keeps with its `assign`s, and in an
    /// evaluation over one item.
    pub environments_lack: Option<std::rc::Rc<brrrty_js::Lacks>>,
    /// The environments as a JavaScript filter is given them, kept until a counter changes.
    pub environments: std::rc::Rc<RefCell<Option<std::sync::Arc<brrrty_js::TemplateVars>>>>,
    pub break_called: bool,
    pub continue_called: bool,
    /// Bytes written so far, captures included.
    pub written: usize,
    /// Variables looked up that no scope and no data has. Those of a `{% render %}` partial are
    /// dropped with its context, but for what [`Globals`] notes.
    pub undefined: RefCell<BTreeSet<String>>,
}

impl<'a> Context<'a> {
    pub fn new(data: &'a Value) -> Context<'a> {
        Context {
            scopes: vec![HashMap::new()],
            data,
            globals: None,
            env: IndexMap::new(),
            cycles: HashMap::new(),
            blocks: HashMap::new(),
            store_blocks: false,
            open_blocks: Vec::new(),
            continues: HashMap::new(),
            environments_lack: None,
            environments: Default::default(),
            break_called: false,
            continue_called: false,
            written: 0,
            undefined: RefCell::new(BTreeSet::new()),
        }
    }

    /// A variable, as LiquidJS's `findScope` and `readProperty` find it:
    /// the innermost scope that has the key, then the data, then the
    /// `globals` object: 11ty 4's names from the data, else empty, with a
    /// `size` of 0.
    pub fn variable(&self, key: &Value) -> Val {
        let k = key.to_js_string();
        // LiquidJS calls a function it reads, with the scope as `this`.
        let call = |v: Val| match v {
            Val::V(Value::Function(h)) => Val::V(crate::ops::call_data_fn(
                h,
                brrrty_js::functions::This::Opaque("LiquidJS's variable scope"),
            )),
            v => v,
        };
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(&k) {
                return call(v.clone());
            }
        }
        if let Some(v) =
            (self.data_get(&k)).or_else(|| self.globals.as_ref().and_then(|g| g.read(&k)))
        {
            // A marker for data Brrrty doesn't have yet counts as undefined.
            if matches!(v, Value::Undefined) {
                self.undefined.borrow_mut().insert(k);
            }
            return call(Val::V(v));
        }
        // Recorded even for `size`, so a data key of that name can't be
        // shadowed without the caller knowing.
        let is_size = matches!(key, Value::String(s) if &**s == "size");
        self.undefined.borrow_mut().insert(k);
        if is_size {
            return Val::number(0.0);
        }
        Val::undefined()
    }

    /// `page` or `eleventy` as 11ty 4 gives a filter or shortcode where the data has none: what
    /// the template reads by that name, from a scope or the `globals`.
    pub fn seen_with_globals(&self, key: &str) -> Option<Value> {
        let globals = self.globals.as_ref()?;
        match self.scopes.iter().rev().find_map(|s| s.get(key)) {
            Some(v) => Some(v.to_value()),
            None => globals.peek(key),
        }
    }

    /// An own property of the data, after `increment` and `decrement`.
    pub fn data_get(&self, key: &str) -> Option<Value> {
        // The counters are Liquid's own, not the site's data: they lack nothing.
        #[allow(clippy::disallowed_methods)]
        if let Some(v) = self.env.get(key) {
            return Some(v.value.clone());
        }
        match self.data {
            // A sub-evaluation over a collection item reads its content.
            Value::Object(_) => brrrty_js::traps::get_top(self.data, key),
            // A filter can use a string or an array as the data, as
            // LiquidJS's `Object(value)` does: `length` and indexes are
            // its own properties.
            Value::Null | Value::Undefined => None,
            other => crate::ops::own_property(other, key),
        }
    }

    pub fn clear_flags(&mut self) {
        self.break_called = false;
        self.continue_called = false;
    }

    pub fn interrupted(&self) -> bool {
        self.break_called || self.continue_called
    }
}

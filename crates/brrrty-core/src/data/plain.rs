//! Small computed functions Brrrty works out by itself, from the tree Node made of their text
//! (`worker/plain.mjs` in brrrty-node): `(data) => data.deleted || data.draft`. A site has such
//! functions on every page, and each trip to Node costs far more than what they do.
//!
//! [`Body::run`] gives a function's value only where every part it came to is one JavaScript does
//! the same way for certain: a plain value read, tested, compared or joined. For anything else (an
//! object returned, a read of nothing's property, which throws) it gives `None`, and Node runs the
//! function. Nothing such a function does can be seen from outside, so running it here first
//! changes nothing.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use brrrty_js::{Value, js_number_to_string, traps};

/// A page's data while its computed values are set. [`Body::run`] reads nothing else.
///
/// An object or a list a function returned stays the site's own in Node, where it can change later
/// and can have members that don't cross. What Brrrty holds of it is a copy, so [`Body::run`] never
/// reads into one. That goes for every one set here, wherever it is from: there is no way to
/// set one and not say so.
#[derive(Debug)]
pub(crate) struct PageData {
    data: super::Data,
    /// The dotted paths of the objects and lists set since the page's own data.
    set_whole: HashSet<String>,
    /// The dotted paths of the values Node is still to give.
    awaited: HashSet<String>,
}

impl PageData {
    /// The page's own data, which Node gets a copy of.
    pub(crate) fn new(data: super::Data) -> PageData {
        PageData {
            data,
            set_whole: HashSet::new(),
            awaited: HashSet::new(),
        }
    }

    /// `lodash.set`, or why Brrrty can't.
    pub(crate) fn set(&mut self, path: &[String], value: Value) -> Result<(), String> {
        let dotted = path.join(".");
        self.awaited.remove(&dotted);
        if !plain(&value) {
            self.set_whole.insert(dotted);
        }
        super::computed::set_path(&mut self.data, path, value)
    }

    /// Node will be asked for the value at `path`: until it is set, [`Body::run`] doesn't read it.
    pub(crate) fn wait_for(&mut self, path: &[String]) {
        self.awaited.insert(path.join("."));
    }

    pub(crate) fn into_data(self) -> super::Data {
        self.data
    }
}

impl std::ops::Deref for PageData {
    type Target = super::Data;

    fn deref(&self) -> &super::Data {
        &self.data
    }
}

/// A function of one parameter, the page's data.
#[derive(Debug)]
pub(crate) struct Body {
    param: String,
    steps: Vec<Step>,
}

#[derive(Debug)]
enum Step {
    Block(Vec<Step>),
    Let(String, Expr),
    When(Expr, Vec<Step>, Vec<Step>),
    Return(Expr),
    Unknown,
}

#[derive(Debug)]
enum Expr {
    Value(Value),
    Name(String),
    /// What the `?.`s in it stop.
    Chain(Box<Expr>),
    Get {
        of: Box<Expr>,
        key: String,
        optional: bool,
        /// A text, a number and a boolean have nothing of that name.
        bare: bool,
    },
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Nullish(Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Same {
        left: Box<Expr>,
        right: Box<Expr>,
        loose: bool,
        negated: bool,
    },
    Add(Box<Expr>, Box<Expr>),
    /// A template string: its texts, and what is between them.
    Text(Vec<Arc<str>>, Vec<Expr>),
    Call(Method, Box<Expr>, Vec<Arc<str>>),
    Unknown,
}

#[derive(Debug, Clone, Copy)]
enum Method {
    Replace,
    StartsWith,
    EndsWith,
    Includes,
}

impl Body {
    /// The function in a tree of `plainTree`. `None` when it isn't one.
    pub(crate) fn from_tree(tree: &Value) -> Option<Body> {
        let Value::Array(parts) = tree else {
            return None;
        };
        let [param, body] = parts.as_slice() else {
            return None;
        };
        Some(Body {
            param: text(param)?.to_string(),
            steps: steps(body)?,
        })
    }

    /// What the function gives for a page whose data is `data`. `reads`: for the names it reads as
    /// 11ty's computed data proxy finds them.
    pub(crate) fn run(
        &self,
        data: &PageData,
        withheld: &[(String, String)],
        reads: Option<&mut Vec<String>>,
    ) -> Option<Value> {
        let mut run = Run {
            param: &self.param,
            data,
            withheld,
            reads,
            names: HashMap::new(),
        };
        match run.steps(&self.steps).ok()? {
            Some(v) => Some(v),
            None => Some(Value::Undefined),
        }
    }
}

fn text(v: &Value) -> Option<Arc<str>> {
    if let Value::String(s) = v {
        Some(s.clone())
    } else {
        None
    }
}

fn texts(v: &Value) -> Option<Vec<Arc<str>>> {
    let Value::Array(items) = v else { return None };
    items.iter().map(text).collect()
}

fn steps(v: &Value) -> Option<Vec<Step>> {
    let Value::Array(items) = v else { return None };
    items.iter().map(step).collect()
}

fn step(v: &Value) -> Option<Step> {
    let Value::Array(parts) = v else { return None };
    let kind = text(parts.first()?)?;
    Some(match (&*kind, &parts[1..]) {
        ("block", [inner]) => Step::Block(steps(inner)?),
        ("let", [name, value]) => Step::Let(text(name)?.to_string(), *expr(value)?),
        ("when", [test, yes, no]) => Step::When(*expr(test)?, steps(yes)?, steps(no)?),
        ("return", [value]) => Step::Return(*expr(value)?),
        _ => Step::Unknown,
    })
}

fn expr(v: &Value) -> Option<Box<Expr>> {
    let Value::Array(parts) = v else { return None };
    let kind = text(parts.first()?)?;
    Some(Box::new(match (&*kind, &parts[1..]) {
        ("undefined", []) => Expr::Value(Value::Undefined),
        ("value", [v]) if plain(v) => Expr::Value(v.clone()),
        ("name", [name]) => Expr::Name(text(name)?.to_string()),
        ("chain", [inner]) => Expr::Chain(expr(inner)?),
        ("get", [of, key, Value::Bool(optional), Value::Bool(bare)]) => Expr::Get {
            of: expr(of)?,
            key: text(key)?.to_string(),
            optional: *optional,
            bare: *bare,
        },
        ("not", [of]) => Expr::Not(expr(of)?),
        ("&&", [a, b]) => Expr::And(expr(a)?, expr(b)?),
        ("||", [a, b]) => Expr::Or(expr(a)?, expr(b)?),
        ("??", [a, b]) => Expr::Nullish(expr(a)?, expr(b)?),
        ("if", [test, a, b]) => Expr::If(expr(test)?, expr(a)?, expr(b)?),
        (op @ ("===" | "!==" | "==" | "!="), [a, b]) => Expr::Same {
            left: expr(a)?,
            right: expr(b)?,
            loose: op.len() == 2,
            negated: op.starts_with('!'),
        },
        ("+", [a, b]) => Expr::Add(expr(a)?, expr(b)?),
        ("text", [between, Value::Array(of)]) => {
            let of: Option<Vec<Expr>> = of.iter().map(|e| expr(e).map(|e| *e)).collect();
            Expr::Text(texts(between)?, of?)
        }
        ("call", [name, of, args]) => {
            let method = match &*text(name)? {
                "replace" => Method::Replace,
                "startsWith" => Method::StartsWith,
                "endsWith" => Method::EndsWith,
                "includes" => Method::Includes,
                _ => return None,
            };
            Expr::Call(method, expr(of)?, texts(args)?)
        }
        // value-wildcard-ok: the tree's shapes, not the site's values: any other goes to Node
        _ => Expr::Unknown,
    }))
}

/// Whether `v` is one of JavaScript's primitives.
fn plain(v: &Value) -> bool {
    matches!(
        v,
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
    )
}

fn nullish(v: &Value) -> bool {
    matches!(v, Value::Undefined | Value::Null)
}

/// `String(v)` of a primitive.
fn printed(v: &Value) -> Option<Arc<str>> {
    Some(match v {
        Value::Undefined => "undefined".into(),
        Value::Null => "null".into(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Number(n) => js_number_to_string(*n).into(),
        Value::String(s) => s.clone(),
        // Only a primitive prints without the site's code having a say.
        Value::Array(_)
        | Value::Object(_)
        | Value::Date(_)
        | Value::Map(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => return None,
    })
}

/// Why a run ends before it gives a value.
enum Stop {
    /// It came to something only Node can do.
    Unknown,
    /// A `?.` of nothing: the chain it is in gives `undefined`.
    Short,
}

type Ran<T> = Result<T, Stop>;

/// A value, and where in the page's data it is when it is still what the data holds.
type At = (Value, Option<String>);

struct Run<'a> {
    param: &'a str,
    data: &'a PageData,
    withheld: &'a [(String, String)],
    reads: Option<&'a mut Vec<String>>,
    names: HashMap<&'a str, At>,
}

impl<'a> Run<'a> {
    /// `Some`: what a `return` gave.
    fn steps(&mut self, steps: &'a [Step]) -> Ran<Option<Value>> {
        for step in steps {
            let returned = match step {
                Step::Block(inner) => self.steps(inner)?,
                Step::Let(name, e) => {
                    let v = self.at(e)?;
                    self.names.insert(name, v);
                    None
                }
                Step::When(test, yes, no) => {
                    let first = self.truthy(test)?;
                    self.steps(if first { yes } else { no })?
                }
                Step::Return(e) => Some(self.at(e)?.0),
                Step::Unknown => return Err(Stop::Unknown),
            };
            if returned.is_some() {
                return Ok(returned);
            }
        }
        Ok(None)
    }

    fn truthy(&mut self, e: &'a Expr) -> Ran<bool> {
        match e {
            // The page's data itself.
            Expr::Name(name) if name == self.param => Ok(true),
            e => truth(&self.at(e)?.0),
        }
    }

    fn plain(&mut self, e: &'a Expr) -> Ran<Value> {
        let (v, _) = self.at(e)?;
        if plain(&v) { Ok(v) } else { Err(Stop::Unknown) }
    }

    fn at(&mut self, e: &'a Expr) -> Ran<At> {
        let value = match e {
            Expr::Value(v) => v.clone(),
            Expr::Name(name) => return self.names.get(name.as_str()).cloned().ok_or(Stop::Unknown),
            Expr::Chain(inner) => match self.at(inner) {
                Err(Stop::Short) => Value::Undefined,
                other => return other,
            },
            Expr::Get {
                of,
                key,
                optional,
                bare,
            } => return self.get(of, key, *optional, *bare),
            Expr::Not(of) => Value::Bool(!self.truthy(of)?),
            Expr::And(a, b) => {
                if matches!(&**a, Expr::Name(name) if name == self.param) {
                    return self.at(b);
                }
                let first = self.at(a)?;
                return if truth(&first.0)? {
                    self.at(b)
                } else {
                    Ok(first)
                };
            }
            Expr::Or(a, b) => {
                let first = self.at(a)?;
                return if truth(&first.0)? {
                    Ok(first)
                } else {
                    self.at(b)
                };
            }
            Expr::Nullish(a, b) => {
                let first = self.at(a)?;
                return if nullish(&first.0) {
                    self.at(b)
                } else {
                    Ok(first)
                };
            }
            Expr::If(test, a, b) => {
                let yes = self.truthy(test)?;
                return self.at(if yes { a } else { b });
            }
            Expr::Same {
                left,
                right,
                loose,
                negated,
            } => {
                let (a, b) = (self.plain(left)?, self.plain(right)?);
                let same = match (&a, &b) {
                    (Value::Number(a), Value::Number(b)) => a == b,
                    (a, b) if *loose && (nullish(a) || nullish(b)) => nullish(a) && nullish(b),
                    // JavaScript makes a number of one of them first.
                    (a, b) if *loose && std::mem::discriminant(a) != std::mem::discriminant(b) => {
                        return Err(Stop::Unknown);
                    }
                    (a, b) => a == b,
                };
                Value::Bool(same != *negated)
            }
            Expr::Add(a, b) => {
                let (a, b) = (self.plain(a)?, self.plain(b)?);
                if !matches!(a, Value::String(_)) && !matches!(b, Value::String(_)) {
                    return Err(Stop::Unknown);
                }
                joined([a, b])?
            }
            Expr::Text(between, of) => {
                let mut parts = Vec::with_capacity(between.len() + of.len());
                for (n, t) in between.iter().enumerate() {
                    parts.push(Value::String(t.clone()));
                    if let Some(e) = of.get(n) {
                        parts.push(self.plain(e)?);
                    }
                }
                joined(parts)?
            }
            Expr::Call(method, of, args) => {
                let Value::String(s) = self.at(of)?.0 else {
                    return Err(Stop::Unknown);
                };
                match (method, args.as_slice()) {
                    (Method::Replace, [from, to]) => {
                        Value::String(s.replacen(&**from, to, 1).into())
                    }
                    (Method::StartsWith, [t]) => Value::Bool(s.starts_with(&**t)),
                    (Method::EndsWith, [t]) => Value::Bool(s.ends_with(&**t)),
                    (Method::Includes, [t]) => Value::Bool(s.contains(&**t)),
                    _ => return Err(Stop::Unknown),
                }
            }
            Expr::Unknown => return Err(Stop::Unknown),
        };
        Ok((value, None))
    }

    fn get(&mut self, of: &'a Expr, key: &str, optional: bool, bare: bool) -> Ran<At> {
        let (found, path) = match of {
            Expr::Name(name) if name == self.param => {
                // What Brrrty can't give the page, and the collections: Node says why, or has them.
                if key == "collections" || self.withheld.iter().any(|(k, _)| k == key) {
                    return Err(Stop::Unknown);
                }
                (self.data.get(key).cloned(), key.to_string())
            }
            of => match self.at(of)? {
                (Value::Object(o), Some(path)) => {
                    // An object Node has its own of, or that lacks something only Node can tell of.
                    if self.data.set_whole.contains(&path)
                        || traps::withheld_keys(&o).is_some()
                        || traps::is_open_object(&o)
                    {
                        return Err(Stop::Unknown);
                    }
                    (o.get(key).cloned(), format!("{path}.{key}"))
                }
                // An item by its place. A list Node has its own of may be in another order there.
                (Value::Array(items), Some(path)) => {
                    let Some(at) = brrrty_js::array_index(key) else {
                        return Err(Stop::Unknown);
                    };
                    if self.data.set_whole.contains(&path)
                        || traps::is_held_list(Arc::as_ptr(&items) as usize)
                    {
                        return Err(Stop::Unknown);
                    }
                    (items.get(at as usize).cloned(), format!("{path}[{key}]"))
                }
                (v, _) if optional && nullish(&v) => return Err(Stop::Short),
                // 11ty's proxy hands a function these as they are: it doesn't see the read.
                (Value::String(_) | Value::Number(_) | Value::Bool(_), _) if bare => {
                    return Ok((Value::Undefined, None));
                }
                // Reading a member of nothing throws.
                // value-wildcard-ok: Node reads whatever isn't a plain object or a list
                _ => return Err(Stop::Unknown),
            },
        };
        if self.data.awaited.contains(&path) {
            return Err(Stop::Unknown);
        }
        let v = found.unwrap_or(Value::Undefined);
        if !matches!(v, Value::Object(_) | Value::Array(_))
            && let Some(reads) = self.reads.as_mut()
            && !reads.contains(&path)
        {
            reads.push(path.clone());
        }
        Ok((v, Some(path)))
    }
}

/// Whether JavaScript takes `v` as true. Only for what is the same value in Node.
fn truth(v: &Value) -> Ran<bool> {
    match v {
        Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_)
        | Value::Object(_)
        | Value::Date(_) => Ok(v.js_truthy()),
        Value::Map(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => Err(Stop::Unknown),
    }
}

fn joined(parts: impl IntoIterator<Item = Value>) -> Ran<Value> {
    let mut out = String::new();
    for p in parts {
        out.push_str(&printed(&p).ok_or(Stop::Unknown)?);
    }
    Ok(Value::String(out.into()))
}

/// Whether what a function gave can be set in the page's data from here: Node has an object by
/// itself, which other values may hold too.
pub(crate) fn crosses(v: &Value) -> bool {
    plain(v)
}

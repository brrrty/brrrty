//! Whether the part of a cut function that 11ty runs later may change anything.
//!
//! The body is read in the order it is written. From the statement that was cut, every
//! statement and call must be known to change nothing. A name whose value may be another by
//! then, a method not listed here or a function that can't be read counts as a change.
//!
//! Nunjucks puts the caller's frame back when a macro returns, which is before its rest runs.
//! So a `{% set %}` there sets a variable of the caller, even one the macro set before.
//!
//! What an `if` or a `for` left synchronous holds ends with it, as the cut does. A file first
//! included or imported in the rest is not read, and a function from JavaScript is taken to
//! change nothing.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use super::{CutBy, Lexical};
use crate::compile::{Arm, E, ForStmt, Lit, MacroDef, Program, SetValue, Stmt};
use crate::context::{Context, CtxVars, Frame, Scope, TplEnv};
use crate::render::{Renderer, grow};
use crate::value::{Func, Val};

use brrrty_js::Value;

/// The methods that only read what they are called on, and call nothing they are given.
/// `replace` and `replaceAll` can be given a function ([`Rest::method_changes`]).
const READS: &[&str] = &[
    // Of an array, some of a string too.
    "at",
    "concat",
    "flat",
    "includes",
    "indexOf",
    "join",
    "lastIndexOf",
    "slice",
    "toReversed",
    "toSpliced",
    "with",
    // Of a string. Those that write HTML are left out: a macro is often called `link`.
    "charAt",
    "charCodeAt",
    "codePointAt",
    "endsWith",
    "isWellFormed",
    "localeCompare",
    "match",
    "matchAll",
    "normalize",
    "padEnd",
    "padStart",
    "repeat",
    "replace",
    "replaceAll",
    "search",
    "split",
    "startsWith",
    "substr",
    "substring",
    "toLocaleLowerCase",
    "toLocaleUpperCase",
    "toLowerCase",
    "toUpperCase",
    "toWellFormed",
    "trim",
    "trimEnd",
    "trimLeft",
    "trimRight",
    "trimStart",
    // Of a number.
    "toExponential",
    "toFixed",
    "toPrecision",
    // Of a date.
    "getDate",
    "getDay",
    "getFullYear",
    "getHours",
    "getMilliseconds",
    "getMinutes",
    "getMonth",
    "getSeconds",
    "getTime",
    "getTimezoneOffset",
    "getUTCDate",
    "getUTCDay",
    "getUTCFullYear",
    "getUTCHours",
    "getUTCMilliseconds",
    "getUTCMinutes",
    "getUTCMonth",
    "getUTCSeconds",
    "getYear",
    "toDateString",
    "toGMTString",
    "toISOString",
    "toJSON",
    "toLocaleDateString",
    "toLocaleTimeString",
    "toTimeString",
    "toUTCString",
    // Of a `Map`.
    "get",
    "has",
    // Of any value.
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
];

/// The methods that change only what they are called on, so that they change nothing on a value
/// made on the spot.
const CHANGES_ITS_OWN: &[&str] = &[
    "copyWithin",
    "exec",
    "fill",
    "pop",
    "push",
    "reverse",
    "shift",
    "splice",
    "test",
    "unshift",
];

/// The methods that give a list nothing else holds.
const COPIES: &[&str] = &[
    "concat",
    "flat",
    "slice",
    "split",
    "toReversed",
    "toSpliced",
    "with",
];

/// What the rest of a cut function may do, the most telling last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    None,
    /// It sets variables of the templates around it, or defines a macro there.
    Variables,
    /// It changes a value, which something other than this render may hold too.
    Values,
}

impl Renderer<'_> {
    /// Whether what is left of `body`, a function of this kind cut at `cut`, may change
    /// anything.
    pub(super) fn rest_changes(
        &mut self,
        cut: &CutBy,
        lexical: Lexical,
        body: &[Stmt],
        scope: &Rc<Scope>,
    ) -> Change {
        let tpl = scope.tpl.clone();
        let vars = match lexical {
            Lexical::Template => Vars::Template {
                running: true,
                in_block: !std::ptr::eq(body, &*tpl.program.root.stmts),
            },
            Lexical::Macro
            | Lexical::Caller
            | Lexical::Default
            | Lexical::SetBlock
            | Lexical::FilterBlock => Vars::Callers,
        };
        let parent = tpl.parent_template.borrow().clone();
        let mut rest = Rest {
            renderer: self,
            cut,
            read: HashSet::new(),
            read_blocks: HashSet::new(),
            later: false,
            waited: false,
            in_loop: false,
            variables: false,
            imported: HashMap::new(),
            code: Code {
                vars,
                scope: Some(scope.clone()),
                closure: None,
                tpl: tpl.clone(),
            },
        };
        let mut values = rest.stmts(body);
        // The template it extends runs after it.
        if let Some(parent) = parent.filter(|_| rest.later) {
            let vars = Vars::Template {
                running: false,
                in_block: false,
            };
            values = values || rest.function(&parent.root.stmts, vars, None, tpl.runs(&parent));
        }
        match (values, rest.variables) {
            (true, _) => Change::Values,
            (false, true) => Change::Variables,
            (false, false) => Change::None,
        }
    }
}

/// Where a `{% set %}` in the code being read puts its value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Vars {
    /// The function returned when it was cut: in its caller's variables.
    Callers,
    /// In those of a macro the rest calls.
    Macro,
    /// In those of a `{% call %}` block the rest calls, or from a loop in it, further out.
    Block,
    /// In those of a template or a block, or from a loop in it, further out.
    Template {
        /// It is the function that was cut, so its frame can be looked at.
        running: bool,
        in_block: bool,
    },
}

/// The function whose code is being read.
#[derive(Clone)]
struct Code {
    vars: Vars,
    /// Its JavaScript variables, when it is the one that was cut.
    scope: Option<Rc<Scope>>,
    /// Else those of the function it is written in, when they are known.
    closure: Option<Rc<Scope>>,
    tpl: Rc<TplEnv>,
}

struct Rest<'r, 'e> {
    renderer: &'r mut Renderer<'e>,
    cut: &'r CutBy,
    /// The macros and blocks already read.
    read: HashSet<*const MacroDef>,
    read_blocks: HashSet<*const Stmt>,
    /// What is being read runs after the cut.
    later: bool,
    /// Something in this function that may be asynchronous comes before what is being read.
    waited: bool,
    in_loop: bool,
    /// It may set a variable ([`Change::Variables`]).
    variables: bool,
    /// By JavaScript variable of the cut function, the file it imports a macro of that name
    /// from, or all of them. Only a file it was cut in.
    imported: HashMap<usize, (Arc<Program>, Option<String>)>,
    code: Code,
}

/// Each method gives whether it found what may change a value, and notes in `variables` what
/// sets one.
impl Rest<'_, '_> {
    fn stmts(&mut self, stmts: &[Stmt]) -> bool {
        stmts.iter().any(|s| grow(|| self.stmt(s)))
    }

    /// What follows waits for something asynchronous.
    fn wait(&mut self) {
        self.later = true;
        self.waited = true;
    }

    fn stmt(&mut self, s: &Stmt) -> bool {
        let cut = self.cut.at.contains(&std::ptr::from_ref(s));
        match s {
            Stmt::Text(_) => false,
            Stmt::Output { expr, .. } => self.expr(expr, cut),
            Stmt::If {
                branches, else_, ..
            } => {
                let mut arms = Vec::new();
                for (cond, arm) in branches {
                    if self.condition(cond, cut) {
                        return true;
                    }
                    // What is written under `if false` never runs.
                    if !matches!(cond, E::Lit(Lit::Bool(false))) {
                        arms.push(((self.later, self.waited), arm));
                    }
                }
                arms.extend(else_.iter().map(|arm| ((self.later, self.waited), arm)));
                let mut after = (self.later, self.waited);
                for (before, arm) in arms {
                    (self.later, self.waited) = before;
                    if self.stmts(&arm.body) {
                        return true;
                    }
                    if arm.waits {
                        after = (after.0 || self.later, after.1 || self.waited);
                    }
                }
                (self.later, self.waited) = after;
                false
            }
            Stmt::For(f) => self.for_loop(f, cut),
            Stmt::Set { targets, value, .. } => {
                let found = match value {
                    SetValue::Expr(e) => self.expr(e, cut),
                    // A function of its own: a cut in it ends with it.
                    SetValue::Capture(body) => {
                        let before = (self.later, self.waited);
                        let found = self.stmts(body);
                        (self.later, self.waited) = before;
                        found
                    }
                };
                if self.code.scope.is_some() {
                    for (_, var) in targets {
                        self.imported.remove(&var.slot);
                    }
                }
                self.variables |= targets
                    .iter()
                    .any(|(name, var)| var.up > 0 && self.later || self.sets(name));
                found
            }
            // It sets a variable of the whole page once its body is done.
            Stmt::SetAsync { name, body, .. } => {
                let found = self.condition(name, cut) || self.stmts(body);
                self.variables |= self.later;
                found
            }
            Stmt::Switch {
                expr,
                cases,
                default,
                ..
            } => {
                self.condition(expr, cut)
                    || cases
                        .iter()
                        .any(|(test, body, _)| self.condition(test, cut) || self.stmts(body))
                    || default.as_ref().is_some_and(|d| self.stmts(d))
            }
            Stmt::Macro { nested, .. } => {
                self.variables |= self.defines(*nested);
                false
            }
            // Both give the names once the file has run.
            Stmt::Import {
                template,
                nested,
                slot,
                ..
            } => {
                let found = self.condition(template, cut) || self.runs_file(cut);
                self.variables |= self.defines(*nested);
                if cut && let Some(file) = self.cut_file(template) {
                    self.imported.insert(*slot, (file, None));
                }
                found
            }
            Stmt::FromImport {
                template,
                nested,
                names,
                ..
            } => {
                let found = self.condition(template, cut) || self.runs_file(cut);
                self.variables |= self.defines(*nested);
                if cut && let Some(file) = self.cut_file(template) {
                    for n in names {
                        self.imported
                            .insert(n.slot, (file.clone(), Some(n.name.clone())));
                    }
                }
                found
            }
            Stmt::Include { template, .. } | Stmt::Extends { template, .. } => {
                self.condition(template, cut) || self.runs_file(cut)
            }
            Stmt::Block { name, .. } => {
                if self.later && self.block(name) {
                    return true;
                }
                self.runs_file(cut)
            }
        }
    }

    /// The file an import of the cut function was cut in, unless a loop could set its names
    /// again.
    fn cut_file(&mut self, template: &E) -> Option<Arc<Program>> {
        let E::Lit(Lit::Str(name)) = template else {
            return None;
        };
        if self.code.scope.is_none() || self.in_loop {
            return None;
        }
        let from = self.code.tpl.program.clone();
        let name = Val::str(name.clone());
        // It was loaded to be run.
        self.renderer
            .get_template(&name, from.path.as_deref(), true)
            .ok()?
    }

    /// Whether calling `callee` runs a macro of a file in `imported` that changes nothing.
    fn imported_reads(&mut self, callee: &E) -> bool {
        let (var, member) = match callee {
            E::Var { var, .. } => (var, None),
            E::Member { target, key, .. } => match (&**target, &**key) {
                (E::Var { var, .. }, E::Lit(Lit::Str(key))) => (var, Some(&**key)),
                _ => return false,
            },
            _ => return false,
        };
        if self.code.scope.is_none() || var.up > 0 {
            return false;
        }
        let Some((file, name)) = self.imported.get(&var.slot).cloned() else {
            return false;
        };
        let name = match (&name, member) {
            (Some(name), None) => name,
            (None, Some(member)) => member,
            _ => return false,
        };
        if file.loose.contains(name) {
            return false;
        }
        let def = file.root.stmts.iter().find_map(|s| match s {
            Stmt::Macro { name: n, def, .. } if n == name => Some(def.clone()),
            _ => None,
        });
        def.is_some_and(|def| {
            // Nothing is known of what the file sets: a name it looks up is refused.
            let tpl = Rc::new(TplEnv {
                program: file.clone(),
                context: Context::new(CtxVars::empty(), &file),
                frame: std::cell::RefCell::new(Frame::new()),
                parent_template: std::cell::RefCell::new(None),
            });
            !self.macro_def(&def, None, tpl)
        })
    }

    /// A file or block runs, which may wait for something. Finds no change itself.
    fn runs_file(&mut self, cut: bool) -> bool {
        if cut || self.later {
            self.wait();
        }
        false
    }

    /// The condition of a statement, which was cut there or in its body.
    fn condition(&mut self, e: &E, cut: bool) -> bool {
        let cut = cut && self.asynchronous(e);
        self.expr(e, cut)
    }

    fn for_loop(&mut self, f: &ForStmt, cut: bool) -> bool {
        if self.condition(&f.iter, cut) {
            return true;
        }
        let before = (self.later, self.waited);
        let in_loop = std::mem::replace(&mut self.in_loop, true);
        let Arm { body, waits } = &f.body;
        // A cut leaves the whole loop, so the items that follow run later too.
        let mut found = self.stmts(body) || *waits && self.waited && !before.1 && self.stmts(body);
        if !*waits {
            (self.later, self.waited) = before;
        }
        found = found || f.else_.as_ref().is_some_and(|e| self.stmts(e));
        self.in_loop = in_loop;
        found
    }

    /// Whether a `{% set %}` of `name` here may be seen outside the rest.
    fn sets(&self, name: &str) -> bool {
        self.later
            && match self.code.vars {
                Vars::Callers => true,
                Vars::Macro => self.waited,
                Vars::Block => self.waited || self.in_loop,
                Vars::Template { running, .. } => {
                    let frame = self.code.tpl.frame();
                    let own = running && frame.is_own(name);
                    !own && (self.in_loop || running && !frame.isolates_writes())
                }
            }
    }

    /// Whether the name of a macro or an import here may be seen outside the rest. One that
    /// isn't `nested` is a variable of the whole template.
    fn defines(&self, nested: bool) -> bool {
        self.later
            && match self.code.vars {
                Vars::Callers => true,
                Vars::Macro | Vars::Block => self.waited || !nested,
                Vars::Template { in_block, .. } => in_block && !nested,
            }
    }

    /// Reads the block `name`, and those it replaces, which `super()` runs.
    fn block(&mut self, name: &str) -> bool {
        let context = self.code.tpl.context.clone();
        let blocks = context.blocks.borrow().get(name).cloned();
        // Nunjucks fails on a block that isn't there.
        let Some(blocks) = blocks else { return true };
        blocks.iter().any(|block| {
            let body = &block.program.blocks[block.index].body.stmts;
            let vars = Vars::Template {
                running: false,
                in_block: true,
            };
            self.read_blocks.insert(body.as_ptr())
                && self.function(body, vars, None, self.code.tpl.runs(&block.program))
        })
    }

    /// Reads a function the rest runs.
    fn function(
        &mut self,
        body: &[Stmt],
        vars: Vars,
        closure: Option<Rc<Scope>>,
        tpl: Rc<TplEnv>,
    ) -> bool {
        self.within(vars, closure, tpl, |r| r.stmts(body))
    }

    fn within(
        &mut self,
        vars: Vars,
        closure: Option<Rc<Scope>>,
        tpl: Rc<TplEnv>,
        read: impl FnOnce(&mut Self) -> bool,
    ) -> bool {
        let code = Code {
            vars,
            scope: None,
            closure,
            tpl,
        };
        let outer = std::mem::replace(&mut self.code, code);
        let state = (self.later, self.waited, self.in_loop);
        (self.later, self.waited, self.in_loop) = (true, false, false);
        let found = grow(|| read(self));
        (self.later, self.waited, self.in_loop) = state;
        self.code = outer;
        found
    }

    fn macro_def(&mut self, def: &MacroDef, closure: Option<Rc<Scope>>, tpl: Rc<TplEnv>) -> bool {
        let vars = if def.keep_frame {
            Vars::Block
        } else {
            Vars::Macro
        };
        self.within(vars, closure, tpl, |r| {
            def.kwargs.iter().any(|(_, e)| r.expr(e, false)) || r.stmts(&def.body)
        })
    }

    /// `cut`: the statement it is in was cut in it.
    fn expr(&mut self, e: &E, cut: bool) -> bool {
        // The body of a paired shortcode runs first.
        if self.captures(e) {
            return true;
        }
        if cut || self.later && self.asynchronous(e) {
            self.wait();
        }
        self.later && self.changes(e)
    }

    fn captures(&mut self, e: &E) -> bool {
        if let E::Capture(body) = e {
            return self.stmts(body);
        }
        self.any_child(e, Self::captures)
    }

    fn any_child(&mut self, e: &E, f: fn(&mut Self, &E) -> bool) -> bool {
        let mut found = false;
        e.children(&mut |c| found = found || grow(|| f(self, c)));
        found
    }

    fn asynchronous(&mut self, e: &E) -> bool {
        matches!(e, E::Filter { name, .. } if self.renderer.engine.async_calls.contains(name))
            || self.any_child(e, Self::asynchronous)
    }

    /// Whether `e`, which runs later, may change anything. What it holds in an
    /// [`E::Capture`] was read before.
    fn changes(&mut self, e: &E) -> bool {
        let found = match e {
            E::Call {
                callee,
                args,
                kwargs,
                ..
            } => {
                // `caller` is known by the block it is given, which is read as part of the call.
                let hidden = kwargs
                    .iter()
                    .flatten()
                    .any(|(name, v)| name == "caller" && !matches!(v, E::Caller(_)));
                hidden || self.call_changes(callee, args)
            }
            E::Dict(pairs) => pairs.iter().any(|(k, _)| k == "__keywords"),
            E::Caller(def) => {
                let closure = self.code.scope.clone();
                let tpl = self.code.tpl.clone();
                self.macro_def(def, closure, tpl)
            }
            E::Lit(_)
            | E::Var { .. }
            | E::Lookup(_)
            | E::ChunkItems { .. }
            | E::ChunkSafe { .. }
            | E::ChunkReverse { .. }
            | E::OutOfScope(_)
            | E::Comma(_)
            | E::Array(_)
            | E::Member { .. }
            // One from JavaScript is taken to change nothing, and Nunjucks's own don't.
            | E::Filter { .. }
            | E::Test { .. }
            | E::In { .. }
            | E::Floor(_)
            | E::Pow(..)
            | E::Cond { .. }
            | E::Capture(_)
            | E::Not(_)
            | E::Neg(_)
            | E::Pos(_)
            | E::Chain { .. }
            | E::And(_)
            | E::Or(_) => false,
        };
        found || self.any_child(e, Self::changes)
    }

    fn call_changes(&mut self, callee: &E, args: &[E]) -> bool {
        if self.imported_reads(callee) {
            return false;
        }
        match callee {
            // In a macro the rest calls, it is a block read where it is given. In the one that
            // was cut, the name is looked up where the macro was called.
            E::Lookup(name) if name == "caller" => {
                self.code.vars != Vars::Macro
                    || self.waited
                    || self.code.tpl.program.loose.contains(name)
            }
            E::Var { .. } | E::Lookup(_) => {
                self.known(callee).is_none_or(|f| self.function_changes(&f))
            }
            E::Member { target, key, .. } => {
                let E::Lit(Lit::Str(key)) = &**key else {
                    return true;
                };
                match self.known(callee) {
                    Some(f @ (Val::Func(_) | Val::V(Value::Function(_)))) => {
                        self.function_changes(&f)
                    }
                    // value-wildcard-ok: looked at by its value
                    _ => self.method_changes(target, key, args),
                }
            }
            _ => true,
        }
    }

    fn method_changes(&mut self, target: &E, name: &str, args: &[E]) -> bool {
        if READS.contains(&name) {
            // An object the template made can have its own function under the name.
            let own = self.code.tpl.program.dict_keys.contains(name);
            let called = name.starts_with("replace")
                && args.get(1).is_some_and(|with| self.may_be_function(with));
            return own || called;
        }
        !(CHANGES_ITS_OWN.contains(&name) && made_here(target))
    }

    fn may_be_function(&mut self, e: &E) -> bool {
        match e {
            E::Lit(_)
            | E::Chain { .. }
            | E::Filter { .. }
            | E::Capture(_)
            | E::Array(_)
            | E::Floor(_)
            | E::Pow(..)
            | E::Neg(_)
            | E::Pos(_)
            | E::Not(_) => false,
            _ => self
                .known(e)
                .is_none_or(|v| matches!(v, Val::Func(_) | Val::V(Value::Function(_)))),
        }
    }

    /// What `e` holds, when that is the same whenever the rest runs. Reading it changes
    /// nothing.
    fn known(&self, e: &E) -> Option<Val> {
        let Code {
            scope,
            closure,
            tpl,
            ..
        } = &self.code;
        match e {
            E::Var { name, var } if !tpl.program.loose.contains(name) => {
                if let Some(scope) = scope {
                    return Some(scope.get(var.up, var.slot));
                }
                let up = var.up.checked_sub(1)?;
                Some(closure.as_ref()?.get(up, var.slot))
            }
            E::Lookup(name) if !tpl.program.loose.contains(name) => {
                // One in a frame is of a template around this one, which can set it again.
                if !tpl.frame().lookup(name).is_undefined() {
                    return None;
                }
                let own = tpl.context.vars.borrow().get_own(name);
                own.or_else(|| self.renderer.global(name))
            }
            E::Member { target, key, .. } => {
                let E::Lit(Lit::Str(key)) = &**key else {
                    return None;
                };
                match self.known(target)? {
                    Val::Obj(o) => o.get(key),
                    Val::V(Value::Object(o)) => o.get(&**key).cloned().map(Val::V),
                    // value-wildcard-ok: not known, which is refused
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn function_changes(&mut self, f: &Val) -> bool {
        let f = match f {
            Val::Func(f) => f,
            Val::V(Value::Function(_)) => return false,
            // Nunjucks fails on the call.
            // value-wildcard-ok: Nunjucks fails on a call of anything else, so it is refused
            _ => return true,
        };
        match &**f {
            Func::Macro { def, scope } => {
                self.read.insert(Arc::as_ptr(def))
                    && self.macro_def(def, Some(scope.clone()), scope.tpl.clone())
            }
            // It makes a new value.
            Func::Global(_) => false,
            Func::Joiner { .. }
            | Func::CyclerNext { .. }
            | Func::CyclerReset { .. }
            | Func::Method { .. } => true,
        }
    }
}

/// Whether `e` is a value made for this expression alone.
fn made_here(e: &E) -> bool {
    match e {
        E::Array(_) | E::Lit(Lit::Re(_)) => true,
        E::Call { callee, .. } => match &**callee {
            E::Member { target, key, .. } => match &**key {
                E::Lit(Lit::Str(m)) if COPIES.contains(&&**m) => true,
                // `reverse` gives back what it was called on.
                E::Lit(Lit::Str(m)) if &**m == "reverse" => made_here(target),
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

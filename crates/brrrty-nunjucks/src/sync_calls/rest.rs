//! Whether the part of a cut function that 11ty runs later changes anything.
//!
//! The body is read in the order it is written. From the first statement with something
//! asynchronous in it, a call that changes a value is one Brrrty would lose. What an `if` or
//! a `for` left synchronous holds ends with it, as the cut does.

use std::collections::HashSet;
use std::rc::Rc;

use crate::compile::{Arm, E, ForStmt, Lit, SetValue, Stmt};
use crate::context::Scope;
use crate::render::{Renderer, grow};
use crate::value::{Func, Val};

/// The methods that change what they are called on: an array's, and a `cycler`'s.
const CHANGING: &[&str] = &[
    "push", "unshift", "pop", "shift", "reverse", "next", "reset",
];

/// The methods that give a value nothing else holds.
const COPYING: &[&str] = &["split", "slice", "concat", "toReversed"];

impl Renderer<'_> {
    pub(super) fn rest_changes(&mut self, body: &[Stmt], scope: &Rc<Scope>) -> bool {
        Rest {
            renderer: self,
            after: false,
            read: HashSet::new(),
        }
        .stmts(body, Some(scope))
    }
}

struct Rest<'r, 'e> {
    renderer: &'r mut Renderer<'e>,
    /// Something asynchronous is written before this point.
    after: bool,
    /// The macros already read.
    read: HashSet<*const Stmt>,
}

/// Each method gives whether it found a change. `scope` is that of the function the code is
/// written in, when it is the one that was cut.
impl Rest<'_, '_> {
    fn stmts(&mut self, stmts: &[Stmt], scope: Option<&Rc<Scope>>) -> bool {
        stmts.iter().any(|s| grow(|| self.stmt(s, scope)))
    }

    fn stmt(&mut self, s: &Stmt, scope: Option<&Rc<Scope>>) -> bool {
        match s {
            Stmt::Text(_) | Stmt::Macro { .. } => false,
            Stmt::Output { expr, .. } => self.expr(expr, scope),
            Stmt::If {
                branches, else_, ..
            } => {
                let mut arms = Vec::new();
                for (cond, arm) in branches {
                    if self.expr(cond, scope) {
                        return true;
                    }
                    // What is written under `if false` never runs.
                    if !matches!(cond, E::Lit(Lit::Bool(false))) {
                        arms.push((self.after, arm));
                    }
                }
                arms.extend(else_.iter().map(|arm| (self.after, arm)));
                let mut after = self.after;
                for (before, arm) in arms {
                    self.after = before;
                    if self.stmts(&arm.body, scope) {
                        return true;
                    }
                    after |= arm.waits && self.after;
                }
                self.after = after;
                false
            }
            Stmt::For(f) => self.for_loop(f, scope),
            Stmt::Set { value, .. } => match value {
                SetValue::Expr(e) => self.expr(e, scope),
                // A function of its own: a cut in it ends with it.
                SetValue::Capture(body) => {
                    let after = self.after;
                    let found = self.stmts(body, scope);
                    self.after = after;
                    found
                }
            },
            // It sets a variable of the whole page once its body is done.
            Stmt::SetAsync { name, body, .. } => {
                self.expr(name, scope) || self.stmts(body, scope) || self.after
            }
            Stmt::Switch {
                expr,
                cases,
                default,
                ..
            } => {
                self.expr(expr, scope)
                    || cases
                        .iter()
                        .any(|(test, body, _)| self.expr(test, scope) || self.stmts(body, scope))
                    || default.as_ref().is_some_and(|d| self.stmts(d, scope))
            }
            Stmt::Block { .. }
            | Stmt::Extends { .. }
            | Stmt::Include { .. }
            | Stmt::Import { .. }
            | Stmt::FromImport { .. } => {
                self.after = true;
                false
            }
        }
    }

    fn for_loop(&mut self, f: &ForStmt, scope: Option<&Rc<Scope>>) -> bool {
        if self.expr(&f.iter, scope) {
            return true;
        }
        let before = self.after;
        let Arm { body, waits } = &f.body;
        if self.stmts(body, scope) {
            return true;
        }
        if *waits {
            // A cut leaves the whole loop, so the items that follow run later too.
            if self.after && !before && self.stmts(body, scope) {
                return true;
            }
        } else {
            self.after = before;
        }
        f.else_.as_ref().is_some_and(|e| self.stmts(e, scope))
    }

    fn expr(&mut self, e: &E, scope: Option<&Rc<Scope>>) -> bool {
        // A paired shortcode's body and a `{% call %}`'s are run before the call, or by it.
        if self.bodies(e, scope) {
            return true;
        }
        self.after |= self.asynchronous(e);
        self.after && self.changes(e, scope)
    }

    fn bodies(&mut self, e: &E, scope: Option<&Rc<Scope>>) -> bool {
        match e {
            E::Capture(body) => self.stmts(body, scope),
            // Its variables are its own.
            E::Caller(def) => self.stmts(&def.body, None),
            _ => {
                let mut found = false;
                e.children(&mut |c| found = found || grow(|| self.bodies(c, scope)));
                found
            }
        }
    }

    fn asynchronous(&self, e: &E) -> bool {
        if let E::Filter { name, .. } = e
            && self.renderer.engine.async_calls.contains(name)
        {
            return true;
        }
        let mut found = false;
        e.children(&mut |c| found = found || grow(|| self.asynchronous(c)));
        found
    }

    fn changes(&mut self, e: &E, scope: Option<&Rc<Scope>>) -> bool {
        if let E::Call { callee, .. } = e
            && self.call_changes(callee, scope)
        {
            return true;
        }
        let mut found = false;
        e.children(&mut |c| found = found || grow(|| self.changes(c, scope)));
        found
    }

    fn call_changes(&mut self, callee: &E, scope: Option<&Rc<Scope>>) -> bool {
        if let E::Member { target, key, .. } = callee
            && let E::Lit(Lit::Str(key)) = &**key
        {
            if CHANGING.contains(&&**key) {
                return !made_here(target);
            }
            // A macro imported under a name.
            return match self.value(target, scope) {
                Some(Val::Obj(o)) => o.get(key).is_some_and(|f| self.function_changes(&f)),
                _ => false,
            };
        }
        self.value(callee, scope)
            .is_some_and(|f| self.function_changes(&f))
    }

    /// What a name holds. Reading it changes nothing.
    fn value(&mut self, e: &E, scope: Option<&Rc<Scope>>) -> Option<Val> {
        match (e, scope) {
            (E::Var(_) | E::Lookup(_), Some(scope)) => self.renderer.eval(e, scope).ok(),
            _ => None,
        }
    }

    fn function_changes(&mut self, f: &Val) -> bool {
        let Val::Func(f) = f else { return false };
        match &**f {
            Func::Joiner { .. } | Func::CyclerNext { .. } | Func::CyclerReset { .. } => true,
            Func::Method { name, .. } => CHANGING.contains(&&**name),
            Func::Macro { def, .. } => {
                if !self.read.insert(def.body.as_ptr()) {
                    return false;
                }
                let after = std::mem::replace(&mut self.after, true);
                // Its own variables are not made yet, so only names from the context are read.
                let found = grow(|| self.stmts(&def.body, None));
                self.after = after;
                found
            }
            Func::Global(_) => false,
        }
    }
}

/// Whether `e` is a value made for this expression alone.
fn made_here(e: &E) -> bool {
    match e {
        E::Array(_) => true,
        E::Call { callee, .. } => match &**callee {
            E::Member { target, key, .. } => match &**key {
                E::Lit(Lit::Str(m)) if COPYING.contains(&&**m) => true,
                // `reverse` gives back what it was called on.
                E::Lit(Lit::Str(m)) if &**m == "reverse" => made_here(target),
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

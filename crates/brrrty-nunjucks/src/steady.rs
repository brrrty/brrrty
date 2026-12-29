//! Loops that needn't run again.
//!
//! A page that reads a list whose order 11ty doesn't fix is rendered once in every order, and only
//! compared with the render that is kept (`traps::TryGuard`). Mostly it sorts the list, and then
//! loops over the very menu it had before. So while the kept render runs a loop, all that reaches
//! it from outside is noted ([`Trace`]). When a later render gets to the same loop and all of that
//! is the same, the loop would write the same, and what it wrote is taken instead.
//!
//! Only a loop whose inputs can all be told is kept. One that sets a variable of the template around
//! it, calls a macro, includes a template or reads something the template made and can change is run
//! each time ([`Trace::other`]).

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use brrrty_js::{Value, traps};

use crate::compile::{ForStmt, Program};
use crate::context::{Frame, Scope};
use crate::render::{ChunkMode, R, Renderer};
use crate::value::{Safe, Val};

/// Where a loop got a value from outside it.
#[derive(Clone, PartialEq, Eq, Hash)]
enum From {
    /// A variable, by name.
    Name(String),
    /// A JavaScript variable of the compiled template: how many functions up, and which.
    Slot(usize, usize),
    /// What a filter has as `this.page` or `this.eleventy`.
    This(&'static str),
}

/// A value that can't change, for as long as it is held.
#[derive(Clone)]
enum Held {
    V(Value),
    Safe(Arc<str>),
}

impl Held {
    /// `None` for what a template made and can change.
    fn of(v: &Val) -> Option<Held> {
        match v {
            Val::V(v) => Some(Held::V(v.clone())),
            Val::Safe(s) => Some(Held::Safe(s.0.clone())),
            Val::Arr(_) | Val::Obj(_) | Val::Func(_) | Val::Re(_) => None,
        }
    }

    fn val(&self) -> Val {
        match self {
            Held::V(v) => Val::V(v.clone()),
            Held::Safe(s) => Val::Safe(Rc::new(Safe(s.clone()))),
        }
    }

    /// Whether `v` is this very value: a list or an object with the same address.
    fn is(&self, v: &Val) -> bool {
        match (self, v) {
            (Held::V(Value::Array(a)), Val::V(Value::Array(b))) => Arc::ptr_eq(a, b),
            (Held::V(Value::Object(a)), Val::V(Value::Object(b))) => Arc::ptr_eq(a, b),
            (Held::V(Value::Map(a)), Val::V(Value::Map(b))) => Arc::ptr_eq(a, b),
            (Held::V(a), Val::V(b)) => traps::identical(a, b),
            (Held::Safe(a), Val::Safe(b)) => *a == b.0,
            // value-wildcard-ok: a value and a `SafeString` are never one
            _ => false,
        }
    }
}

/// What a loop that runs has read so far.
pub(crate) struct Trace {
    /// The loop's own frame. What is set in it or in one inside it is the loop's.
    frame: Rc<Frame>,
    reads: Vec<(From, Held)>,
    seen: HashSet<From>,
    /// The JavaScript variables it set.
    set: BTreeSet<usize>,
    /// It did something not followed here.
    other: bool,
}

/// What a loop of the kept render read, gave and left.
struct Kept {
    /// Held so that no other template takes its address, which the loop is known by.
    program: Arc<Program>,
    over: Held,
    reads: Vec<(From, Held)>,
    out: String,
    undefined: BTreeSet<String>,
    traps: Vec<String>,
    /// The JavaScript variables it set, as it left them: the same loop may read one when it runs
    /// again.
    slots: Vec<(usize, Held)>,
    steps: usize,
}

impl Renderer<'_> {
    /// Run the loop `f` over `over` with `run`, or take what it gave in the render this one is
    /// compared with.
    pub(crate) fn steady_loop(
        &mut self,
        f: &ForStmt,
        over: &Val,
        scope: &Rc<Scope>,
        out: &mut String,
        run: impl FnOnce(&mut Self, &mut String) -> R<()>,
    ) -> R<()> {
        // An `else` may read the length an earlier run of the loop left.
        if f.callbacks.is_some() || f.else_.is_some() {
            self.other();
            return run(self, out);
        }
        let reads_chunk = self.chunk_mode() != ChunkMode::Free && self.has_chunk();
        let items = Held::of(over).filter(|_| self.trace.is_none() && !reads_chunk);
        let Some(items) = items else {
            return run(self, out);
        };
        let at = std::ptr::from_ref(f) as usize;
        for (calls, kept) in traps::kept_parts(at) {
            let Some(kept) = kept.downcast_ref::<Kept>() else {
                continue;
            };
            if Arc::ptr_eq(&kept.program, &scope.tpl.program)
                && kept.over.is(over)
                && self.reads_the_same(&kept.reads, scope)
            {
                self.write(out, &kept.out)?;
                self.add_steps(kept.steps)?;
                self.undefined.extend(kept.undefined.iter().cloned());
                traps::put_back(kept.traps.iter().cloned());
                for (slot, v) in &kept.slots {
                    scope.put(0, *slot, v.val());
                }
                traps::take_part(&calls);
                return Ok(());
            }
        }
        let Some(from) = traps::part_begins() else {
            return run(self, out);
        };
        self.trace = Some(Trace {
            frame: scope.tpl.frame(),
            reads: Vec::new(),
            seen: HashSet::new(),
            set: BTreeSet::new(),
            other: false,
        });
        let steps = self.steps();
        let start = out.len();
        let traps_before = traps::take();
        let undefined_before = std::mem::take(&mut self.undefined);
        let ran = run(self, out);
        let traps = traps::take();
        traps::put_back(traps_before.into_iter().chain(traps.iter().cloned()));
        let undefined = std::mem::replace(&mut self.undefined, undefined_before);
        self.undefined.extend(undefined.iter().cloned());
        let trace = self.trace.take();
        ran?;
        let Some(trace) = trace.filter(|t| !t.other) else {
            return Ok(());
        };
        let slots: Option<Vec<_>> = trace
            .set
            .iter()
            .map(|s| Some((*s, Held::of(&scope.get(0, *s))?)))
            .collect();
        if let Some(slots) = slots {
            let kept = Kept {
                program: scope.tpl.program.clone(),
                over: items,
                reads: trace.reads,
                out: out[start..].to_string(),
                undefined,
                traps,
                slots,
                steps: self.steps() - steps,
            };
            traps::keep_part(at, from, Arc::new(kept));
        }
        Ok(())
    }

    /// Whether each of `reads` gives what it gave. Looking leaves nothing noted.
    fn reads_the_same(&mut self, reads: &[(From, Held)], scope: &Rc<Scope>) -> bool {
        let traps_before = traps::take();
        let undefined = self.undefined.clone();
        let same = reads.iter().all(|(from, had)| {
            let now = match from {
                From::Name(name) => self.lookup(name, scope).ok(),
                From::Slot(up, slot) => Some(scope.get(*up, *slot)),
                From::This(name) => Some(this_object(scope, name)),
            };
            now.is_some_and(|now| had.is(&now))
        });
        traps::take();
        traps::put_back(traps_before);
        self.undefined = undefined;
        same
    }

    /// The loop that is noted, if one is, does something that isn't followed.
    pub(crate) fn other(&mut self) {
        if let Some(t) = &mut self.trace {
            t.other = true;
        }
    }

    fn note_read(&mut self, from: From, v: &Val) {
        let Some(t) = &mut self.trace else { return };
        if t.other || t.seen.contains(&from) {
            return;
        }
        match Held::of(v) {
            Some(v) => {
                t.seen.insert(from.clone());
                t.reads.push((from, v));
            }
            None => t.other = true,
        }
    }

    /// `name` was looked up from `scope`, and gave `v`.
    pub(crate) fn note_lookup(&mut self, name: &str, v: &Val, scope: &Rc<Scope>) {
        if let Some(t) = &self.trace
            && !scope.tpl.frame().has_within(name, &t.frame)
        {
            self.note_read(From::Name(name.to_string()), v);
        }
    }

    /// The JavaScript variable `slot`, `up` functions up, was read, and gave `v`.
    pub(crate) fn note_slot(&mut self, up: usize, slot: usize, v: &Val) {
        if let Some(t) = &self.trace
            && !(up == 0 && t.set.contains(&slot))
        {
            self.note_read(From::Slot(up, slot), v);
        }
    }

    /// The JavaScript variable `slot`, `up` functions up, is set.
    pub(crate) fn note_put(&mut self, up: usize, slot: usize) {
        if let Some(t) = &mut self.trace {
            t.other |= up > 0;
            t.set.insert(slot);
        }
    }

    /// `{% set name %}` is about to run.
    pub(crate) fn note_set(&mut self, name: &str, scope: &Rc<Scope>) {
        if let Some(t) = &mut self.trace {
            // It sets the variable where there is one: only one of the loop's own is the loop's.
            let frame = scope.tpl.frame();
            t.other |= name.contains('.')
                || (!frame.has_within(name, &t.frame) && !frame.lookup(name).is_undefined());
        }
    }

    /// The filter `name`, one an embedder registered, is about to be called.
    pub(crate) fn note_filter(&mut self, name: &str, scope: &Rc<Scope>) {
        if self.trace.is_none() {
            return;
        }
        // What a JavaScript filter asks of the site's code is noted where it is asked.
        if !self.engine.js_filters.contains(name) && !self.engine.steady.contains(name) {
            self.other();
        }
        for name in ["page", "eleventy"] {
            self.note_read(From::This(name), &this_object(scope, name));
        }
    }
}

fn this_object(scope: &Rc<Scope>, name: &str) -> Val {
    crate::filters::top_object(scope, name).map_or_else(Val::undef, Val::V)
}

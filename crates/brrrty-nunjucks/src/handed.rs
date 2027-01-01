//! What a JavaScript filter may have kept of a template's own lists and objects.
//!
//! 11ty hands a filter the very list the template made, so one it keeps on `this` shows a later
//! `push` or `reverse`. Brrrty hands it a copy. So each `Context` holds on to what its filters were
//! handed once they keep something, and its next call says what those the template changed since are
//! now.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use brrrty_js::functions::Made;

use crate::context::Context;
use crate::value::Val;

thread_local! {
    /// What was changed on this thread, by address, since something was first held. `None` while
    /// nothing is. One that isn't held may be gone, and its address another's: that one is then sent
    /// again for nothing.
    static CHANGES: RefCell<Option<Vec<usize>>> = const { RefCell::new(None) };
}

/// Note that the template changed `v`, a list or an object it made.
pub(crate) fn note_change(v: &Val) {
    CHANGES.with(|c| {
        if let Some(changes) = &mut *c.borrow_mut()
            && let Some(at) = address(v)
        {
            changes.push(at);
        }
    });
}

/// The last render on this thread is over.
pub(crate) fn forget_changes() {
    CHANGES.with(|c| *c.borrow_mut() = None);
}

fn address(v: &Val) -> Option<usize> {
    match v {
        Val::Arr(a) => Some(Rc::as_ptr(a) as usize),
        Val::Obj(o) => Some(Rc::as_ptr(o) as usize),
        Val::V(_) | Val::Safe(_) | Val::Func(_) | Val::Re(_) => None,
    }
}

/// What in the list or object `v` the template made, by its key there.
fn parts(v: &Val) -> Vec<(String, Val)> {
    let made = |(_, x): &(String, Val)| address(x).is_some();
    match v {
        Val::Arr(a) => (a.borrow().iter().enumerate())
            .filter(|(_, x)| address(x).is_some())
            .map(|(i, x)| (i.to_string(), x.clone()))
            .collect(),
        Val::Obj(o) => (o.props.borrow().iter())
            .map(|(k, x)| (k.clone(), x.clone()))
            .filter(made)
            .collect(),
        Val::V(_) | Val::Safe(_) | Val::Func(_) | Val::Re(_) => Vec::new(),
    }
}

/// Which list or object of the template's `v` is, if it is one. Its address says: one that is held
/// stays where it is, and the runtime knows no others. For a value that could be handed over, so
/// that isn't in itself.
pub(crate) fn made(v: &Val) -> Option<Made> {
    let id = address(v)? as u64;
    let parts = (parts(v).iter())
        .filter_map(|(k, x)| Some((k.clone(), crate::render::grow(|| made(x))?)))
        .collect();
    Some(Made { id, parts })
}

/// [`made`] for an argument: `None` too for a list or object written in the call itself (`x | f([1])`).
/// Nothing else has it, so the template can't change it or hand it over again.
pub(crate) fn made_argument(v: &Val) -> Option<Made> {
    let named = match v {
        Val::Arr(a) => Rc::strong_count(a) > 1,
        Val::Obj(o) => Rc::strong_count(o) > 1,
        Val::V(_) | Val::Safe(_) | Val::Func(_) | Val::Re(_) => return None,
    };
    made(v).filter(|made| named || !made.parts.is_empty())
}

#[derive(Default)]
pub(crate) struct Handed {
    held: RefCell<HashMap<usize, Val>>,
    /// How many of [`CHANGES`] the runtime was told of.
    told: Cell<usize>,
}

impl Handed {
    /// Those held that changed since the runtime was last told.
    pub fn changed(&self) -> Vec<Val> {
        let held = self.held.borrow();
        if held.is_empty() {
            return Vec::new();
        }
        CHANGES.with(|c| {
            let changes = c.borrow();
            let new = changes.as_ref().and_then(|c| c.get(self.told.get()..));
            let mut seen = HashSet::new();
            (new.unwrap_or_default().iter())
                .filter(|at| seen.insert(**at))
                .filter_map(|at| held.get(at).cloned())
                .collect()
        })
    }

    /// A call reached the runtime, which keeps its `this`: it may have kept `args`, or a variable
    /// where it has those, and knows what changed.
    pub fn keep(&self, args: &[Val], context: &Context) {
        let mut todo = self.changed();
        for v in &todo {
            self.held.borrow_mut().remove(&address(v).unwrap_or(0));
        }
        todo.extend(args.iter().filter(|a| made_argument(a).is_some()).cloned());
        if context.this.holds_vars() {
            todo.extend(context.vars.borrow().own().values().cloned());
        }
        while let Some(v) = todo.pop() {
            if let Some(at) = address(&v)
                && self.held.borrow_mut().insert(at, v.clone()).is_none()
            {
                todo.extend(parts(&v).into_iter().map(|(_, x)| x));
            }
        }
        if !self.held.borrow().is_empty() {
            context.this.follow_template();
            self.told
                .set(CHANGES.with(|c| c.borrow_mut().get_or_insert_default().len()));
        }
    }

    pub fn clear(&self) {
        self.held.borrow_mut().clear();
    }
}

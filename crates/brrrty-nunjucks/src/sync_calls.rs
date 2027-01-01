//! Asynchronous calls inside what Nunjucks runs as a synchronous function.
//!
//! Nunjucks writes a macro, a `caller` and a `{% set %}` block's body as JavaScript functions
//! that return their buffer. An asynchronous call opens a callback, and the function returns
//! before it, so it gives back only what it had written. A template's root, blocks and includes
//! wait.
//!
//! An `if` or a `for` closes the callbacks opened in it at its end, so the call ends only its
//! body (one item's, in a `for`) and what follows is written. Unless Nunjucks's transformer
//! gave the statement a callback of its own, for something asynchronous written in it
//! ([`Arm::waits`]): then the cut goes on outwards. [`Renderer::until_cut`] is where one ends.
//!
//! An include, a block or an import in such a body waits like the body itself: not at all.
//! 11ty leaves out what it was waiting for and the rest of the body, and in a template
//! (whose buffer is still written to) may add them further on. Brrrty refuses the page.
//!
//! An asynchronous filter is lifted out of its statement, which in a `{% filter %}` block or a
//! `caller` makes JavaScript that fails. In a `{% set %}` block or a macro's default it isn't
//! lifted, so 11ty fails or writes the promise. Brrrty refuses the page in all four. Compared
//! with 11ty 3.1.8 and nunjucks 3.2.4.
//!
//! Nor does Nunjucks's transformer walk a `{% switch %}`'s value or cases: nothing there
//! gets a callback. It does walk the default, where one is a syntax error.
//!
//! From 4.0.0-alpha.9, 11ty waits in all of these, and none of this applies
//! ([`Engine::set_waits_everywhere`](crate::Engine::set_waits_everywhere)):
//! [`Renderer::asynchronous_call`] is the one place that decides.

use std::collections::HashSet;
use std::rc::Rc;

mod rest;
#[cfg(test)]
mod tests;

use self::rest::Change;
use crate::compile::{Arm, E, Stmt};
use crate::context::Scope;
use crate::jsops;
use crate::parser::SHORTCODE_PREFIX;
use crate::render::{R, RenderErr, Renderer, grow};

/// The asynchronous call that cut a function, and the statements it was cut in.
#[derive(Clone)]
pub(crate) struct CutBy {
    call: String,
    /// By address: they are part of a compiled template, which outlives the run of it.
    at: HashSet<*const Stmt>,
}

/// The kind of function a statement is written in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Lexical {
    /// A template's root or a block.
    #[default]
    Template,
    Macro,
    Caller,
    /// A macro's default for a keyword argument.
    Default,
    SetBlock,
    FilterBlock,
}

impl Lexical {
    fn place(self) -> &'static str {
        match self {
            Lexical::Template => "a template that a macro or a block of text runs",
            Lexical::Macro => "a macro",
            Lexical::Caller => "a `{% call %}` block",
            Lexical::Default => "a macro's default value",
            Lexical::SetBlock => "a `{% set %}` block",
            Lexical::FilterBlock => "a `{% filter %}` block",
        }
    }
}

impl Renderer<'_> {
    /// What happens at the asynchronous call `name` (a filter, or a shortcode under its
    /// prefix), once it is made: nothing where Nunjucks waits for it, a cut of the function
    /// it is in, or a refusal.
    pub(crate) fn asynchronous_call(&mut self, name: &str) -> R<()> {
        if self.engine.waits_everywhere {
            return Ok(());
        }
        // A file or block an `if` or `for` loads is finished after that has gone on without it.
        let loaded = self.sync == 0 && self.loaded_in_sync_arm;
        if self.sync == 0 && !loaded {
            // The page waits here, so the rest of what was cut before runs.
            return self.sets_later.take().map_or(Ok(()), Err);
        }
        let short = name.strip_prefix(SHORTCODE_PREFIX);
        let shown = short.unwrap_or(name);
        let place = if loaded {
            "a file or block that an `if` or a `for` includes or imports"
        } else {
            self.lexical.place()
        };
        if self.engine.callback_calls.contains(name) {
            return Err(jsops::unsupported(format!(
                "Brrrty doesn't run `{shown}`, which takes a callback, in {place}"
            ))
            .with_help(
                "11ty writes its result there only if it calls the callback before it returns, \
                 which Brrrty can't tell; add it with `addAsyncFilter`, or call it outside",
            ));
        }
        if loaded {
            return Err(jsops::unsupported(format!(
                "Brrrty doesn't run the asynchronous `{shown}` in {place}: 11ty leaves it out, \
                 with the rest of the statement"
            ))
            .with_help("move the include, block or import out of the `if` or `for`"));
        }
        let eleventy = match self.lexical {
            Lexical::Template | Lexical::Macro => None,
            Lexical::SetBlock if short.is_some() => None,
            Lexical::SetBlock | Lexical::Default => {
                Some("11ty fails there, or writes `[object Promise]`")
            }
            Lexical::Caller | Lexical::FilterBlock => Some("11ty fails there"),
        };
        if let Some(eleventy) = eleventy {
            return Err(jsops::unsupported(format!(
                "Brrrty doesn't run the asynchronous `{shown}` in {place}: {eleventy}"
            ))
            .with_help("call it outside, and pass the result in"));
        }
        // A loop's items can each be cut; the first call is the one named.
        self.cut.get_or_insert_with(|| CutBy {
            call: shown.to_string(),
            at: HashSet::new(),
        });
        Err(RenderErr::Cut)
    }

    /// Refuses the asynchronous `name` in a `switch`'s value or cases, where Nunjucks calls
    /// it with no callback.
    pub(crate) fn call_in_case(&self, name: &str) -> R<()> {
        if !self.in_case || self.engine.waits_everywhere {
            return Ok(());
        }
        let eleventy = match name.strip_prefix(SHORTCODE_PREFIX) {
            Some(_) => "11ty leaves out what it writes",
            None => "11ty fails there",
        };
        let name = name.strip_prefix(SHORTCODE_PREFIX).unwrap_or(name);
        Err(jsops::unsupported(format!(
            "Brrrty doesn't run the asynchronous `{name}` in a `{{% switch %}}` case: {eleventy}"
        ))
        .with_help("call it before the `switch`, or use `if` and `elif`"))
    }

    /// Runs `body` as a function Nunjucks runs synchronously: what it wrote when the first
    /// asynchronous call in it started is all it gives. 11ty runs the rest once the call
    /// finishes, which Brrrty never does, so a rest that changes something is refused.
    pub(crate) fn sync_function(
        &mut self,
        lexical: Lexical,
        scope: &Rc<Scope>,
        body: &[Stmt],
    ) -> R<String> {
        let outer = std::mem::replace(&mut self.lexical, lexical);
        self.sync += 1;
        let in_case = std::mem::replace(&mut self.in_case, false);
        let mut out = String::new();
        let outer_cut = self.cut.take();
        let cut = self.until_cut(scope, |r| r.exec(body, scope, &mut out));
        self.sync -= 1;
        self.in_case = in_case;
        self.lexical = outer;
        let lost = match cut {
            Ok(true) if lexical == Lexical::FilterBlock => Err(jsops::unsupported(
                "Brrrty doesn't run an asynchronous call under a `{% filter %}` block",
            )),
            Ok(_) => self.lost_change(lexical, body, scope),
            Err(e) => Err(e),
        };
        self.cut = outer_cut;
        lost.map(|()| out)
    }

    /// Notes that the statement `s` was cut, if `e` says so.
    pub(crate) fn note_cut(&mut self, e: &RenderErr, s: &Stmt) {
        if let (RenderErr::Cut, Some(cut)) = (e, &mut self.cut) {
            cut.at.insert(std::ptr::from_ref(s));
        }
    }

    /// Refuses `body`, written in a function of this kind, if it was cut and what is left of
    /// it may change something. One that only sets variables is refused when the page next
    /// waits: before that, nothing can show them, and after its end they are gone.
    pub(crate) fn lost_change(
        &mut self,
        lexical: Lexical,
        body: &[Stmt],
        scope: &Rc<Scope>,
    ) -> R<()> {
        let Some(cut) = self.cut.clone() else {
            return Ok(());
        };
        let change = self.rest_changes(&cut, lexical, body, scope);
        if change == Change::None {
            return Ok(());
        }
        let call = &cut.call;
        let refused = jsops::unsupported(format!(
            "Brrrty doesn't run what may be a change made after the asynchronous `{call}` in {}: \
             11ty makes it when the call finishes, where later output can show it",
            lexical.place()
        ))
        .with_help("make the change before the call, or call it outside");
        if change == Change::Variables {
            self.sets_later.get_or_insert(refused);
            return Ok(());
        }
        Err(refused)
    }

    /// Runs the body of an `if` or a `for`.
    pub(crate) fn arm(&mut self, arm: &Arm, scope: &Rc<Scope>, out: &mut String) -> R<()> {
        let outer = std::mem::replace(&mut self.in_sync_arm, !arm.waits);
        let r = if arm.waits {
            self.exec(&arm.body, scope, out)
        } else {
            self.until_cut(scope, |r| r.exec(&arm.body, scope, out))
                .map(drop)
        };
        self.in_sync_arm = outer;
        r
    }

    /// Runs an include, a block or an import.
    pub(crate) fn load<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let outer = self.loaded_in_sync_arm;
        self.loaded_in_sync_arm |= self.in_sync_arm;
        let in_case = std::mem::replace(&mut self.in_case, false);
        let r = f(self);
        self.in_case = in_case;
        self.loaded_in_sync_arm = outer;
        r
    }

    /// Runs `f`, where a cut ends; gives whether there was one. The loops it was cut out of
    /// are left as they were.
    fn until_cut(&mut self, scope: &Rc<Scope>, f: impl FnOnce(&mut Self) -> R<()>) -> R<bool> {
        let frame = scope.tpl.frame();
        let interleaved = self.interleaved;
        match f(self) {
            Ok(()) => Ok(false),
            Err(RenderErr::Cut) => {
                scope.tpl.set_frame(frame);
                self.interleaved = interleaved;
                Ok(true)
            }
            Err(e) => Err(e),
        }
    }

    /// The operands `and`, `or` or an inline `if` did not evaluate. Nunjucks lifts an
    /// asynchronous filter out of its statement, so it is called there all the same.
    pub(crate) fn skipped<'e>(&mut self, operands: impl IntoIterator<Item = &'e E>) -> R<()> {
        // In a `switch`'s cases nothing is lifted.
        if self.in_case || self.sync == 0 && !self.loaded_in_sync_arm && self.sets_later.is_none() {
            return Ok(());
        }
        for e in operands {
            grow(|| self.skipped_in(e))?;
        }
        Ok(())
    }

    fn skipped_in(&mut self, e: &E) -> R<()> {
        match e {
            E::Lit(_)
            | E::Var { .. }
            | E::Lookup(_)
            | E::OutOfScope(_)
            | E::Caller(_)
            | E::Capture(_) => Ok(()),
            E::ChunkItems { generic }
            | E::ChunkSafe { generic }
            | E::ChunkReverse { generic }
            | E::Floor(generic)
            | E::Not(generic)
            | E::Neg(generic)
            | E::Pos(generic) => self.skipped([&**generic]),
            E::Comma(items) | E::Array(items) | E::And(items) | E::Or(items) => self.skipped(items),
            E::Dict(pairs) => self.skipped(pairs.iter().map(|(_, v)| v)),
            E::Member { target, key, .. } => self.skipped([&**target, &**key]),
            E::Call {
                callee,
                args,
                kwargs,
                ..
            } => {
                self.skipped([&**callee])?;
                self.skipped(args)?;
                self.skipped(kwargs.iter().flatten().map(|(_, v)| v))
            }
            E::Filter {
                name, args, kwargs, ..
            } => {
                self.skipped(args)?;
                self.skipped(kwargs.iter().flatten().map(|(_, v)| v))?;
                if self.engine.async_calls.contains(name) {
                    self.asynchronous_call(name)?;
                }
                Ok(())
            }
            E::Test { operand, arg, .. } => {
                self.skipped([&**operand])?;
                self.skipped(arg.as_deref())
            }
            E::In { lhs, rhs, .. } => self.skipped([&**lhs, &**rhs]),
            E::Pow(a, b) => self.skipped([&**a, &**b]),
            E::Cond { cond, then, else_ } => {
                self.skipped([&**cond, &**then])?;
                self.skipped(else_.as_deref())
            }
            E::Chain { first, rest } => {
                self.skipped([&**first])?;
                self.skipped(rest.iter().map(|(_, v)| v))
            }
        }
    }
}

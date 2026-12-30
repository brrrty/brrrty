//! Asynchronous calls inside what Nunjucks runs as a synchronous function.
//!
//! Nunjucks writes a macro, a `caller` and a `{% set %}` block's body as JavaScript functions
//! that return their buffer. An asynchronous call opens a callback, and the function returns
//! before it, so it gives back only what it had written. A template's root, blocks and includes
//! wait. An asynchronous filter is lifted out of its statement, which in a `{% set %}` block, a
//! `{% filter %}` block or a `caller` makes JavaScript that fails: 11ty's build stops there, so
//! Brrrty refuses the page. Compared with 11ty 3.1.8 and nunjucks 3.2.4.

use std::rc::Rc;

use crate::compile::E;
use crate::context::Scope;
use crate::jsops;
use crate::parser::SHORTCODE_PREFIX;
use crate::render::{R, RenderErr, Renderer, grow};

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
        if self.sync == 0 {
            return Ok(());
        }
        let short = name.strip_prefix(SHORTCODE_PREFIX);
        let shown = short.unwrap_or(name);
        let place = self.lexical.place();
        if self.engine.callback_calls.contains(name) {
            return Err(jsops::unsupported(format!(
                "Brrrty doesn't run `{shown}`, which takes a callback, in {place}"
            ))
            .with_help(
                "11ty writes its result there only if it calls the callback before it returns, \
                 which Brrrty can't tell; add it with `addAsyncFilter`, or call it outside",
            ));
        }
        let fails = match self.lexical {
            Lexical::Template | Lexical::Macro => false,
            Lexical::SetBlock => short.is_none(),
            Lexical::Caller | Lexical::Default | Lexical::FilterBlock => true,
        };
        if fails {
            return Err(jsops::unsupported(format!(
                "Brrrty doesn't run the asynchronous `{shown}` in {place}: 11ty fails there"
            ))
            .with_help("call it outside, and pass the result in"));
        }
        Err(RenderErr::Cut)
    }

    /// Runs `f` as the body of a function Nunjucks runs synchronously: what it wrote when
    /// the first asynchronous call in it started is all it gives.
    pub(crate) fn sync_function(
        &mut self,
        lexical: Lexical,
        scope: &Rc<Scope>,
        f: impl FnOnce(&mut Self, &mut String) -> R<()>,
    ) -> R<String> {
        let outer = std::mem::replace(&mut self.lexical, lexical);
        let frame = scope.tpl.frame();
        let interleaved = self.interleaved;
        self.sync += 1;
        let mut out = String::new();
        let ran = f(self, &mut out);
        self.sync -= 1;
        self.lexical = outer;
        match ran {
            Ok(()) => Ok(out),
            // The loops it was cut out of are left as they were.
            Err(RenderErr::Cut) => {
                scope.tpl.set_frame(frame);
                self.interleaved = interleaved;
                if lexical == Lexical::FilterBlock {
                    return Err(jsops::unsupported(
                        "Brrrty doesn't run an asynchronous call under a `{% filter %}` block",
                    ));
                }
                Ok(out)
            }
            Err(e) => Err(e),
        }
    }

    /// The operands `and`, `or` or an inline `if` did not evaluate. Nunjucks lifts an
    /// asynchronous filter out of its statement, so it is called there all the same.
    pub(crate) fn skipped<'e>(&mut self, operands: impl IntoIterator<Item = &'e E>) -> R<()> {
        if self.sync == 0 {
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
            | E::Var(_)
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

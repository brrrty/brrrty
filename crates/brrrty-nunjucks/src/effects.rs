//! What a statement can do that a later one could notice, whether or not it runs to its end.

use crate::Engine;
use crate::compile::{E, Stmt};

/// How many calls `s` can make that may do more than give a value (functions, methods, and filters
/// and shortcodes that aren't Brrrty's own), at any depth. `None` where it may set a name, or run
/// what isn't written in it.
pub(crate) fn calls(s: &Stmt, engine: &Engine) -> Option<usize> {
    match s {
        Stmt::Text(_) => Some(0),
        Stmt::Output { expr, .. } => of(expr, engine),
        Stmt::If {
            branches, else_, ..
        } => {
            let mut n = body(else_.iter().flatten(), engine)?;
            for (cond, then) in branches {
                n += of(cond, engine)? + body(then, engine)?;
            }
            Some(n)
        }
        Stmt::For(f) => Some(
            of(&f.iter, engine)? + body(&f.body, engine)? + body(f.else_.iter().flatten(), engine)?,
        ),
        Stmt::Switch {
            expr,
            cases,
            default,
            ..
        } => {
            let mut n = of(expr, engine)? + body(default.iter().flatten(), engine)?;
            for (test, then, _) in cases {
                n += of(test, engine)? + body(then, engine)?;
            }
            Some(n)
        }
        Stmt::Set { .. }
        | Stmt::SetAsync { .. }
        | Stmt::Block { .. }
        | Stmt::Extends { .. }
        | Stmt::Include { .. }
        | Stmt::Macro { .. }
        | Stmt::Import { .. }
        | Stmt::FromImport { .. } => None,
    }
}

fn body<'a>(stmts: impl IntoIterator<Item = &'a Stmt>, engine: &Engine) -> Option<usize> {
    stmts.into_iter().map(|s| calls(s, engine)).sum()
}

fn all<'a>(exprs: impl IntoIterator<Item = &'a E>, engine: &Engine) -> Option<usize> {
    exprs.into_iter().map(|e| of(e, engine)).sum()
}

fn named<'a>(pairs: impl IntoIterator<Item = &'a (String, E)>, engine: &Engine) -> Option<usize> {
    all(pairs.into_iter().map(|(_, e)| e), engine)
}

fn of(e: &E, engine: &Engine) -> Option<usize> {
    crate::render::grow(|| {
        Some(match e {
            E::Lit(_) | E::Var(_) | E::Lookup(_) | E::OutOfScope(_) => 0,
            E::ChunkItems { generic } | E::ChunkSafe { generic } => of(generic, engine)?,
            // The generic one is a call.
            E::ChunkReverse { generic } => of(generic, engine)?.max(1),
            E::Comma(l) | E::Array(l) | E::And(l) | E::Or(l) => all(l, engine)?,
            E::Dict(pairs) => named(pairs, engine)?,
            E::Member { target, key, .. } => of(target, engine)? + of(key, engine)?,
            E::Call {
                callee,
                args,
                kwargs,
                ..
            } => {
                1 + of(callee, engine)?
                    + all(args, engine)?
                    + named(kwargs.iter().flatten(), engine)?
            }
            E::Filter {
                name, args, kwargs, ..
            } => {
                let own = engine.steady.contains(name) || !engine.filters.contains_key(name);
                usize::from(!own) + all(args, engine)? + named(kwargs.iter().flatten(), engine)?
            }
            E::Test { operand, arg, .. } => of(operand, engine)? + all(arg.as_deref(), engine)?,
            E::In { lhs, rhs, .. } => of(lhs, engine)? + of(rhs, engine)?,
            E::Pow(a, b) => of(a, engine)? + of(b, engine)?,
            E::Cond { cond, then, else_ } => {
                of(cond, engine)? + of(then, engine)? + all(else_.as_deref(), engine)?
            }
            E::Caller(def) => named(&def.kwargs, engine)? + body(&def.body, engine)?,
            E::Capture(stmts) => body(stmts, engine)?,
            E::Floor(e) | E::Not(e) | E::Neg(e) | E::Pos(e) => of(e, engine)?,
            E::Chain { first, rest } => {
                of(first, engine)? + all(rest.iter().map(|(_, e)| e), engine)?
            }
        })
    })
}

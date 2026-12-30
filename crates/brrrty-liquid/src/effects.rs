//! What a node can do that a later one could notice, whether or not it renders to its end.

use crate::Engine;
use crate::ast::{Branch, FilteredValue, Node, TagKind};
use crate::engine::Filter;

/// How many calls `node` can make that may do more than give a value (filters and shortcodes that
/// aren't LiquidJS's own), at any depth. `None` where it may set a name or a register, end a loop,
/// or render what isn't written in it.
pub(crate) fn calls(node: &Node, engine: &Engine) -> Option<usize> {
    let tag = match node {
        Node::Text(_) => return Some(0),
        Node::Output(o) => return Some(value(&o.value, engine)),
        Node::Tag(t) => &t.kind,
    };
    crate::lexer::grow(|| match tag {
        TagKind::If {
            branches,
            else_body,
        } => Some(of_branches(branches, engine)? + body(else_body.iter().flatten(), engine)?),
        TagKind::Unless {
            branches,
            else_body,
        } => Some(of_branches(branches, engine)? + body(else_body, engine)?),
        TagKind::Case {
            value: v,
            whens,
            else_body,
        } => {
            let whens: Option<usize> = whens.iter().map(|w| body(&w.body, engine)).sum();
            Some(value(v, engine) + whens? + body(else_body, engine)?)
        }
        TagKind::Liquid { body: b } => body(b, engine),
        TagKind::Shortcode { body: b, .. } => Some(1 + body(b.iter().flatten(), engine)?),
        TagKind::Echo { value: v } => Some(v.as_ref().map_or(0, |v| value(v, engine))),
        TagKind::Raw { .. } | TagKind::Comment | TagKind::InlineComment => Some(0),
        // A loop keeps where it ended, for `offset: continue`.
        TagKind::For(_)
        | TagKind::Tablerow(_)
        | TagKind::Break
        | TagKind::Continue
        | TagKind::Assign { .. }
        | TagKind::Capture { .. }
        | TagKind::Increment { .. }
        | TagKind::Decrement { .. }
        | TagKind::Cycle { .. }
        | TagKind::Include(_)
        | TagKind::Render(_)
        | TagKind::Layout(_)
        | TagKind::Block { .. }
        | TagKind::RawBlock { .. }
        | TagKind::RawShortcode { .. } => None,
    })
}

fn body<'a>(nodes: impl IntoIterator<Item = &'a Node>, engine: &Engine) -> Option<usize> {
    nodes.into_iter().map(|n| calls(n, engine)).sum()
}

fn of_branches(branches: &[Branch], engine: &Engine) -> Option<usize> {
    let each = |b: &Branch| Some(value(&b.condition, engine) + body(&b.body, engine)?);
    branches.iter().map(each).sum()
}

/// Only filters make calls: a path or an operator doesn't.
fn value(v: &FilteredValue, engine: &Engine) -> usize {
    let own = |name: &str| matches!(engine.filters.get(name), Some(Filter::Builtin(_)));
    v.filters.iter().filter(|f| !own(&f.name)).count()
}

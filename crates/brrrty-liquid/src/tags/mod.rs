//! Tag rendering, one module per tag family.

mod branch;
mod iteration;
pub(crate) mod layout;
mod partials;
mod variable;

use crate::TagAt;
use crate::ast::{Tag, TagKind};
use crate::render::{R, Renderer};

/// Renders one tag into `out`.
pub(crate) fn render(r: &mut Renderer<'_>, tag: &Tag, out: &mut String) -> R<()> {
    match &tag.kind {
        TagKind::If {
            branches,
            else_body,
        } => branch::if_tag(r, branches, else_body.as_deref(), out),
        TagKind::Unless {
            branches,
            else_body,
        } => branch::unless(r, branches, else_body, out),
        TagKind::Case {
            value,
            whens,
            else_body,
        } => branch::case(r, value, whens, else_body, out),
        TagKind::For(f) => iteration::for_tag(r, f, out),
        TagKind::Tablerow(t) => iteration::tablerow(r, t, out),
        TagKind::Break => {
            r.ctx.break_called = true;
            Ok(())
        }
        TagKind::Continue => {
            r.ctx.continue_called = true;
            Ok(())
        }
        TagKind::Cycle { group, candidates } => {
            iteration::cycle(r, group.as_ref(), candidates, out)
        }
        TagKind::Assign { name, value } => variable::assign(r, name, value),
        TagKind::Capture { name, body } => variable::capture(r, name, body),
        TagKind::Increment { name } => variable::increment(r, name, 1.0, out),
        TagKind::Decrement { name } => variable::increment(r, name, -1.0, out),
        TagKind::Echo { value } => variable::echo(r, value.as_ref(), out),
        TagKind::Raw { text } => r.write(out, text),
        TagKind::Comment | TagKind::InlineComment => Ok(()),
        TagKind::RawBlock { args, body } => {
            let f = r
                .engine
                .raw_blocks
                .get(&tag.name)
                .expect("a raw block is parsed only when the engine has it")
                .clone();
            let at = TagAt {
                template: &r.template,
                line: tag.span.line,
            };
            let html = f(at, args, body).map_err(|e| {
                let err = crate::render::RenderErr::new(e.kind, e.message);
                match e.help {
                    Some(h) => err.with_help(h),
                    None => err,
                }
            })?;
            r.write(out, &html)
        }
        TagKind::RawShortcode { args, body } => {
            variable::raw_shortcode(r, &tag.name, args, body, out)
        }
        TagKind::Shortcode { args, body } => {
            variable::shortcode(r, &tag.name, args, body.as_deref(), out)
        }
        TagKind::Liquid { body } => r.render_nodes(body, out),
        TagKind::Layout(l) => layout::layout(r, l, out),
        TagKind::Block { name, body } => layout::block(r, name, body, out),
        TagKind::Include(i) => partials::include(r, i, out),
        TagKind::Render(rn) => partials::render(r, rn, out),
    }
}

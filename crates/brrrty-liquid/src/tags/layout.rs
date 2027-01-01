//! `layout` and `block`, as LiquidJS's `LayoutTag`, `BlockTag` and
//! `BlockDrop`.
//!
//! `{% layout "file" %}` first renders the rest of the template with blocks
//! being stored: each `{% block %}` prints nothing and is kept under its name.
//! Then it renders the file, where a `{% block %}` prints what was stored under
//! its name, or its own body. What was rendered outside the blocks fills the
//! unnamed block.
//!
//! [`Context`]'s `blocks` and `store_blocks` are LiquidJS's registers:
//! `include` and `render` give their partial new ones, and nothing clears them
//! when a layout ends.
//!
//! [`Context`]: crate::context::Context

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use super::partials;
use crate::ast::{FilePath, Layout, Node};
use crate::context::Val;
use crate::error::ErrorKind;
use crate::render::{R, RenderErr, Renderer};

/// The most blocks of one name that may be stacked on each other. LiquidJS
/// runs out of call stack some way past this.
const MAX_STACKED: usize = 1000;

/// LiquidJS keeps blocks in a plain object, so these names are taken before any
/// block is stored: 11ty prints nothing for such a block, or fails.
const OBJECT_NAMES: [&str; 12] = [
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "__proto__",
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
];

/// The body of one `{% block %}` tag.
#[derive(Debug, Clone)]
pub(crate) struct Body {
    /// The [`Renderer::load`] the tag is in.
    load: usize,
    /// The file the tag is in: a partial named in the body is looked for
    /// next to it.
    template: Rc<str>,
    nodes: Arc<Vec<Node>>,
}

/// What is stored under a block's name.
#[derive(Debug)]
pub(crate) enum Stored {
    /// What a template rendered outside its blocks.
    Text(String),
    Body(Body),
    /// A block stored over one that was already there: `first` still prints,
    /// and `then` is its `block.super`.
    Stacked {
        first: Rc<Stored>,
        then: Body,
        height: usize,
    },
}

/// What `block.super` renders. `None` renders nothing.
pub(crate) type Parent = Option<Rc<ParentBlock>>;

#[derive(Debug)]
pub(crate) struct ParentBlock {
    body: Body,
    parent: Parent,
}

pub(super) fn layout(r: &mut Renderer<'_>, l: &Layout, out: &mut String) -> R<()> {
    if matches!(l.file, FilePath::None) {
        r.ctx.store_blocks = false;
        return r.render_nodes(&l.body, out);
    }
    let name = partials::file_name(r, &l.file, "layout")?;
    let (path, template) = partials::load(r, &name, "layout")?;

    r.ctx.store_blocks = true;
    let mut rest = String::new();
    r.render_nodes(&l.body, &mut rest)?;
    r.ctx
        .blocks
        .entry(String::new())
        .or_insert_with(|| Rc::new(Stored::Text(rest)));
    r.ctx.store_blocks = false;

    let args = r.eval_hash(&l.args)?.into_iter().collect();
    r.ctx.scopes.push(args);
    let result = partials::run(r, &name, path, &template, "layout", out);
    r.ctx.scopes.pop();
    result
}

pub(super) fn block(
    r: &mut Renderer<'_>,
    name: &str,
    nodes: &Arc<Vec<Node>>,
    out: &mut String,
) -> R<()> {
    if OBJECT_NAMES.contains(&name) {
        return Err(RenderErr::new(
            ErrorKind::Render,
            format!("a `{{% block %}}` named `{name}` isn't supported"),
        )
        .with_help("give the block another name"));
    }
    let body = Body {
        load: r.load,
        template: r.template.clone(),
        nodes: nodes.clone(),
    };
    let stored = match r.ctx.blocks.get(name) {
        Some(first) => {
            let height = match **first {
                Stored::Stacked { height, .. } => height + 1,
                _ => 1,
            };
            if height > MAX_STACKED {
                return Err(RenderErr::new(
                    ErrorKind::Limit,
                    format!("more than {MAX_STACKED} blocks named `{name}`"),
                )
                .with_help("a `{% block %}` inside a loop is stored once for each pass"));
            }
            Rc::new(Stored::Stacked {
                first: first.clone(),
                then: body,
                height,
            })
        }
        None => Rc::new(Stored::Body(body)),
    };
    if r.ctx.store_blocks {
        r.ctx.blocks.insert(name.to_string(), stored);
        return Ok(());
    }
    print(r, &stored, out)
}

/// Renders what is stored under a name.
fn print(r: &mut Renderer<'_>, mut stored: &Stored, out: &mut String) -> R<()> {
    let mut parent = None;
    loop {
        match stored {
            Stored::Text(text) => return r.write(out, text),
            Stored::Body(body) => return render_body(r, body, parent, out),
            Stored::Stacked { first, then, .. } => {
                parent = Some(Rc::new(ParentBlock {
                    body: then.clone(),
                    parent,
                }));
                stored = first;
            }
        }
    }
}

/// `{{ block.super }}`.
pub(crate) fn render_parent(r: &mut Renderer<'_>, parent: &Parent) -> R<Val> {
    let mut out = String::new();
    if let Some(p) = parent {
        render_body(r, &p.body, p.parent.clone(), &mut out)?;
    }
    Ok(Val::string(out))
}

fn render_body(r: &mut Renderer<'_>, body: &Body, parent: Parent, out: &mut String) -> R<()> {
    if r.ctx
        .open_blocks
        .iter()
        .any(|b| b.load == body.load && Arc::ptr_eq(&b.nodes, &body.nodes))
    {
        return Err(RenderErr::new(
            ErrorKind::Render,
            "block tag cannot be nested",
        ));
    }
    r.ctx.open_blocks.push(body.clone());
    r.ctx
        .scopes
        .push(HashMap::from([("block".to_string(), Val::Block(parent))]));
    let saved = std::mem::replace(&mut r.template, body.template.clone());
    let load = std::mem::replace(&mut r.load, body.load);
    let result = r.render_nodes(&body.nodes, out);
    r.load = load;
    r.template = saved;
    r.ctx.scopes.pop();
    r.ctx.open_blocks.pop();
    result
}

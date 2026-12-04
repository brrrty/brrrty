//! The parsed tree: html5ever's output (the same HTML5 algorithm as parse5,
//! which `@11ty/webc` uses) copied into a small owned tree.

use std::rc::Rc;

use html5ever::tendril::TendrilSink;
use html5ever::tree_builder::TreeBuilderOpts;
use html5ever::{ParseOpts, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

pub type Attr = (String, String);

#[derive(Debug)]
pub enum Node {
    Doctype(String),
    Text(String),
    /// Markup written as is: the content a host hands to a page's default slot.
    Raw(String),
    Comment(String),
    Element(Element),
}

#[derive(Debug)]
pub struct Element {
    pub tag: String,
    pub attrs: Vec<Attr>,
    pub children: Vec<Rc<Node>>,
    /// `<template>` keeps its content apart from its children, as in parse5.
    pub template: Option<Vec<Rc<Node>>>,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        attr_of(&self.attrs, name)
    }

    pub fn has_attr(&self, name: &str) -> bool {
        self.attrs.iter().any(|(n, _)| n == name)
    }
}

pub fn attr_of<'a>(attrs: &'a [Attr], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

/// Parse a whole document the way `@11ty/webc` does (`parse5.parse` with
/// scripting enabled): the result is the document's children (doctype and
/// the `<html>` element).
pub fn parse(source: &str) -> Vec<Rc<Node>> {
    let opts = ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let dom = parse_document(RcDom::default(), opts)
        .from_utf8()
        .one(source.as_bytes());
    convert_children(&dom.document)
}

fn convert_children(handle: &Handle) -> Vec<Rc<Node>> {
    handle
        .children
        .borrow()
        .iter()
        .filter_map(convert)
        .collect()
}

fn convert(handle: &Handle) -> Option<Rc<Node>> {
    Some(Rc::new(match &handle.data {
        NodeData::Doctype { name, .. } => Node::Doctype(name.to_string()),
        NodeData::Text { contents } => Node::Text(contents.borrow().to_string()),
        NodeData::Comment { contents } => Node::Comment(contents.to_string()),
        NodeData::Element {
            name,
            attrs,
            template_contents,
            ..
        } => Node::Element(Element {
            tag: name.local.to_string(),
            // parse5's tree keeps only an attribute's local name, so
            // `xlink:href` serializes as `href` in `@11ty/webc`.
            attrs: attrs
                .borrow()
                .iter()
                .map(|a| (a.name.local.to_string(), a.value.to_string()))
                .collect(),
            children: convert_children(handle),
            template: template_contents.borrow().as_ref().map(convert_children),
        }),
        NodeData::Document | NodeData::ProcessingInstruction { .. } => return None,
    }))
}

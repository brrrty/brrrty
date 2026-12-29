//! Which of its data a page's templates read, going by their text and that of what they include.
//! Asked only after a refused call changed data that pages share (`shared_writes`), so a build
//! without one never parses anything for it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use brrrty_js::Loader;

use crate::layout::{Kind, LayoutFile};
use crate::render::Engines;
use crate::scan::{TextReads, text_reads};
use crate::templates::{Compiled, Lang, Langs, has_tags, liquid_partial_names};

/// Each variable read, with the properties read from it by a plain name.
pub(crate) type Paths = Arc<BTreeSet<Vec<String>>>;

pub(crate) struct PageReads<'a> {
    langs: &'a Langs<'a>,
    /// By the address and length of the text, which outlives this.
    texts: HashMap<(Lang, usize, usize), Option<Paths>>,
    /// By the address of the first layout, which names the others.
    chains: HashMap<usize, Option<Paths>>,
    /// The partials, by the path they were loaded from.
    partials: HashMap<(Lang, String), Option<Arc<TextReads>>>,
}

impl<'a> PageReads<'a> {
    pub fn new(langs: &'a Langs<'a>) -> PageReads<'a> {
        PageReads {
            langs,
            texts: HashMap::new(),
            chains: HashMap::new(),
            partials: HashMap::new(),
        }
    }

    /// What a page's own text reads; `None` when that can't be told, as of a JavaScript template.
    pub fn page(&mut self, engines: &Engines, file: Option<&Path>, body: &'a str) -> Option<Paths> {
        match engines {
            Engines::Raw | Engines::Markdown { pre: None } => Some(Paths::default()),
            Engines::Template(lang) | Engines::Markdown { pre: Some(lang) } => {
                self.text(*lang, file, body)
            }
            Engines::Js(_)
            | Engines::MarkdownJs(_)
            | Engines::HtmlJs(_)
            | Engines::JsMarkdown(_) => None,
        }
    }

    /// The same for the layouts that wrap a page.
    pub fn layouts(&mut self, chain: &'a [Arc<LayoutFile>]) -> Option<Paths> {
        let Some(first) = chain.first() else {
            return Some(Paths::default());
        };
        let key = Arc::as_ptr(first) as usize;
        if let Some(known) = self.chains.get(&key) {
            return known.clone();
        }
        let paths = self.chain(chain);
        self.chains.insert(key, paths.clone());
        paths
    }

    fn chain(&mut self, chain: &'a [Arc<LayoutFile>]) -> Option<Paths> {
        let mut all = BTreeSet::new();
        for l in chain {
            let lang = match &l.kind {
                Kind::Raw | Kind::Markdown(None) => continue,
                Kind::Template(c) | Kind::Markdown(Some(c)) => match c {
                    Compiled::Liquid(_) => Lang::Liquid,
                    Compiled::Nunjucks(_) => Lang::Nunjucks,
                    Compiled::Webc(_) | Compiled::JsNunjucks(_) | Compiled::JsLiquid(_) => {
                        return None;
                    }
                },
                Kind::Js(_) | Kind::Unrenderable(_) => return None,
            };
            all.extend(self.text(lang, Some(&l.real), &l.body)?.iter().cloned());
        }
        Some(Arc::new(all))
    }

    fn text(&mut self, lang: Lang, file: Option<&Path>, text: &'a str) -> Option<Paths> {
        let key = (lang, text.as_ptr() as usize, text.len());
        if let Some(known) = self.texts.get(&key) {
            return known.clone();
        }
        let paths = self.with_partials(lang, file, text);
        self.texts.insert(key, paths.clone());
        paths
    }

    fn with_partials(&mut self, lang: Lang, file: Option<&Path>, text: &str) -> Option<Paths> {
        if !has_tags(lang, text) {
            return Some(Paths::default());
        }
        let own = Arc::new(text_reads(self.langs, lang, text)?);
        let mut paths = BTreeSet::new();
        let mut done = HashSet::new();
        let mut todo = vec![(file.map(Path::to_path_buf), own)];
        while let Some((from, reads)) = todo.pop() {
            paths.extend(reads.paths.iter().cloned());
            for name in &reads.partials {
                let (real, source) = self.load(lang, from.as_deref(), name)?;
                if !done.insert(real.clone()) {
                    continue;
                }
                let langs = self.langs;
                let reads = self
                    .partials
                    .entry((lang, real.clone()))
                    .or_insert_with(|| text_reads(langs, lang, &source).map(Arc::new))
                    .clone()?;
                todo.push((Some(real.into()), reads));
            }
        }
        Some(Arc::new(paths))
    }

    /// The path and text of the partial that a template at `from` calls `name`.
    fn load(&self, lang: Lang, from: Option<&Path>, name: &str) -> Option<(String, String)> {
        match lang {
            Lang::Liquid => liquid_partial_names(name)
                .iter()
                .find_map(|n| self.langs.liquid_loader.load(n).ok()),
            Lang::Nunjucks if name.starts_with("./") || name.starts_with("../") => {
                let at = from?.parent()?.join(name);
                self.langs.nunjucks_loader.load(at.to_str()?).ok()
            }
            Lang::Nunjucks => self.langs.nunjucks_loader.load(name).ok(),
            Lang::Webc => None,
        }
    }
}

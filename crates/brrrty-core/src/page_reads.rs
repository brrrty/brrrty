//! Which of its data a page's templates read, going by their text and that of what they include.
//! Asked only after a refused call changed data that pages share (`shared_writes`), so a build
//! without one never parses anything for it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use brrrty_js::Loader;

use crate::layout::{Kind, LayoutFile};
use crate::render::Engines;
use crate::scan::{Handed, Site, TextReads, text_reads};
use crate::templates::{Compiled, Lang, has_tags};

/// Each variable read, with the properties read from it by a plain name.
pub(crate) type Paths = Arc<BTreeSet<Vec<String>>>;

pub(crate) struct PageReads<'a> {
    site: Site<'a>,
    /// By the address and length of the text, which outlives this.
    texts: HashMap<(Lang, usize, usize), Option<Paths>>,
    /// By the address of the first layout, which names the others.
    chains: HashMap<usize, Option<Paths>>,
    /// What each text reads by itself, by the same.
    own: HashMap<(Lang, usize, usize), Option<Arc<TextReads>>>,
    /// The partials, by the path they were loaded from.
    partials: HashMap<(Lang, String), Option<Arc<TextReads>>>,
    /// Give what may be shown ([`TextReads::shown`]) instead of what is read.
    showing: bool,
}

impl<'a> PageReads<'a> {
    pub fn new(site: Site<'a>) -> PageReads<'a> {
        PageReads {
            site,
            own: HashMap::new(),
            texts: HashMap::new(),
            chains: HashMap::new(),
            partials: HashMap::new(),
            showing: false,
        }
    }

    /// The same, giving what a page may show of its data.
    pub fn showing(site: Site<'a>) -> PageReads<'a> {
        PageReads {
            showing: true,
            ..PageReads::new(site)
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

    /// What a page's own text, or (`chain`) its layouts, hand to calls, with what they include.
    /// Nothing from a text that doesn't tell.
    pub fn handed(
        &mut self,
        engines: &Engines,
        file: Option<&Path>,
        body: &'a str,
        chain: Option<&'a [Arc<LayoutFile>]>,
    ) -> BTreeSet<Handed> {
        let mut all = BTreeSet::new();
        let mut add = |reads: &mut Self, lang, file, text: &'a str| {
            reads.each_text(lang, file, text, &mut |r| {
                all.extend(r.handed.iter().cloned());
            });
        };
        match chain {
            Some(chain) => {
                for l in chain {
                    if let Kind::Template(c) | Kind::Markdown(Some(c)) = &l.kind {
                        let lang = match c {
                            Compiled::Liquid(_) => Lang::Liquid,
                            Compiled::Nunjucks(_) => Lang::Nunjucks,
                            Compiled::Webc(_) | Compiled::JsNunjucks(_) | Compiled::JsLiquid(_) => {
                                continue;
                            }
                        };
                        add(self, lang, Some(l.real.as_path()), &l.body);
                    }
                }
            }
            None => {
                if let Engines::Template(lang) | Engines::Markdown { pre: Some(lang) } = engines {
                    add(self, *lang, file, body);
                }
            }
        }
        all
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

    fn with_partials(&mut self, lang: Lang, file: Option<&Path>, text: &'a str) -> Option<Paths> {
        let mut paths = BTreeSet::new();
        let showing = self.showing;
        self.each_text(lang, file, text, &mut |r| {
            let of = if showing { &r.shown } else { &r.paths };
            paths.extend(of.iter().cloned());
        })
        .then(|| Arc::new(paths))
    }

    /// Give `visit` what `text` and each partial that sees its data reads; false where that can't
    /// all be told.
    fn each_text(
        &mut self,
        lang: Lang,
        file: Option<&Path>,
        text: &'a str,
        visit: &mut dyn FnMut(&TextReads),
    ) -> bool {
        if !has_tags(lang, text) {
            return true;
        }
        let site = &self.site;
        let from = file.map(|f| f.display().to_string()).unwrap_or_default();
        let own = (self.own)
            .entry((lang, text.as_ptr() as usize, text.len()))
            .or_insert_with(|| text_reads(site, lang, &from, text).map(Arc::new));
        let Some(own) = own.clone() else {
            return false;
        };
        let mut done = HashSet::new();
        let mut todo = vec![(file.map(Path::to_path_buf), own)];
        let mut told = true;
        while let Some((from, reads)) = todo.pop() {
            visit(&reads);
            for name in &reads.partials {
                let Some((real, source)) = self.load(lang, from.as_deref(), name) else {
                    told = false;
                    continue;
                };
                if !done.insert(real.clone()) {
                    continue;
                }
                let site = &self.site;
                let reads = self
                    .partials
                    .entry((lang, real.clone()))
                    .or_insert_with(|| text_reads(site, lang, &real, &source).map(Arc::new))
                    .clone();
                match reads {
                    Some(reads) => todo.push((Some(real.into()), reads)),
                    None => told = false,
                }
            }
        }
        told
    }

    /// The path and text of the partial that a template at `from` calls `name`.
    fn load(&self, lang: Lang, from: Option<&Path>, name: &str) -> Option<(String, String)> {
        match lang {
            Lang::Liquid => {
                let from = from.map(|f| f.display().to_string()).unwrap_or_default();
                self.site.langs.liquid_partial(name, &from)
            }
            Lang::Nunjucks if name.starts_with("./") || name.starts_with("../") => {
                let at = from?.parent()?.join(name);
                self.site.langs.nunjucks_loader.load(at.to_str()?).ok()
            }
            Lang::Nunjucks => self.site.langs.nunjucks_loader.load(name).ok(),
            Lang::Webc => None,
        }
    }
}

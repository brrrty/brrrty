//! 11ty 3.1.8's `EleventyI18nPlugin` (`src/Plugins/I18nPlugin.js`): the `locale_url`,
//! `locale_links` and `locale_page` filters, and the `getCollectionItem` filters that answer
//! with them (`src/Filters/GetLocaleCollectionItem.js`). `page.lang` is the plugin's own
//! computed data, which the site's Node still runs. The filters read 11ty's content map: each
//! page's URL and its template's input path.

use crate::options::first_extension;
use std::collections::HashMap;
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::functions::{CallerPage, js_caller, this_page};

use super::i18n_languages::LANGUAGES;

/// The plugin's options, as the config gave them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub default_language: String,
    /// The name of the URL filter (`filters.url`, default `locale_url`).
    pub url_filter: String,
    /// The name of the links filter (`filters.links`, default `locale_links`).
    pub links_filter: String,
    /// `strict`, `allow-fallback` or `never`.
    pub error_mode: String,
    /// Build the map the way 11ty 2.0.1 does (`getLocaleUrlsMap`): a page's language comes from
    /// its input path only, a paginated template is listed once per language, and a page is left
    /// out of its own entry.
    pub eleventy_2: bool,
}

/// `iso639.getNativeName(code)`, for a valid ISO 639-1 code.
fn native_name(code: &str) -> Option<&'static str> {
    LANGUAGES
        .binary_search_by(|(c, _)| (*c).cmp(code))
        .ok()
        .map(|i| LANGUAGES[i].1)
}

/// Whether `tag` is a well-formed BCP 47 tag (what `bcp47Normalize` needs to give a non-empty answer).
fn well_formed(tag: &str) -> bool {
    let tag = tag.to_ascii_lowercase();
    let parts: Vec<&str> = tag.split('-').collect();
    let alnum = |s: &str, lo: usize, hi: usize| {
        (lo..=hi).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    let alpha = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_alphabetic());
    let digit = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if !(2..=8).contains(&parts[0].len()) || !parts[0].bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    let mut i = 1;
    if parts[0].len() <= 3 {
        let mut ext = 0;
        while ext < 3 && i < parts.len() && alpha(parts[i], 3) {
            i += 1;
            ext += 1;
        }
    }
    if i < parts.len() && alpha(parts[i], 4) {
        i += 1;
    }
    if i < parts.len() && (alpha(parts[i], 2) || digit(parts[i], 3)) {
        i += 1;
    }
    while i < parts.len()
        && (alnum(parts[i], 5, 8)
            || (parts[i].len() == 4
                && parts[i].as_bytes()[0].is_ascii_digit()
                && alnum(parts[i], 4, 4)))
    {
        i += 1;
    }
    while i < parts.len() && parts[i].len() == 1 && parts[i] != "x" && alnum(parts[i], 1, 1) {
        i += 1;
        let start = i;
        while i < parts.len() && alnum(parts[i], 2, 8) {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    if i < parts.len() && parts[i] == "x" {
        i += 1;
        let start = i;
        while i < parts.len() && alnum(parts[i], 1, 8) {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    i == parts.len()
}

/// `Comparator.isLangCode`.
fn is_lang_code(code: &str) -> bool {
    let first = code.split('-').next().unwrap_or("");
    native_name(first).is_some() && well_formed(code)
}

/// `LangUtils.getLanguageCodeFromInputPath`.
fn lang_from_input_path(path: &str) -> Option<&str> {
    path.split('/').find(|e| is_lang_code(e))
}

/// `LangUtils.getLanguageCodeFromUrl`: `""` when the URL's first folder is not a language.
fn lang_from_url(url: &str) -> &str {
    match url.split('/').nth(1) {
        Some(s) if is_lang_code(s) => s,
        _ => "",
    }
}

/// `LangUtils.swapLanguageCodeNoCheck`: the first folder that is a language code becomes `lang`.
fn swap_no_check(s: &str, lang: &str) -> String {
    let mut found = false;
    s.split('/')
        .map(|e| {
            if !found && is_lang_code(e) {
                found = true;
                lang
            } else {
                e
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// `LangUtils.swapLanguageCode`.
fn swap(s: &str, lang: &str) -> String {
    if is_lang_code(lang) {
        swap_no_check(s, lang)
    } else {
        s.to_string()
    }
}

/// `Comparator.urlHasLangCode`.
fn url_has_lang(url: &str, code: &str) -> bool {
    is_lang_code(code) && url.split('/').any(|e| e == code)
}

#[derive(Debug, Clone)]
struct Entry {
    url: String,
    lang: String,
    label: &'static str,
}

/// The plugin's state once the content map is known.
#[derive(Debug)]
pub struct LocaleMap {
    options: Options,
    /// `urlToInputPath`'s keys.
    urls: std::collections::HashSet<String>,
    /// Every language `locale_url` can take from a page, once each: those in the pages' URLs,
    /// and the default for a page with none.
    page_langs: Vec<String>,
    /// `inputPathToUrl`: each template's pages' URLs.
    input_to_urls: HashMap<String, Vec<String>>,
    /// `localeUrlsMap`: a URL to the pages in its group (itself included).
    locale_urls: HashMap<String, Vec<Entry>>,
}

/// The build's map, set once the pages' URLs are known.
pub type Shared = Arc<std::sync::OnceLock<LocaleMap>>;

/// `removeTemplateExtension`: the first of 11ty's extensions (then the config's) the path ends in.
fn remove_extension<'a>(path: &'a str, custom: &[String]) -> &'a str {
    let custom = custom.iter().map(String::as_str);
    // The whole path as an extension leaves nothing.
    match first_extension(&format!("_.{path}"), custom) {
        Some(ext) if ext == path => "",
        Some(ext) => &path[..path.len() - ext.len() - 1],
        None => path,
    }
}

impl LocaleMap {
    /// `pages` is every page in 11ty's order: its URL (`false` printed as JavaScript does) and
    /// its template's input path; `templates` is each template's input path (a template with no
    /// pages has an empty entry); `custom` the config's `addExtension` extensions.
    pub fn new(
        options: Options,
        templates: &[String],
        pages: &[(String, String)],
        custom: &[String],
    ) -> LocaleMap {
        let mut input_to_urls: HashMap<String, Vec<String>> = HashMap::new();
        for t in templates {
            input_to_urls.entry(t.clone()).or_default();
        }
        for (url, input) in pages {
            input_to_urls
                .entry(input.clone())
                .or_default()
                .push(url.clone());
        }
        // `getLocaleUrlsMap`; every page's group number is 0 (11ty never sets another).
        // `urlToInputPath` is a JavaScript object keyed by URL, so pages sharing a URL (every
        // `permalink: false` one is "false") are one key: where the first put it, with the
        // last one's template.
        let kept: indexmap::IndexMap<&str, &str> = pages
            .iter()
            .map(|(url, input)| (url.as_str(), input.as_str()))
            .collect();
        let mut groups: Vec<(String, Vec<Entry>)> = Vec::new();
        // 2.0.1 lists a template once per language: its first page.
        let mut listed: std::collections::HashSet<(&str, String)> =
            std::collections::HashSet::new();
        for (url, input) in kept {
            let stem = remove_extension(input, custom);
            let key = format!("{}_group:0", swap_no_check(stem, "__11ty_i18n"));
            let from_path = lang_from_input_path(input).filter(|l| !l.is_empty());
            let lang = if options.eleventy_2 {
                from_path.unwrap_or("").to_string()
            } else {
                from_path
                    .or_else(|| Some(lang_from_url(url)).filter(|l| !l.is_empty()))
                    .unwrap_or(&options.default_language)
                    .to_string()
            };
            if options.eleventy_2 && !listed.insert((input, lang.clone())) {
                continue;
            }
            let label = native_name(lang.split('-').next().unwrap_or("")).unwrap_or("");
            let entry = Entry {
                url: url.to_string(),
                lang,
                label,
            };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => v.push(entry),
                None => groups.push((key, vec![entry])),
            }
        }
        let mut locale_urls: HashMap<String, Vec<Entry>> = HashMap::new();
        for (_, group) in &mut groups {
            group.sort_by(|a, b| a.lang.encode_utf16().cmp(b.lang.encode_utf16()));
        }
        for (_, group) in &groups {
            for e in group {
                locale_urls.entry(e.url.clone()).or_insert_with(|| {
                    if options.eleventy_2 {
                        group.iter().filter(|o| o.url != e.url).cloned().collect()
                    } else {
                        group.clone()
                    }
                });
            }
        }
        let page_langs: std::collections::BTreeSet<&str> = pages
            .iter()
            .map(|(url, _)| lang_from_url(url))
            .filter(|l| !l.is_empty())
            .chain([options.default_language.as_str()])
            .collect();
        LocaleMap {
            page_langs: page_langs.into_iter().map(String::from).collect(),
            options,
            urls: pages.iter().map(|(u, _)| u.clone()).collect(),
            input_to_urls,
            locale_urls,
        }
    }

    fn has_url(&self, url: &str) -> bool {
        self.urls.contains(url) || (!url.ends_with('/') && self.urls.contains(&format!("{url}/")))
    }

    /// The `locale_url` filter. `page_url` is the page being rendered's.
    pub fn locale_url(
        &self,
        url: &str,
        lang_override: Option<&str>,
        page_url: &str,
    ) -> Result<String, String> {
        let lang = lang_override
            .filter(|l| !l.is_empty())
            .or(Some(lang_from_url(page_url)).filter(|l| !l.is_empty()))
            .unwrap_or(&self.options.default_language);
        let slashed = format!("{url}/");
        let found = self.locale_urls.get(url).or_else(|| {
            (!url.ends_with('/'))
                .then(|| self.locale_urls.get(&slashed))
                .flatten()
        });
        if let Some(list) = found {
            for e in list {
                if url_has_lang(&e.url, lang) {
                    return Ok(e.url.clone());
                }
            }
        }
        let prepended = format!("/{lang}{url}");
        if self.locale_urls.contains_key(&prepended)
            || (!prepended.ends_with('/')
                && self.locale_urls.contains_key(&format!("{prepended}/")))
        {
            return Ok(prepended);
        }
        let name = &self.options.url_filter;
        let mode = &self.options.error_mode;
        if self.has_url(url) {
            if mode == "strict" {
                return Err(format!(
                    "Localized file for URL {prepended} was not found in your project. A non-localized version does exist\u{2014}are you sure you meant to use the `{name}` filter for this? You can bypass this error using the `errorMode` option in the I18N plugin (current value: \"{mode}\")."
                ));
            }
        } else if mode == "allow-fallback" {
            return Err(format!(
                "Localized file for URL {prepended} was not found in your project! You will need to add it if you want to link to it using the `{name}` filter. You can bypass this error using the `errorMode` option in the I18N plugin (current value: \"{mode}\")."
            ));
        }
        Ok(url.to_string())
    }

    /// `locale_url` for a caller whose page Brrrty can't tell: the answer when every language a
    /// page can be in gives the same one, else `None`.
    fn locale_url_of_any_page(&self, url: &str) -> Option<String> {
        let mut answers = self
            .page_langs
            .iter()
            .map(|lang| self.locale_url(url, Some(lang), ""));
        let first = answers.next()?.ok()?;
        answers.all(|a| a.as_ref() == Ok(&first)).then_some(first)
    }

    /// `locale_url` given `false`, the `url` of a `permalink: false` page. 11ty's maps have a
    /// "false" key then, so it finds that before it would call `endsWith` on the value, and
    /// gives `false` back, or the URL of that page's translation. `None`: there is no such key,
    /// and 11ty throws.
    fn locale_url_of_false(
        &self,
        lang_override: Option<&str>,
        page_url: &str,
    ) -> Option<Result<Value, String>> {
        self.locale_urls.contains_key("false").then(|| {
            self.locale_url("false", lang_override, page_url).map(|u| {
                if u == "false" {
                    Value::Bool(false)
                } else {
                    Value::String(u.into())
                }
            })
        })
    }

    /// `localeUrlsMap[url]` for any value: JavaScript makes a property key of it, so the `url`
    /// of a `permalink: false` page (`false`) finds the "false" key.
    fn group(&self, url: &Value) -> &[Entry] {
        self.locale_urls
            .get(&url.to_js_string())
            .map_or(&[], Vec::as_slice)
    }

    /// The `locale_links` filter: the entries in the group of `url` whose URL it isn't.
    pub fn locale_links(&self, url: &Value) -> Value {
        // 11ty compares with `!==`: the string "false" of an entry isn't the value `false`.
        let same = |e: &Entry| matches!(url, Value::String(u) if **u == *e.url);
        Value::Array(Arc::new(
            self.group(url)
                .iter()
                .filter(|e| !same(e))
                .map(|e| {
                    let mut o = indexmap::IndexMap::new();
                    o.insert("url".to_string(), Value::String(e.url.as_str().into()));
                    if !e.lang.is_empty() {
                        o.insert("lang".to_string(), Value::String(e.lang.as_str().into()));
                        o.insert("label".to_string(), Value::String(e.label.into()));
                    }
                    Value::Object(Arc::new(o))
                })
                .collect(),
        ))
    }

    /// The `locale_page` filter: a `page`-like object for `page` in `lang` (the default
    /// language when empty), or `page` itself when there is no such page.
    pub fn locale_page(&self, page: &Value, lang: Option<&str>) -> Value {
        let lang = lang
            .filter(|l| !l.is_empty())
            .unwrap_or(&self.options.default_language);
        let text = |k: &str| match page.get(k) {
            Value::String(s) => Some(s.to_string()),
            _ => None,
        };
        let url = self
            .group(&page.get("url"))
            .iter()
            .rev()
            .find(|e| e.lang == lang)
            .map(|e| e.url.clone());
        let input_path = text("inputPath").map(|p| swap(&p, lang));
        let has_pages = input_path
            .as_ref()
            .and_then(|p| self.input_to_urls.get(p))
            .is_some_and(|u| !u.is_empty());
        let (Some(url), Some(input_path), true) = (url, input_path, has_pages) else {
            return page.clone();
        };
        let mut o = indexmap::IndexMap::new();
        o.insert("url".to_string(), Value::String(url.into()));
        o.insert("inputPath".to_string(), Value::String(input_path.into()));
        if let Some(stem) = text("filePathStem") {
            o.insert(
                "filePathStem".to_string(),
                Value::String(swap(&stem, lang).into()),
            );
        }
        o.insert("__locale_page_resolved".to_string(), Value::Bool(true));
        Value::Object(Arc::new(o))
    }
}

/// The text of an argument 11ty takes with `||`: `None` for every value JavaScript calls
/// falsy, `0` and `NaN` included.
fn truthy_text(v: Option<&Value>) -> Option<String> {
    v.filter(|v| v.js_truthy()).map(Value::to_js_string)
}

/// `this.page?.url`.
fn page_url() -> Result<Value, String> {
    Ok(this_page()?.get("url"))
}

type Map = Arc<std::sync::OnceLock<LocaleMap>>;

fn map_of(map: &Map) -> Result<&LocaleMap, String> {
    map.get()
        .ok_or_else(|| "Internal error: contentMap not available for the i18n plugin.".to_string())
}

fn url_input(input: &Value) -> Result<String, String> {
    match input {
        Value::Undefined | Value::Null => Err(format!(
            "Cannot read properties of {} (reading 'endsWith')",
            input.to_js_string()
        )),
        Value::String(s) => Ok(s.to_string()),
        other => Err(format!(
            "{}.endsWith is not a function",
            other.to_js_string()
        )),
    }
}

/// The URL filter (`locale_url`).
pub fn url_filter(map: Map) -> brrrty_liquid::ArgsFilterFn {
    Arc::new(move |input, args, _ctx| {
        let map = map_of(&map)?;
        let over = truthy_text(args.first());
        let here = match over {
            Some(_) => String::new(),
            // In a JavaScript layout 11ty's `this.page` is whichever page renders it first: a
            // URL that is the same from every page doesn't need it.
            None => match page_url() {
                // A `url` that isn't a string has no language, as `false || ""` has none.
                Ok(Value::String(here)) => here.to_string(),
                Ok(_) => String::new(),
                Err(why) => {
                    // A detached call throws in 11ty: only an unknown page is answered.
                    if let Value::String(url) = input
                        && matches!(js_caller(), Some(CallerPage::Unknown(_)))
                        && let Some(found) = map.locale_url_of_any_page(url)
                    {
                        return Ok(Value::String(found.into()));
                    }
                    return Err(why);
                }
            },
        };
        if let Value::Bool(false) = input
            && let Some(found) = map.locale_url_of_false(over.as_deref(), &here)
        {
            return found;
        }
        let url = url_input(input)?;
        map.locale_url(&url, over.as_deref(), &here)
            .map(|u| Value::String(u.into()))
    })
}

/// The links filter (`locale_links`).
pub fn links_filter(map: Map) -> brrrty_liquid::ArgsFilterFn {
    Arc::new(move |input, _args, _ctx| {
        let map = map_of(&map)?;
        let url = if input.js_truthy() {
            input.clone()
        } else {
            page_url()?
        };
        Ok(map.locale_links(&url))
    })
}

/// The `locale_page` filter: `page` (default: the page rendering) in a language.
pub fn page_filter(map: Map) -> brrrty_liquid::ArgsFilterFn {
    Arc::new(move |input, args, _ctx| {
        let map = map_of(&map)?;
        let page = match input {
            p @ Value::Object(_) => p.clone(),
            _ => this_page()?,
        };
        if !matches!(page, Value::Object(_)) {
            return Err("Cannot read properties of undefined (reading 'url')".to_string());
        }
        let lang = truthy_text(args.first());
        Ok(map.locale_page(&page, lang.as_deref()))
    })
}

/// 11ty's `getCollectionItem`, `getPreviousCollectionItem` and `getNextCollectionItem` with the
/// plugin on (`GetLocaleCollectionItem.js`): `modifier` is 0, -1 or 1.
pub fn collection_item_filter(map: Map, modifier: i64) -> brrrty_liquid::ArgsFilterFn {
    Arc::new(move |input, args, _ctx| {
        let map = map_of(&map)?;
        let override_page = match args.first() {
            Some(p @ Value::Object(_)) => Some(p.clone()),
            _ => None,
        };
        let here = this_page()?;
        let lang = match truthy_text(args.get(1)) {
            Some(l) => l,
            None => match truthy_text(Some(&here.get("lang"))) {
                Some(l) => l,
                None => {
                    let page = override_page.unwrap_or(here);
                    return Ok(super::collection_item::get(input, &page, modifier));
                }
            },
        };
        // The current page (or the one given) in the default language, its neighbour there,
        // then that neighbour in this page's language.
        let root = map.locale_page(override_page.as_ref().unwrap_or(&here), None);
        let neighbour = super::collection_item::get(input, &root, modifier);
        if matches!(neighbour, Value::Undefined) {
            return Ok(Value::Undefined);
        }
        // Noted where the item lacks its `data`.
        let data = super::rss::feed::member(&neighbour, "data");
        let local = map.locale_page(&data.get("page"), Some(&lang));
        let Value::Object(o) = &local else {
            return Ok(neighbour);
        };
        if !o.contains_key("__locale_page_resolved") {
            return Ok(neighbour);
        }
        // The string "false" is the other language's `permalink: false` page. No item's `url`
        // is that string, and the result has no `outputPath`, so 11ty finds nothing.
        if matches!(local.get("url"), Value::String(u) if &*u == "false") {
            return Ok(Value::Undefined);
        }
        // 11ty looks the page up in `collections.all`; Brrrty has the collection it was given.
        match super::collection_item::get(input, &local, 0) {
            Value::Undefined => Err(format!(
                "finds the page {} of the other language only in `collections.all`, which Brrrty can't read here yet; pass a collection that has it",
                local.get("url").to_js_string()
            )),
            found => Ok(found),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(mode: &str) -> Options {
        Options {
            default_language: "en".into(),
            url_filter: "locale_url".into(),
            links_filter: "locale_links".into(),
            error_mode: mode.into(),
            eleventy_2: false,
        }
    }

    fn map(mode: &str) -> LocaleMap {
        let pages: Vec<(String, String)> = [
            ("/en/", "./src/en/index.njk"),
            ("/es/", "./src/es/index.njk"),
            ("/en-us/", "./src/en-us/index.njk"),
            ("/en/about/", "./src/en/about.njk"),
            ("/plain/", "./src/plain.njk"),
        ]
        .iter()
        .map(|(u, i)| (u.to_string(), i.to_string()))
        .collect();
        let templates: Vec<String> = pages.iter().map(|(_, i)| i.clone()).collect();
        LocaleMap::new(options(mode), &templates, &pages, &[])
    }

    fn map_2x(pages: &[(&str, &str)]) -> LocaleMap {
        let pages: Vec<(String, String)> = pages
            .iter()
            .map(|(u, i)| (u.to_string(), i.to_string()))
            .collect();
        let templates: Vec<String> = pages.iter().map(|(_, i)| i.clone()).collect();
        let mut o = options("allow-fallback");
        o.eleventy_2 = true;
        LocaleMap::new(o, &templates, &pages, &[])
    }

    #[test]
    fn a_big_site_has_a_handful_of_page_langs() {
        let pages: Vec<(String, String)> = (0..2000)
            .map(|i| {
                let lang = ["en", "es"][i % 2];
                (format!("/{lang}/{i}/"), format!("./src/{lang}/{i}.md"))
            })
            .chain([("/plain/".to_string(), "./src/plain.md".to_string())])
            .collect();
        let templates: Vec<String> = pages.iter().map(|(_, i)| i.clone()).collect();
        let mut o = options("never");
        o.default_language = "fr".into();
        let m = LocaleMap::new(o, &templates, &pages, &[]);
        // The default is there for the page with no language.
        assert_eq!(m.page_langs, ["en", "es", "fr"]);
        assert_eq!(m.locale_url_of_any_page("/x/"), Some("/x/".to_string()));
        assert_eq!(m.locale_url_of_any_page("/1/"), None);
    }

    #[test]
    fn eleventy_2_leaves_a_page_out_of_its_own_entry_and_has_no_lang_fallback() {
        let m = map_2x(&[
            ("/en/", "./src/en/index.njk"),
            ("/fr/", "./src/fr/index.njk"),
            ("/plain/", "./src/plain.njk"),
            ("/en/p1/", "./src/en/p.njk"),
            ("/en/p2/", "./src/en/p.njk"),
            ("/fr/p1/", "./src/fr/p.njk"),
        ]);
        let urls = |u: &str| -> Vec<String> {
            m.locale_urls
                .get(u)
                .map(|l| l.iter().map(|e| e.url.clone()).collect())
                .unwrap_or_default()
        };
        assert_eq!(urls("/en/"), ["/fr/"]);
        assert_eq!(urls("/fr/"), ["/en/"]);
        // no language folder: no entry of its own, and the links hold no `lang`
        assert!(urls("/plain/").is_empty());
        // a paginated template is listed once per language (its first page)
        assert_eq!(urls("/en/p1/"), ["/fr/p1/"]);
        assert_eq!(urls("/fr/p1/"), ["/en/p1/"]);
        assert!(!m.locale_urls.contains_key("/en/p2/"));
    }

    #[test]
    fn permalink_false_pages_share_one_key_and_the_last_wins() {
        // 11ty's `urlToInputPath` is keyed by URL, so every `permalink: false`
        // page is the one key "false", and only the last one stays.
        let pages: Vec<(String, String)> = [
            ("false", "./src/en/p.njk"),
            ("false", "./src/es/p.njk"),
            ("/fr/p/", "./src/fr/p.njk"),
        ]
        .iter()
        .map(|(u, i)| (u.to_string(), i.to_string()))
        .collect();
        let templates: Vec<String> = pages.iter().map(|(_, i)| i.clone()).collect();
        let m = LocaleMap::new(options("strict"), &templates, &pages, &[]);
        let Value::Array(links) = m.locale_links(&Value::String("/fr/p/".into())) else {
            panic!("not an array")
        };
        assert_eq!(links.len(), 1, "{links:?}");
    }

    #[test]
    fn language_codes_are_iso_639_1_with_a_well_formed_tag() {
        for ok in ["en", "es", "en-US", "en-us", "zh-Hant-TW", "it", "no"] {
            assert!(is_lang_code(ok), "{ok}");
        }
        for bad in ["", "index", "src", "en_US", "xx", "en-", "en--us", "EN"] {
            assert!(!is_lang_code(bad), "{bad}");
        }
    }

    #[test]
    fn labels_are_native_names_sorted_by_code() {
        let m = map("strict");
        let links = m.locale_links(&Value::String("/en/".into()));
        let Value::Array(a) = links else { panic!() };
        let langs: Vec<_> = a.iter().map(|e| e.get("lang").to_js_string()).collect();
        assert_eq!(langs, ["en-us", "es"]);
        assert_eq!(a[1].get("label").to_js_string(), "Español");
        // A page in no language group has no other pages.
        let Value::Array(none) = m.locale_links(&Value::String("/plain/".into())) else {
            panic!()
        };
        assert!(none.is_empty());
    }

    #[test]
    fn locale_url_finds_the_page_in_the_language() {
        let m = map("strict");
        assert_eq!(m.locale_url("/", Some("es"), "/en/").unwrap(), "/es/");
        assert_eq!(m.locale_url("/", None, "/es/").unwrap(), "/es/");
        assert_eq!(m.locale_url("/", None, "/plain/").unwrap(), "/en/");
        assert_eq!(
            m.locale_url("/en/", Some("en-us"), "/en/").unwrap(),
            "/en-us/"
        );
        // The prepended form answers without a trailing slash when it was found with one.
        assert_eq!(m.locale_url("/about", None, "/en/").unwrap(), "/en/about");
    }

    #[test]
    fn a_page_in_no_language_errors_in_strict_mode_only() {
        let strict = map("strict")
            .locale_url("/plain/", None, "/en/")
            .unwrap_err();
        assert!(
            strict.starts_with("Localized file for URL /en/plain/ was not found"),
            "{strict}"
        );
        assert_eq!(
            map("never").locale_url("/plain/", None, "/en/").unwrap(),
            "/plain/"
        );
        assert_eq!(
            map("allow-fallback")
                .locale_url("/plain/", None, "/en/")
                .unwrap(),
            "/plain/"
        );
        let missing = map("allow-fallback")
            .locale_url("/nope/", None, "/en/")
            .unwrap_err();
        assert!(
            missing.contains("was not found in your project!"),
            "{missing}"
        );
        assert_eq!(
            map("strict").locale_url("/nope/", None, "/en/").unwrap(),
            "/nope/"
        );
    }
}

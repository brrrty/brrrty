//! 11ty 3.1.8's `getCollectionItem`, `getPreviousCollectionItem`,
//! `getNextCollectionItem` and `getCollectionItemIndex` filters
//! (`src/Filters/GetCollectionItem.js`, `GetCollectionItemIndex.js`), which
//! `defaultConfig.js` adds to every template language. The page defaults to
//! the one being rendered on this thread.

use brrrty_js::Value;

/// The items of a collection that is an array, with or without other properties.
fn items_of(collection: &Value) -> Option<&[Value]> {
    match collection {
        Value::Array(items) => Some(items),
        Value::Refused(r) => r.list().map(|l| l.as_slice()),
        // value-wildcard-ok: nothing else is a list.
        _ => None,
    }
}

/// The current page is the item whose `inputPath` is the page's, and whose
/// `outputPath` or `url` is too (so paginated pages, which share an
/// `inputPath`, are told apart).
fn index_of(collection: &Value, page: &Value) -> Option<usize> {
    items_of(collection)?.iter().position(|item| {
        item.get("inputPath") == page.get("inputPath")
            && (item.get("outputPath") == page.get("outputPath")
                || item.get("url") == page.get("url"))
    })
}

/// The page a call is about: the filter's first argument if it is truthy,
/// else `this.page` (an error where 11ty can't read it either).
fn page_of(args: &[Value]) -> Result<Value, String> {
    match args.first() {
        Some(p @ Value::Object(_)) => Ok(p.clone()),
        _ => brrrty_js::functions::this_page(),
    }
}

/// 11ty's `getCollectionItem(collection, page, modifier)`: the item `modifier` places from `page`'s.
pub fn get(collection: &Value, page: &Value, modifier: i64) -> Value {
    let Some(items) = items_of(collection) else {
        return Value::Undefined;
    };
    index_of(collection, page)
        .and_then(|i| usize::try_from(i as i64 + modifier).ok())
        .and_then(|i| items.get(i).cloned())
        .unwrap_or(Value::Undefined)
}

/// A filter returning the item `modifier` places from the current page's.
pub fn item(modifier: i64) -> brrrty_liquid::ArgsFilterFn {
    std::sync::Arc::new(move |input, args, _ctx| {
        let page = page_of(args)?;
        let Some(items) = items_of(input) else {
            return Ok(Value::Undefined);
        };
        Ok(index_of(input, &page)
            .and_then(|i| usize::try_from(i as i64 + modifier).ok())
            .and_then(|i| items.get(i).cloned())
            .unwrap_or(Value::Undefined))
    })
}

/// `getCollectionItemIndex`.
pub fn index() -> brrrty_liquid::ArgsFilterFn {
    std::sync::Arc::new(|input, args, _ctx| {
        Ok(index_of(input, &page_of(args)?)
            .map(|i| Value::Number(i as f64))
            .unwrap_or(Value::Undefined))
    })
}

/// The four filters by name.
pub fn filters() -> Vec<(&'static str, brrrty_liquid::ArgsFilterFn)> {
    vec![
        ("getCollectionItemIndex", index()),
        ("getCollectionItem", item(0)),
        ("getPreviousCollectionItem", item(-1)),
        ("getNextCollectionItem", item(1)),
    ]
}

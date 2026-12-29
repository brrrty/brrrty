//! 11ty's `renderTransforms` filter (`defaultConfig.js`): runs the site's transforms on a string
//! the way they run on a written page. It is there for every template of every language, so a
//! site's own feed template can call it on each entry, as the RSS plugin's feeds do.
//!
//! The transforms borrow the build while it renders pages, so the filter reaches them through
//! a [`Hook`] the build opens for that long (see [`crate::plugins::render`], which does the
//! same for the render plugin's tags).

use std::sync::{Arc, RwLock};

use brrrty_js::Value;

/// `(html, the page, the base URL as given)`, as the build runs a feed entry's transforms.
pub(crate) type Run<'a> = dyn Fn(&str, &Value, &Value) -> Result<String, String> + Sync + 'a;

struct Raw(*const Run<'static>);

// SAFETY: the pointee is `Sync`, and the pointer is only used under the lock that `Guard` takes
// before the pointee goes away.
unsafe impl Send for Raw {}
unsafe impl Sync for Raw {}

/// The build's transforms runner, once it has one.
#[derive(Clone, Default)]
pub struct Hook(Arc<RwLock<Option<Raw>>>);

/// Closes a [`Hook`] when dropped.
pub(crate) struct Guard(Hook);

impl Drop for Guard {
    fn drop(&mut self) {
        let mut slot = self.0.0.write().unwrap_or_else(|e| e.into_inner());
        *slot = None;
    }
}

impl Hook {
    /// Opens the hook on `run` until the guard drops. `run` must outlive the guard.
    pub(crate) fn open(&self, run: &Run<'_>) -> Guard {
        // SAFETY: only the lifetime is erased. The guard clears the pointer, waiting for any
        // call that holds it, before `run` can end (the caller keeps the guard in a scope
        // inside `run`'s).
        let ptr: *const Run<'_> = run;
        let ptr: *const Run<'static> = unsafe { std::mem::transmute(ptr) };
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = Some(Raw(ptr));
        Guard(self.clone())
    }

    fn call(&self, html: &str, page: &Value, base: &Value) -> Result<String, String> {
        let slot = self.0.read().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            // SAFETY: see `open`; the read lock is held for the call.
            Some(Raw(p)) => (unsafe { &**p })(html, page, base),
            None => {
                Err("Brrrty can't run `renderTransforms` here: no page is being built".to_string())
            }
        }
    }
}

/// The filter: `content | renderTransforms(page, base)`. `page` is the template's own `page`
/// when left out. The HTML `<base>` plugin falls back to its own base when `base` is left out.
pub fn filter(hook: Hook) -> brrrty_liquid::ArgsFilterFn {
    Arc::new(move |input, args, ctx| {
        // 11ty gives its transforms the value as it is; the ones here take text.
        let what = match input {
            Value::String(_) => None,
            Value::Undefined => Some("undefined"),
            Value::Null => Some("null"),
            Value::Bool(_) => Some("a boolean"),
            Value::Number(_) => Some("a number"),
            Value::Function(_) => Some("a function"),
            Value::Array(_)
            | Value::Object(_)
            | Value::Date(_)
            | Value::Map(_)
            | Value::Url(_)
            | Value::Printable(_)
            | Value::Refused(_) => Some("an object"),
        };
        if let Some(what) = what {
            return Err(format!(
                "`renderTransforms` was given {what}, not text: 11ty hands that to the site's transforms as it is, which Brrrty can't do yet"
            ));
        }
        let html = input.to_js_string();
        let page = match args.first() {
            Some(p) if p.js_truthy() => p.clone(),
            // Called from JavaScript without a page to pass: 11ty reads `this.page`.
            _ if brrrty_js::functions::js_caller().is_some() => brrrty_js::functions::this_page()?,
            _ => ctx.page.clone().unwrap_or(Value::Undefined),
        };
        let base = args.get(1).unwrap_or(&Value::Undefined);
        hook.call(&html, &page, base)
            .map(|s| Value::String(s.into()))
    })
}

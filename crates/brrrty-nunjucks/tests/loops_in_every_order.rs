//! A page that is rendered in every order of a list mostly loops over the same menu each time. Such
//! a loop runs once, and the renders that are compared with that one take what it wrote. They must
//! give what they would give by themselves.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use brrrty_js::Value;
use brrrty_js::traps::{Shared, TryGuard, Trying};
use brrrty_nunjucks::{Engine, EngineOptions, LoadError, Loader, Rendered};
use indexmap::IndexMap;

struct Files;

impl Loader for Files {
    fn load(&self, name: &str) -> Result<(String, String), LoadError> {
        let text = match name {
            "part.njk" => "<{{ n }}{{ at }}>",
            "loop.njk" => "{% for p in menu %}{{ p.url | seen }}{{ n }}{% endfor %}",
            _ => return Err(LoadError::default()),
        };
        Ok((name.to_string(), text.to_string()))
    }
}

/// An engine whose filter `seen` counts its calls.
fn engine() -> (Engine, Arc<AtomicUsize>) {
    let mut engine = Engine::new(EngineOptions::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    engine.register_js_filter(
        "seen",
        Arc::new(move |input, _, env| {
            count.fetch_add(1, Ordering::SeqCst);
            let url = env.page.as_ref().map_or(Value::Undefined, |p| p.get("url"));
            Ok(Value::String(
                format!("{}@{}", input.to_js_string(), url.to_js_string()).into(),
            ))
        }),
    );
    (engine, calls)
}

fn object(entries: Vec<(&str, Value)>) -> Value {
    let entries = entries.into_iter().map(|(k, v)| (k.to_string(), v));
    Value::Object(Arc::new(entries.collect::<IndexMap<_, _>>()))
}

fn list(items: Vec<Value>) -> Value {
    Value::Array(Arc::new(items))
}

fn text(s: &str) -> Value {
    Value::String(s.into())
}

fn page(url: &str, children: &[&str]) -> Value {
    let children = children.iter().map(|c| page(c, &[])).collect();
    object(vec![("url", text(url)), ("children", list(children))])
}

/// The `page` of the data. The renders of one page share it.
static HERE: LazyLock<Value> = LazyLock::new(|| object(vec![("url", text("/here/"))]));

/// A page's data in one order: `menu` is the same in all, `pages` isn't.
fn data(menu: &Value, pages: &[&str], more: Vec<(&str, Value)>) -> Value {
    let mut all = vec![
        ("menu", menu.clone()),
        ("n", Value::Number(1.0)),
        ("pages", list(pages.iter().map(|p| page(p, &[])).collect())),
        ("page", HERE.clone()),
    ];
    all.extend(more);
    object(all)
}

fn render(engine: &Engine, template: &brrrty_nunjucks::Compiled, data: &Value) -> Rendered {
    engine
        .render_tracked(template, data, &Files)
        .unwrap_or_else(|e| panic!("{e}"))
}

/// Render `body` with `first`, the render that is kept, and with `second`, compared with it. Gives
/// the second render, and how often it called `seen`.
fn tried(body: &str, first: &Value, second: &Value) -> (Rendered, usize) {
    let (engine, calls) = engine();
    let template = engine.compile("t.njk", body).unwrap();
    let shared = Arc::new(Mutex::new(Shared::default()));
    let enter = |how| TryGuard::enter(Arc::new(BTreeSet::new()), how, shared.clone());
    let kept = enter(Trying::Kept);
    render(&engine, &template, first);
    drop(kept);
    let before = calls.load(Ordering::SeqCst);
    let _compared = enter(Trying::Follows);
    let second = render(&engine, &template, second);
    (second, calls.load(Ordering::SeqCst) - before)
}

/// The same by itself.
fn alone(body: &str, data: &Value) -> Rendered {
    let (engine, _) = engine();
    let template = engine.compile("t.njk", body).unwrap();
    render(&engine, &template, data)
}

const MENU: &str = "{% for p in menu %}{% set at = loop.index0 %}<{{ p.url | seen }} {{ at }}{{ n }}{% for c in p.children %}{% set id = 'm' ~ at ~ loop.index %}[{{ id }}{{ c.url | seen }}{% if c.url == page.url %}!{% endif %}{{ c.nothing }}{{ nowhere }}]{% endfor %}>{% endfor %}";

fn menu() -> Value {
    list(vec![page("/a/", &["/a/1/", "/here/"]), page("/b/", &[])])
}

#[test]
fn a_loop_over_the_same_menu_runs_once() {
    let menu = menu();
    let (first, second) = (
        data(&menu, &["/x/", "/y/"], vec![]),
        data(&menu, &["/y/", "/x/"], vec![]),
    );
    for body in [
        MENU.to_string(),
        format!("{{% for p in pages %}}{{{{ p.url }}}}{{% endfor %}}{MENU}"),
        "{% include 'loop.njk' %}".to_string(),
    ] {
        let (tried, calls) = tried(&body, &first, &second);
        assert_eq!(tried, alone(&body, &second), "{body}");
        assert_eq!(calls, 0, "{body}");
    }
}

/// Whatever a loop does, a render that is compared gives what it gives by itself.
#[test]
fn a_loop_that_would_write_something_else_runs_again() {
    let same = menu();
    let made_again = menu();
    let other = list(vec![page("/b/", &[]), page("/a/", &["/here/", "/a/1/"])]);
    let bodies = [
        MENU,
        // What it reads of the variables around it.
        "{% set v = pages[0].url %}{% for p in menu %}{{ v }}{{ p.url | seen }}{% endfor %}",
        "{% for q in pages %}{% for p in menu %}{{ q.url }}{{ p.url }}{% endfor %}{% endfor %}",
        "{% for q in pages %}{% for p in menu %}{{ loop.index }}{{ p.url }}{% endfor %}{{ loop.index }}{% endfor %}",
        "{% set list = [pages[0].url] %}{% for p in menu %}{{ list[0] }}{% endfor %}",
        "{% set o = {a: pages[0].url} %}{% for p in menu %}{{ o.a }}{% endfor %}",
        "{% set v = pages[0].url | safe %}{% for p in menu %}{{ v }}{% endfor %}",
        "{% for p in menu %}{{ pages[loop.index0].url }}{% endfor %}",
        "{% for p in menu %}{% for q in pages %}{{ q.url }}{% endfor %}{% endfor %}",
        "{% for p in menu %}{% if late %}{{ p.url }}{% endif %}{{ late }}{% endfor %}",
        // What it sets around it.
        "{% set v = 0 %}{% for p in menu %}{% set v = p.url %}{% endfor %}{{ v }}",
        "{% set v = 0 %}{% for p in menu %}{% if pages[0].url == '/x/' %}{% set v = p.url %}{% endif %}{% endfor %}{{ v }}",
        "{% set v = [] %}{% for p in menu %}{% set _ = v.push(p.url) %}{% endfor %}{{ v }}",
        "{% for p in menu %}{% set v = p.url %}{% endfor %}{{ v }}{% for p in pages %}{{ v }}{% set v = p.url %}{{ v }}{% endfor %}",
        "{% set c = cycler('a', 'b', 'c') %}{% for p in menu %}{{ c.next() }}{% endfor %}{{ c.next() }}",
        "{% set j = joiner() %}{% for p in menu %}{{ j() }}{{ p.url }}{% endfor %}{{ j() }}",
        // A variable an earlier run of the loop left.
        "{% for q in pages %}{% for p in menu %}{% if q.url == '/x/' %}{% set v = p.url %}{% endif %}{{ v }}{% endfor %};{% endfor %}",
        "{% for q in [1, 2] %}{% for p in menu %}{{ v }}{% set v = p.url %}{% endfor %};{% endfor %}",
        // Other templates, macros and `else`.
        "{% set at = pages[0].url %}{% for p in menu %}{% include 'part.njk' %}{% endfor %}",
        "{% macro m(x) %}{{ x }}{{ pages[0].url }}{% endmacro %}{% for p in menu %}{{ m(p.url) }}{% endfor %}",
        "{% macro m(x) %}{% for p in menu %}{{ x }}{{ p.url | seen }}{% endfor %}{% endmacro %}{{ m(pages[0].url) }}{{ m(1) }}",
        "{% for p in menu %}{% macro m(x) %}{{ x }}{% endmacro %}{{ m(pages[0].url) }}{% endfor %}",
        "{% for p in none %}{% else %}{{ pages[0].url }}{% endfor %}",
        "{% for p in menu %}{% set v %}{{ pages[0].url }}{% endset %}{{ v }}{% endfor %}",
        "{% for k, v in menu[0] %}{{ k }}{{ v }}{{ pages[0].url }}{% endfor %}",
        "{% for p in menu %}{% switch pages[0].url %}{% case '/x/' %}x{% default %}y{% endswitch %}{% endfor %}",
        "{% block b %}{% for p in menu %}{{ p.url | seen }}{{ n }}{% endfor %}{% endblock %}",
    ];
    let first = data(&same, &["/x/", "/y/"], vec![]);
    let seconds = [
        data(&same, &["/x/", "/y/"], vec![]),
        data(&same, &["/y/", "/x/"], vec![]),
        data(&made_again, &["/y/", "/x/"], vec![]),
        data(&other, &["/x/", "/y/"], vec![]),
        data(&same, &["/y/", "/x/"], vec![("n", Value::Number(2.0))]),
        data(&same, &["/x/", "/y/"], vec![("late", text("late"))]),
        data(
            &same,
            &["/x/", "/y/"],
            vec![("page", object(vec![("url", text("/b/"))]))],
        ),
    ];
    for body in bodies {
        for (i, second) in seconds.iter().enumerate() {
            let (tried, _) = tried(body, &first, second);
            assert_eq!(tried, alone(body, second), "{body} with {i}");
        }
    }
}

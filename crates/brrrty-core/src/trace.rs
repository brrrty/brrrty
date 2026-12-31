//! `BRRRTY_JS_TRACE=1`: say on stderr how long each phase of a build took, since the
//! process began, so a slow site can be profiled from a log.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

pub fn enabled() -> bool {
    on()
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("BRRRTY_JS_TRACE").is_some())
}

/// The first call starts the clock; each later one prints `name` and the milliseconds since.
pub fn phase(name: &str) {
    static START: OnceLock<Instant> = OnceLock::new();
    if !on() {
        return;
    }
    let start = START.get_or_init(Instant::now);
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    eprintln!("brrrty: phase: {name} at {ms:.0} ms");
}

/// Say `what` where tracing is on.
pub fn note(what: impl FnOnce() -> String) {
    if on() {
        eprintln!("note: {}", what());
    }
}

static LOOKS: AtomicUsize = AtomicUsize::new(0);

/// Count `n` values compared with, or pages asked about, something a refused call changed.
pub fn looked(n: usize) {
    LOOKS.fetch_add(n, Ordering::Relaxed);
}

/// Say how many [`looked`] counted since this was last asked.
pub fn looks() {
    let n = LOOKS.swap(0, Ordering::Relaxed);
    note(|| format!("looked for what refused calls changed {n} times"));
}

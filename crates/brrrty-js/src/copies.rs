//! Which values are copies of one another: a computed function that describes the whole site (a
//! graph, a file tree) gives the same on every page, and each page has its own, as in 11ty. What is
//! asked of each (does it hold a collection item, is it the last page's again) then needs no look
//! through it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, RwLock};

use crate::Value;
use crate::by_address::{ByAddress, address};

/// What the copies of one value have in common, and no other value has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Original(u64);

impl Original {
    /// One that no value is a copy of yet.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Original {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Original(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// By address, which a value that is changed doesn't keep (see [`ByAddress`]).
static COPIES: LazyLock<RwLock<ByAddress<Original>>> = LazyLock::new(RwLock::default);

/// Note that `v` is a copy of `of`: it says the same as every other, it was read from a reply, and
/// every list and object in it was made for it, so nothing Brrrty had before is in it.
pub fn note(v: &Value, of: Original) {
    if let Ok(mut copies) = COPIES.write() {
        copies.keep(v, of);
    }
}

/// What `v` is a copy of, if that was noted.
pub fn original(v: &Value) -> Option<Original> {
    let at = address(v)?;
    COPIES.read().ok()?.get(at).copied()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn list() -> Value {
        Value::Array(Arc::new(vec![Value::Array(Arc::new(vec![Value::Null]))]))
    }

    #[test]
    fn a_value_that_was_changed_is_no_copy_any_more() {
        let of = Original::new();
        let mut v = list();
        note(&v, of);
        assert_eq!(original(&v), Some(of));
        assert_eq!(original(&v.clone()), Some(of));
        assert_eq!(original(&list()), None);
        // Held by nothing else, so it could be changed where it is.
        let Value::Array(a) = &mut v else { panic!() };
        Arc::make_mut(a).push(Value::Null);
        assert_eq!(original(&v), None);
    }

    #[test]
    fn a_value_in_a_freed_ones_place_is_no_copy() {
        for _ in 0..100 {
            let v = list();
            assert_eq!(original(&v), None);
            note(&v, Original::new());
        }
    }
}

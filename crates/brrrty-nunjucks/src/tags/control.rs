//! `{% for %}`, as `compileFor` writes it.
//!
//! - The loop pushes a frame, then evaluates its iterable. A falsy iterable
//!   runs nothing.
//! - With one name, it counts `i` up while `i < arr.length` (read again
//!   each time, so pushing onto the array inside the loop extends it) and
//!   reads `arr[i]`: arrays, strings by UTF-16 unit, and any object with a
//!   `length`.
//! - With several names, an array's items are unpacked (`item[0]`,
//!   `item[1]`, ...); anything else is iterated as an object, by key and
//!   value. Only the object form sets the names in the frame by name, so
//!   only it is visible to an include.
//! - `loop.*` are set on the loop's frame each time round.
//! - `else` runs when the loop's `len` variable is falsy. That variable
//!   lives as long as the function, so a falsy iterable keeps the value an
//!   earlier run of the same loop left.

use std::rc::Rc;

use brrrty_js::Value;

use crate::compile::{Callbacks, ForStmt, ForTargets};
use crate::context::{Frame, Scope};
use crate::jsops::{self, BinOp};
use crate::render::{R, RenderErr, Renderer, too_many};
use crate::value::Val;

impl Renderer<'_> {
    pub(crate) fn for_loop(&mut self, f: &ForStmt, scope: &Rc<Scope>, out: &mut String) -> R<()> {
        let tpl = scope.tpl.clone();
        tpl.set_frame(tpl.frame().push(false));
        let arr = self.eval(&f.iter, scope)?;
        let over = arr.clone();
        self.steady_loop(f, &over, scope, out, |r, out| {
            r.loop_over(f, arr, scope, out)
        })?;
        tpl.set_frame(tpl.frame().pop());
        Ok(())
    }

    /// The loop itself, in its frame.
    fn loop_over(&mut self, f: &ForStmt, arr: Val, scope: &Rc<Scope>, out: &mut String) -> R<()> {
        let tpl = scope.tpl.clone();
        if let Some(callbacks) = &f.callbacks {
            self.callback_loop(f, callbacks, arr, scope, out)?;
        } else if arr.truthy() {
            let arr = self.iterable(arr)?;
            match &f.targets {
                ForTargets::One { name, slot } => {
                    let len = self.prop(&arr, "length")?;
                    self.note_put(0, f.len_slot);
                    scope.put(0, f.len_slot, len.clone());
                    let mut i = 0usize;
                    loop {
                        let cur = self.prop(&arr, "length")?;
                        let more = jsops::binary(BinOp::Lt, &Val::num(i as f64), &cur, self.ops())?;
                        if !more.truthy() {
                            break;
                        }
                        let v = jsops::raw_index(&arr, &Val::num(i as f64), self.ops())?;
                        self.note_put(0, *slot);
                        scope.put(0, *slot, v.clone());
                        let frame = tpl.frame();
                        frame.set(name, v, false)?;
                        self.loop_bindings(&frame, i, &len)?;
                        self.step()?;
                        self.arm(&f.body, scope, out)?;
                        i += 1;
                        check_count(i, self.engine.item_limit)?;
                    }
                }
                ForTargets::Many { names, slots } if arr.is_array() => {
                    let len = self.prop(&arr, "length")?;
                    self.note_put(0, f.len_slot);
                    scope.put(0, f.len_slot, len.clone());
                    let mut i = 0usize;
                    loop {
                        let cur = self.prop(&arr, "length")?;
                        let more = jsops::binary(BinOp::Lt, &Val::num(i as f64), &cur, self.ops())?;
                        if !more.truthy() {
                            break;
                        }
                        let item = jsops::raw_index(&arr, &Val::num(i as f64), self.ops())?;
                        for (u, slot) in slots.iter().enumerate() {
                            let v = jsops::raw_index(&item, &Val::num(u as f64), self.ops())?;
                            self.note_put(0, *slot);
                            scope.put(0, *slot, v);
                        }
                        let frame = tpl.frame();
                        self.loop_bindings(&frame, i, &len)?;
                        self.step()?;
                        self.arm(&f.body, scope, out)?;
                        i += 1;
                        check_count(i, self.engine.item_limit)?;
                    }
                    let _ = names;
                }
                ForTargets::Many { names, slots } => {
                    let pairs = self.object_entries(&arr)?;
                    let len = Val::num(pairs.len() as f64);
                    self.note_put(0, f.len_slot);
                    scope.put(0, f.len_slot, len.clone());
                    for (i, (k, v)) in pairs.into_iter().enumerate() {
                        let k = Val::str(k);
                        self.note_put(0, slots[0]);
                        self.note_put(0, slots[1]);
                        scope.put(0, slots[0], k.clone());
                        scope.put(0, slots[1], v.clone());
                        let frame = tpl.frame();
                        frame.set(&names[0], k, false)?;
                        frame.set(&names[1], v, false)?;
                        self.loop_bindings(&frame, i, &len)?;
                        self.step()?;
                        self.arm(&f.body, scope, out)?;
                        check_count(i + 1, self.engine.item_limit)?;
                    }
                }
            }
        }
        if f.callbacks.is_none()
            && let Some(else_) = &f.else_
            && !scope.get(0, f.len_slot).truthy()
        {
            self.exec(else_, scope, out)?;
        }
        Ok(())
    }

    /// `asyncAll` and `asyncEach` as `_compileAsyncLoop` writes them, over
    /// `runtime.asyncAll` and `runtime.asyncEach`. Unlike `for`: a falsy iterable is looped
    /// over too, anything but an array is looped over by key, the names are always set in the
    /// frame, and `else` asks for `arr.length`.
    ///
    /// The items run one after another. That is what Nunjucks does while nothing in the body
    /// is asynchronous; an `asyncAll` that reaches such a call is refused there.
    fn callback_loop(
        &mut self,
        f: &ForStmt,
        callbacks: &Callbacks,
        arr: Val,
        scope: &Rc<Scope>,
        out: &mut String,
    ) -> R<()> {
        let tpl = scope.tpl.clone();
        let arr = self.iterable(arr)?;
        let (names, slots): (Vec<&String>, Vec<usize>) = match &f.targets {
            ForTargets::One { name, slot } => (vec![name], vec![*slot]),
            ForTargets::Many { names, slots } => (names.iter().collect(), slots.clone()),
        };
        // `lib.keys(arr || {})` for what isn't an array.
        let pairs = match &arr {
            a if a.is_array() => None,
            a if a.truthy() => Some(self.object_entries(a)?),
            _ => Some(Vec::new()),
        };
        let len = match &pairs {
            None => self.prop(&arr, "length")?,
            Some(pairs) => {
                if !pairs.is_empty() && names.len() != 2 {
                    return Err(jsops::unsupported(
                        "Nunjucks fails on a loop with `asyncAll` over an object or a string unless it has two names",
                    ));
                }
                Val::num(pairs.len() as f64)
            }
        };
        let waits = callbacks.parallel
            && jsops::binary(BinOp::Lt, &Val::num(1.0), &len, self.ops())?.truthy();
        if waits {
            self.interleaved += 1;
        }
        // `asyncAll` writes what its items gave only once all of them are done, so a cut
        // inside one leaves nothing of the loop.
        let start = out.len();
        let mut i = 0usize;
        loop {
            let values = match &pairs {
                None => {
                    let cur = self.prop(&arr, "length")?;
                    if callbacks.parallel
                        && !jsops::binary(BinOp::StrictEq, &cur, &len, self.ops())?.truthy()
                    {
                        return Err(jsops::unsupported(
                            "Brrrty doesn't run an `asyncAll` that changes the length of its list",
                        ));
                    }
                    if !jsops::binary(BinOp::Lt, &Val::num(i as f64), &cur, self.ops())?.truthy() {
                        break;
                    }
                    let item = jsops::raw_index(&arr, &Val::num(i as f64), self.ops())?;
                    if names.len() == 1 {
                        vec![item]
                    } else {
                        (0..names.len())
                            .map(|u| jsops::raw_index(&item, &Val::num(u as f64), self.ops()))
                            .collect::<R<Vec<_>>>()?
                    }
                }
                Some(pairs) => match pairs.get(i) {
                    Some((k, v)) => vec![Val::str(k.clone()), v.clone()],
                    None => break,
                },
            };
            for local in callbacks.locals.clone() {
                scope.put(0, local, Val::undef());
            }
            let frame = tpl.frame();
            for ((name, slot), v) in names.iter().zip(&slots).zip(values) {
                scope.put(0, *slot, v.clone());
                frame.set(name, v, false)?;
            }
            self.loop_bindings(&frame, i, &len)?;
            self.step()?;
            if let Err(e) = self.arm(&f.body, scope, out) {
                if callbacks.parallel && matches!(e, RenderErr::Cut) {
                    out.truncate(start);
                }
                return Err(e);
            }
            i += 1;
            check_count(i, self.engine.item_limit)?;
        }
        if waits {
            self.interleaved -= 1;
        }
        if let Some(else_) = &f.else_ {
            if matches!(&arr, Val::V(Value::Null | Value::Undefined)) {
                return Err(jsops::unsupported(
                    "Nunjucks fails on the `else` of a loop with `asyncAll` over nothing",
                ));
            }
            if !self.prop(&arr, "length")?.truthy() {
                self.exec(else_, scope, out)?;
            }
        }
        Ok(())
    }

    /// `arr.length` and other plain reads.
    fn prop(&self, v: &Val, key: &str) -> R<Val> {
        jsops::raw_index(v, &Val::str(key), self.ops())
    }

    /// `runtime.fromIterator`: a `SafeString` becomes its characters.
    fn iterable(&self, v: Val) -> R<Val> {
        match &v {
            Val::Safe(s) => Ok(Val::arr(
                s.0.chars().map(|c| Val::str(c.to_string())).collect(),
            )),
            // `Array.from(map)`: the entries, as [key, value] pairs.
            Val::V(Value::Map(m)) => Ok(Val::arr(
                m.iter()
                    .map(|(k, v)| Val::arr(vec![Val::V(k.clone()), Val::V(v.clone())]))
                    .collect(),
            )),
            Val::V(Value::Printable(_)) => {
                brrrty_js::functions::used_printable("loops over");
                Ok(Val::arr(Vec::new()))
            }
            Val::V(Value::Refused(what)) if what.list().is_some() => {
                let list = what.list().into_iter().flat_map(|l| l.iter());
                Ok(Val::arr(list.map(|x| Val::V(x.clone())).collect()))
            }
            Val::V(Value::Refused(what)) => {
                brrrty_js::functions::used_refused(what, "loops over");
                Ok(Val::arr(Vec::new()))
            }
            Val::Func(_) => Err(jsops::unsupported("Brrrty doesn't loop over a function")),
            Val::Re(_) => Err(jsops::unsupported(
                "Brrrty doesn't loop over a regular expression",
            )),
            _ => Ok(v),
        }
    }

    /// The keys and values `for (k in obj)` visits.
    fn object_entries(&self, v: &Val) -> R<Vec<(String, Val)>> {
        Ok(match v {
            Val::V(Value::Object(o)) => Value::js_entries(o)
                .into_iter()
                .map(|(k, v)| (k.clone(), Val::V(v.clone())))
                .collect(),
            Val::Obj(o) => o
                .keys()
                .into_iter()
                .map(|k| {
                    let v = o.get(&k).unwrap_or_else(Val::undef);
                    (k, v)
                })
                .collect(),
            Val::V(Value::String(s)) => {
                let units: Vec<u16> = s.encode_utf16().collect();
                let mut out = Vec::with_capacity(units.len());
                for (i, u) in units.iter().enumerate() {
                    out.push((
                        i.to_string(),
                        Val::str(jsops::from_utf16(std::slice::from_ref(u))?),
                    ));
                }
                out
            }
            _ => Vec::new(),
        })
    }

    /// `_emitLoopBindings`.
    fn loop_bindings(&self, frame: &Rc<Frame>, i: usize, len: &Val) -> R<()> {
        // (The length of a list is a number; that of data with a `length` of its own may be anything.)
        if let Val::V(Value::Number(n)) = len {
            let (n, i) = (*n, i as f64);
            let set = frame.set_loop([
                ("index", Val::num(i + 1.0)),
                ("index0", Val::num(i)),
                ("revindex", Val::num(n - i)),
                ("revindex0", Val::num(n - i - 1.0)),
                ("first", Val::bool(i == 0.0)),
                ("last", Val::bool(i == n - 1.0)),
                ("length", len.clone()),
            ]);
            if set {
                return Ok(());
            }
        }
        let ops = self.ops();
        let i = Val::num(i as f64);
        let one = Val::num(1.0);
        let index = jsops::binary(BinOp::Add, &i, &one, ops)?;
        let revindex = jsops::binary(BinOp::Sub, len, &i, ops)?;
        let revindex0 = jsops::binary(BinOp::Sub, &revindex, &one, ops)?;
        let first = jsops::binary(BinOp::StrictEq, &i, &Val::num(0.0), ops)?;
        let len_less = jsops::binary(BinOp::Sub, len, &one, ops)?;
        let last = jsops::binary(BinOp::StrictEq, &i, &len_less, ops)?;
        frame.set("loop.index", index, false)?;
        frame.set("loop.index0", i, false)?;
        frame.set("loop.revindex", revindex, false)?;
        frame.set("loop.revindex0", revindex0, false)?;
        frame.set("loop.first", first, false)?;
        frame.set("loop.last", last, false)?;
        frame.set("loop.length", len.clone(), false)?;
        Ok(())
    }
}

fn check_count(n: usize, limit: usize) -> R<()> {
    if n > limit {
        return Err(too_many(format!("a loop ran more than {limit} times")));
    }
    Ok(())
}

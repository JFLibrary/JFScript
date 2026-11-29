// listlib -- the list functions of the script library
//
//   l.len()  l.push(x, ..)  l.pop()  l.insert(i, x)  l.remove(i)  l.slice(start, end)
//   l.reverse()  l.sort(cmp)  l.map(f)  l.filter(f)  l.reduce(f, init)  l.contains(x)
//   l.index(x)  l.join(sep)
//   list.range(start, end, step)  list.range(end)  list.linspace(start, end, n)   new lists
//                       of numbers (functions of the module, like str.from_code)
//
// insert, remove, reverse and sort change the list (reverse and sort return it); slice, map
// and filter make a new one.  insert takes 0..=len, remove 0..len (a negative index is an
// error, as for l[i]).  contains and index compare with ==; index answers nil when x is
// missing.  map and filter call f with the item alone (so l.map(str.trim) works) on the
// items the list had when the call started; reduce without init starts with the first item
// (an empty list then is an error).
//
// sort is a stable merge sort of its own (the order of the comparisons, and so the fuel and
// what a comparison function sees, is the same on every target and with every Rust).
// Without cmp it orders numbers by value (ints and floats exactly against each other, nan
// last), strs and bytes by their bytes; other or mixed types throw.  cmp(a, b) answers a
// number (negative: a before b) or a bool (true: a before b).  The list is replaced at the
// end, so an error or an exception in cmp leaves it as it was.  1 fuel per comparison.

use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::fpu::Arith;
use crate::heap::{self, Obj, Value};
use crate::num;
use crate::stdlib::{arg, bad, call, err, heap_full, is_nan, keep, list_fuel, new_list, num_cmp, span, spend, want_fn, want_int, want_list};
use crate::strlib;
use crate::vm::{Exc, Host, Vm};

pub(crate) fn len(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    let l = want_list(vm, "list.len", a, 0, "l")?;
    Ok(Value::Int(vm.heap.list(l).len() as i64))
}

/// append the arguments (as l.push(x, ..))
pub(crate) fn push(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    let l = want_list(vm, "list.push", a, 0, "l")?;
    vm.reserve(16 * (a.len() as u64).saturating_sub(1))?;
    vm.heap.update(l, |o| {
        if let Obj::List(v) = o {
            v.extend_from_slice(&a[1..]);
        }
    });
    Ok(Value::Nil)
}

/// remove and return the last item (nil when the list is empty)
pub(crate) fn pop(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    let l = want_list(vm, "list.pop", a, 0, "l")?;
    Ok(vm.heap.update(l, |o| match o {
        Obj::List(v) => v.pop(),
        _ => None,
    }).unwrap_or(Value::Nil))
}

fn outside<T>(f: &str, i: i64, n: usize) -> Result<T, Exc> {
    err(tf!("{}: Index {} liegt außerhalb der Liste (Länge {})", f, i, n))
}

/// x before index i (0..=len)
pub(crate) fn insert(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    const F: &str = "list.insert";
    let l = want_list(vm, F, a, 0, "l")?;
    let i = want_int(vm, F, a, 1, "i")?;
    let n = vm.heap.list(l).len();
    if i < 0 || i as u64 > n as u64 {
        return outside(F, i, n);
    }
    spend(vm, list_fuel(n - i as usize))?;
    vm.reserve(16)?;
    let x = arg(a, 2);
    vm.heap.update(l, |o| {
        if let Obj::List(v) = o {
            v.insert(i as usize, x);
        }
    });
    Ok(Value::Nil)
}

/// remove and return the item at index i (0..len)
pub(crate) fn remove(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    const F: &str = "list.remove";
    let l = want_list(vm, F, a, 0, "l")?;
    let i = want_int(vm, F, a, 1, "i")?;
    let n = vm.heap.list(l).len();
    if i < 0 || i as u64 >= n as u64 {
        return outside(F, i, n);
    }
    spend(vm, list_fuel(n - i as usize))?;
    Ok(vm.heap.update(l, |o| match o {
        Obj::List(v) => v.remove(i as usize),
        _ => Value::Nil,
    }))
}

/// a new list of the items start..end
pub(crate) fn slice(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    let l = want_list(vm, "list.slice", a, 0, "l")?;
    let items = vm.heap.list(l);
    let (s, e) = span(vm, "list.slice", a, 1, items.len())?;
    let part = items[s..e].to_vec();
    new_list(vm, part)
}

/// reverse in place; the list
pub(crate) fn reverse(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    let l = want_list(vm, "list.reverse", a, 0, "l")?;
    let n = vm.heap.list(l).len();
    spend(vm, list_fuel(n))?;
    vm.heap.update(l, |o| {
        if let Obj::List(v) = o {
            v.reverse();
        }
    });
    Ok(a[0])
}

/// the first index of an item == x
fn position(vm: &mut Vm, a: &[Value], f: &str) -> Result<Option<usize>, Exc> {
    let l = want_list(vm, f, a, 0, "l")?;
    let x = arg(a, 1);
    let items = vm.heap.list(l);
    let at = items.iter().position(|v| vm.same(*v, x));
    let seen = at.map_or(items.len(), |i| i + 1);
    spend(vm, list_fuel(seen))?;
    Ok(at)
}

pub(crate) fn contains(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    Ok(Value::Bool(position(vm, a, "list.contains")?.is_some()))
}

pub(crate) fn index(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    Ok(position(vm, a, "list.index")?.map_or(Value::Nil, |i| Value::Int(i as i64)))
}

/// the items' texts with sep between them (l.join(sep), sep "" when missing)
pub(crate) fn join(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    let l = want_list(vm, "list.join", a, 0, "l")?;
    let sep = match arg(a, 1) {
        Value::Nil => None,
        Value::Str(r) => Some(r),
        v => return bad(vm, "list.join", "sep", "str", v),
    };
    strlib::join_list(vm, l, sep)
}

/// the items now, kept alive while callbacks run (they may change the list)
fn snapshot(vm: &mut Vm, l: heap::Ref) -> Vec<Value> {
    let items = vm.heap.list(l).clone();
    for v in &items {
        keep(vm, *v);
    }
    items
}

/// a new list of f(item)
pub(crate) fn map(vm: &mut Vm, host: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    let l = want_list(vm, "list.map", a, 0, "l")?;
    let f = want_fn(vm, "list.map", a, 1, "f")?;
    let items = snapshot(vm, l);
    let mut out = Vec::with_capacity(items.len());
    for x in items {
        spend(vm, 1)?;
        out.push(call(vm, host, f, &[x])?);
    }
    new_list(vm, out)
}

/// a new list of the items for which f(item) is truthy
pub(crate) fn filter(vm: &mut Vm, host: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    let l = want_list(vm, "list.filter", a, 0, "l")?;
    let f = want_fn(vm, "list.filter", a, 1, "f")?;
    let items = snapshot(vm, l);
    let mut out = Vec::new();
    for x in items {
        spend(vm, 1)?;
        if call(vm, host, f, &[x])?.truthy() {
            out.push(x);
        }
    }
    new_list(vm, out)
}

/// f(f(f(init, a), b), c) ..
pub(crate) fn reduce(vm: &mut Vm, host: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    const F: &str = "list.reduce";
    let l = want_list(vm, F, a, 0, "l")?;
    let f = want_fn(vm, F, a, 1, "f")?;
    let items = snapshot(vm, l);
    let (mut acc, rest) = if a.len() >= 3 {
        (a[2], &items[..])
    } else {
        match items.split_first() {
            Some((first, rest)) => (*first, rest),
            None => return err(tf!("{}: Eine leere Liste braucht einen Startwert (init)", F)),
        }
    };
    for x in rest {
        spend(vm, 1)?;
        acc = call(vm, host, f, &[acc, *x])?;
    }
    Ok(acc)
}

/// the default order of sort
fn order(vm: &Vm, a: Value, b: Value) -> Result<Ordering, Exc> {
    match (a, b) {
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => Ok(match (is_nan(a), is_nan(b)) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            _ => num_cmp(a, b),
        }),
        (Value::Str(x), Value::Str(y)) => Ok(heap::text(&vm.heap, x).cmp(heap::text(&vm.heap, y))),
        (Value::Bytes(x), Value::Bytes(y)) => Ok(vm.heap.bytes_of(x).cmp(vm.heap.bytes_of(y))),
        _ => err(tf!(
            "list.sort: {} und {} lassen sich nicht vergleichen – gib eine Vergleichsfunktion an",
            vm.type_of(a),
            vm.type_of(b)
        )),
    }
}

struct Sorter<'a> {
    vm: &'a mut Vm,
    host: &'a mut dyn Host,
    cmp: Option<Value>,
    /// comparisons not paid for yet
    unpaid: u64,
}

impl Sorter<'_> {
    /// whether b must come before a (false for equal ones: the sort is stable)
    fn before(&mut self, b: Value, a: Value) -> Result<bool, Exc> {
        self.unpaid += 1;
        if self.unpaid == 1024 {
            spend(self.vm, 1024)?;
            self.unpaid = 0;
        }
        let Some(f) = self.cmp else { return Ok(order(self.vm, b, a)? == Ordering::Less) };
        match call(self.vm, self.host, f, &[b, a])? {
            Value::Bool(x) => Ok(x),
            Value::Int(i) => Ok(i < 0),
            Value::Float(x) => Ok(num::lt(x, 0.0)),
            v => err(tf!("list.sort: cmp muss eine Zahl oder bool zurückgeben, nicht {}", self.vm.type_of(v))),
        }
    }

    /// sort v, with tmp (as long as v) as scratch space
    fn sort(&mut self, v: &mut [Value], tmp: &mut [Value]) -> Result<(), Exc> {
        let n = v.len();
        if n <= 8 {
            // insertion sort
            for i in 1..n {
                let x = v[i];
                let mut j = i;
                while j > 0 && self.before(x, v[j - 1])? {
                    v[j] = v[j - 1];
                    j -= 1;
                }
                v[j] = x;
            }
            return Ok(());
        }
        let mid = n / 2;
        self.sort(&mut v[..mid], &mut tmp[..mid])?;
        self.sort(&mut v[mid..], &mut tmp[mid..])?;
        if !self.before(v[mid], v[mid - 1])? {
            return Ok(());
        }
        tmp.copy_from_slice(v);
        let (mut i, mut j) = (0, mid);
        for slot in v.iter_mut() {
            if j < n && (i >= mid || self.before(tmp[j], tmp[i])?) {
                *slot = tmp[j];
                j += 1;
            } else {
                *slot = tmp[i];
                i += 1;
            }
        }
        Ok(())
    }
}

/// sort in place (stable), with an optional comparison function; the list
pub(crate) fn sort(vm: &mut Vm, host: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    let l = want_list(vm, "list.sort", a, 0, "l")?;
    let cmp = match arg(a, 1) {
        Value::Nil => None,
        _ => Some(want_fn(vm, "list.sort", a, 1, "cmp")?),
    };
    let mut items = if cmp.is_some() { snapshot(vm, l) } else { vm.heap.list(l).clone() };
    let mut tmp = items.clone();
    let mut s = Sorter { vm: &mut *vm, host: &mut *host, cmp, unpaid: 0 };
    s.sort(&mut items, &mut tmp)?;
    let unpaid = s.unpaid;
    spend(vm, unpaid)?;
    let grow = 16 * (items.len() as u64).saturating_sub(vm.heap.list(l).len() as u64);
    vm.reserve(grow)?;
    vm.heap.update(l, |o| {
        if let Obj::List(v) = o {
            *v = items;
        }
    });
    Ok(a[0])
}

// ---- list.range, list.linspace: functions of the module (not methods)

/// the most values a list can hold under the heap limit (32 bytes and 16 per value)
fn max_items(vm: &Vm) -> u64 {
    vm.lim.heap.saturating_sub(32) / 16
}

fn is_finite(x: f64) -> bool {
    x.to_bits() & 0x7FF0_0000_0000_0000 != 0x7FF0_0000_0000_0000
}

/// a finite number (int or float) for range and linspace
fn finite(vm: &Vm, f: &str, a: &[Value], i: usize, p: &str) -> Result<Value, Exc> {
    match arg(a, i) {
        v @ Value::Int(_) => Ok(v),
        Value::Float(x) if !is_finite(x) => {
            let mut s = String::new();
            num::fmt(x, &mut s);
            err(tf!("{}: {} muss endlich sein, nicht {}", f, p, s))
        }
        v @ Value::Float(_) => Ok(v),
        v => bad(vm, f, p, t!("eine Zahl"), v),
    }
}

fn float_of(f: Arith, v: Value) -> f64 {
    match v {
        Value::Int(i) => f.from_i64(i),
        Value::Float(x) => x,
        _ => num::NAN,
    }
}

/// list.range(start, end, step) / list.range(end): start, start + step, .. while before end
/// (end excluded; step 1 by default, a negative step counts down), as a..b in a for loop;
/// ints when all three are ints, else floats (start + i * step: no error adds up)
pub(crate) fn range(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    const F: &str = "list.range";
    let (start, end, step) = if arg(a, 1) == Value::Nil && arg(a, 2) == Value::Nil {
        (Value::Int(0), finite(vm, F, a, 0, "end")?, Value::Int(1))
    } else {
        let step = if arg(a, 2) == Value::Nil { Value::Int(1) } else { finite(vm, F, a, 2, "step")? };
        (finite(vm, F, a, 0, "start")?, finite(vm, F, a, 1, "end")?, step)
    };
    let max = max_items(vm);
    if let (Value::Int(s), Value::Int(e), Value::Int(d)) = (start, end, step) {
        if d == 0 {
            return err(tf!("{}: step darf nicht 0 sein", F));
        }
        let (s, e, d) = (s as i128, e as i128, d as i128);
        let n = if d > 0 && e > s {
            (e - s + d - 1) / d
        } else if d < 0 && s > e {
            (s - e - d - 1) / -d
        } else {
            0
        };
        if n as u64 > max {
            return Err(heap_full(vm));
        }
        spend(vm, 1 + list_fuel(n as usize))?;
        let items: Vec<Value> = (0..n).map(|i| Value::Int((s + i * d) as i64)).collect();
        return vm.alloc(Obj::List(items)).map(Value::List);
    }
    // (S5) on the FPU or with num, as the VM's arithmetic is now: the same bits
    let f = vm.float_arith();
    let (s, e, d) = (float_of(f, start), float_of(f, end), float_of(f, step));
    if d.to_bits() << 1 == 0 {
        return err(tf!("{}: step darf nicht 0 sein", F));
    }
    let up = d.to_bits() >> 63 == 0;
    let at = |i: u64| if i == 0 { s } else { f.add(s, f.mul(f.from_i64(i as i64), d)) };
    let before = |v: f64| if up { num::lt(v, e) } else { num::lt(e, v) };
    // the values grow (or shrink) with i: the count is the first i whose value is not before end
    if before(at(max)) {
        return Err(heap_full(vm));
    }
    let (mut lo, mut hi) = (0u64, max);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if before(at(mid)) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    spend(vm, 1 + list_fuel(lo as usize) + lo)?;
    let items: Vec<Value> = (0..lo).map(|i| Value::Float(at(i))).collect();
    vm.alloc(Obj::List(items)).map(Value::List)
}

/// list.linspace(start, end, n): n floats from start to end, both included, evenly spaced:
/// start + (i * (end - start)) / (n - 1), so linspace(0, 1, 11) holds 0.3 and linspace(0, 360,
/// 7) exactly 60, 120 ..
pub(crate) fn linspace(vm: &mut Vm, _: &mut dyn Host, a: &[Value]) -> Result<Value, Exc> {
    const F: &str = "list.linspace";
    let f = vm.float_arith();
    let s = float_of(f, finite(vm, F, a, 0, "start")?);
    let e = float_of(f, finite(vm, F, a, 1, "end")?);
    let n = want_int(vm, F, a, 2, "n")?;
    if n < 0 {
        return err(tf!("{}: n darf nicht negativ sein, nicht {}", F, n));
    }
    if n as u64 > max_items(vm) {
        return Err(heap_full(vm));
    }
    spend(vm, 1 + list_fuel(n as usize) + n as u64)?;
    let mut items = Vec::with_capacity(n as usize);
    if n >= 1 {
        items.push(Value::Float(s));
    }
    if n >= 2 {
        let k = f.from_i64(n - 1);
        let d = f.sub(e, s);
        if is_finite(f.mul(k, d)) {
            for i in 1..n - 1 {
                items.push(Value::Float(f.add(s, f.div(f.mul(f.from_i64(i), d), k))));
            }
        } else {
            // end - start (or a multiple of it) overflows: in halves, with the fraction i / (n - 1)
            let (hs, hd) = (f.mul(s, 0.5), f.sub(f.mul(e, 0.5), f.mul(s, 0.5)));
            for i in 1..n - 1 {
                let t = f.div(f.from_i64(i), k);
                items.push(Value::Float(f.mul(f.add(hs, f.mul(t, hd)), 2.0)));
            }
        }
        items.push(Value::Float(e));
    }
    vm.alloc(Obj::List(items)).map(Value::List)
}

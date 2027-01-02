//! Loops that hand back (only for targets with an engine, such as WebAssembly).
//!
//! An engine compiles each function quickly and badly first, then well, but it cannot replace a function that
//! is running. A loop in a function that runs once, like `main`, would stay in the bad code to its end. So each
//! such loop moves to a function of its own, which runs at most `fuel` turns, leaves its state in memory and
//! returns; the place where the loop was calls it again with twice the fuel, until the loop ends. The engine
//! swaps in the good code between two calls. Doubling makes the number of calls a logarithm of the turns, and
//! the time in bad code at most about twice what the engine needs to have the good one ready.
//!
//! A loop with loops inside has two forms, because nobody knows here which level has the many turns:
//! - *stepping*: it stays where it was and its inner loops hand back. Right if the inner loops are long.
//! - *whole*: the nest is one function that hands back after turns of the outer loop. Right if they are short,
//!   when a call for each would cost more than the loop.
//! It begins by stepping, and after a turn in which no inner loop was long, it does the rest whole.
//!
//! Design and measurements: notes/design/hand-back.md
use crate::ir::*;
use crate::opt::{dominates, idoms, loops, rpo};
use std::collections::{BTreeSet, HashMap, HashSet};

/// When loops hand back, in turns.
#[derive(Clone, Copy)]
pub struct Pace {
    /// Fuel of the first call of a loop without others that hand back. Loops known to do less stay in place.
    pub start: i64,
    /// A loop without others is long if it hands back a call with this much fuel, or more.
    pub long: i64,
    /// The same for a loop with others inside, which starts with a fuel of 1.
    pub long_nest: i64,
}
pub const PACE: Pace = Pace { start: 1 << 10, long: 1 << 16, long_nest: 1 << 6 };
/// Fuel stops growing here, so that it cannot overflow.
const MOST: i64 = 1 << 40;
/// Slots of 8 bytes for the flags "an inner loop was long in this turn", one for each depth; then the state.
const FLAGS: usize = 16;
/// Values that a call may pass or a loop may leave. Engines accept 1,000 parameters.
const MANY: usize = 200;
/// Operations that are computed again instead of passed, at most this many one on top of another.
const AGAIN: u32 = 8;

/// Functions that run at most `FEW` times: `main`, and those only called outside loops, by such functions. One that
/// runs more often is replaced by its good version between two calls.
const FEW: usize = 4;
fn brief(fns: &[Func]) -> Vec<bool> {
    let calls = |i: usize| -> Vec<(usize, bool)> { fns[i].blocks.iter().flat_map(|b| b.ins.iter().map(move |v| (v, b.depth))).filter_map(|(v, d)| if let Op::Call(c, _) = fns[i].ops[*v as usize] { Some((c, d > 0)) } else { None }).collect() };
    let mut runs: Vec<usize> = fns.iter().map(|f| (f.name == "main") as usize).collect();
    // Callers give their number to what they call, until nothing changes. What calls itself, perhaps through others,
    // gains at least 1 in as many rounds as there are functions, and so passes the limit.
    for _ in 0..(FEW + 1) * fns.len() + 1 {
        let mut next: Vec<usize> = fns.iter().map(|f| (f.name == "main") as usize).collect();
        for i in 0..fns.len() { for (c, looped) in calls(i) { if runs[i] > 0 { next[c] = (next[c] + if looped { FEW + 1 } else { runs[i] }).min(FEW + 1); } } }
        if next == runs { break; }
        runs = next;
    }
    runs.into_iter().map(|n| (1..=FEW).contains(&n)).collect()
}

/// The only way round the loop adds `step` to a parameter and goes on while the result compares with `bound`. The loop
/// changes neither.
struct Count { at: usize, latch: B, cc: CC, next: V, step: V, bound: V }
fn count(f: &Func, h: B, body: &HashSet<B>, inside: &HashSet<V>) -> Option<Count> {
    let ends: Vec<B> = body.iter().copied().filter(|&b| f.blocks[b].term.succ().iter().any(|(s, _)| *s == h)).collect();
    let &[latch] = &ends[..] else { return None };
    let Term::Br(c, t, args, e, _) = &f.blocks[latch].term else { return None };
    let Op::Cmp(cc, next, bound) = f.ops[*c as usize] else { return None };
    let Op::Bin(BO::Add, x, step) = f.ops[next as usize] else { return None };
    let at = f.blocks[h].params.iter().position(|&p| p == x)?;
    let ok = *t == h && !body.contains(e) && args[at] == next && !inside.contains(&step) && !inside.contains(&bound) && !matches!(cc, CC::Eq | CC::Ne);
    ok.then_some(Count { at, latch, cc, next, step, bound })
}

/// The type with which a value keeps all its bits in memory or as a parameter. The type of an operation does not say
/// that its result fits it: the exact sum behind a wrapping one has the same type.
fn carrier(f: &Func, v: V) -> P {
    let t = f.ty[v as usize];
    if !t.int() || matches!(f.ops[v as usize], Op::Param | Op::Load(..) | Op::Un(UO::Wrap, _) | Op::Call(..)) { t } else { P::I64 }
}

/// What is known about a loop of the function as it was.
struct Nest {
    h: B, body: HashSet<B>, count: Option<Count>,
    /// Ways out: the block, which of its successors, where it leads and with what.
    exits: Vec<(B, usize, B, Vec<V>)>,
    /// Values made inside and read outside.
    outs: Vec<V>,
    /// How many turns, if constant, and the turns of it and the loops inside together.
    turns: Option<i64>, work: Option<i64>,
    /// Loops around it.
    around: Vec<usize>,
    take: bool, leaf: bool, start: i64,
}

struct Before<'a> { f: &'a Func, dom: Vec<B>, home: HashMap<V, B>,
    /// Values that a replaced loop leaves. What they were computed from may be gone.
    left: HashSet<V> }

fn survey(was: &Before, pace: Pace) -> Vec<Nest> {
    let f = was.f;
    let all = loops(f);
    let order = rpo(f);
    let mut out: Vec<Nest> = vec![];
    for (l, (h, body)) in all.iter().enumerate() {
        let inside: HashSet<V> = body.iter().flat_map(|&b| f.blocks[b].params.iter().chain(&f.blocks[b].ins)).copied().collect();
        let mut exits = vec![];
        for &b in order.iter().filter(|b| body.contains(b)) { for (k, (s, a)) in f.blocks[b].term.succ().into_iter().enumerate() { if !body.contains(&s) { exits.push((b, k, s, a.clone())); } } }
        let mut outs = BTreeSet::new();
        for &b in order.iter().filter(|b| !body.contains(b)) { outs.extend(f.blocks[b].ins.iter().flat_map(|&v| f.ops[v as usize].uses()).chain(f.blocks[b].term.uses()).filter(|v| inside.contains(v))); }
        let count = count(f, *h, body, &inside);
        let ci = |v: V| if let Op::CI(c) = f.ops[v as usize] { Some(c) } else { None };
        let turns = count.as_ref().and_then(|c| {
            if !matches!(c.cc, CC::Lt | CC::B) || ci(c.step) != Some(1) { return None; }
            let end = ci(c.bound)?;
            let mut first = None;
            for &b in order.iter().filter(|b| !body.contains(b)) { for (s, a) in f.blocks[b].term.succ() { if s == *h { let x = ci(a[c.at])?; first = Some(first.map_or(x, |y: i64| y.min(x))); } } }
            end.checked_sub(first?).map(|n| n.max(1))
        });
        let around = (0..all.len()).filter(|&m| m != l && all[m].1.contains(h) && all[m].1.len() > body.len()).collect();
        out.push(Nest { h: *h, body: body.clone(), count, exits, outs: outs.into_iter().collect(), turns, work: None, around, take: false, leaf: true, start: 1 });
    }
    // Inner loops come first.
    for l in 0..out.len() {
        let inner: Vec<usize> = (0..l).filter(|&m| out[m].around.contains(&l)).collect();
        let least: Option<i64> = inner.iter().filter(|&&m| out[m].around.len() == out[l].around.len() + 1).map(|&m| out[m].work).try_fold(0i64, |a, b| Some(a.saturating_add(b?)));
        let each = least.unwrap_or(1).max(1);
        let n = &out[l];
        let plain = |v: &V| f.lanes[*v as usize] == 1 && f.ty[*v as usize] != P::Ptr;
        let small = f.blocks[n.h].params.len() + n.outs.len() + n.exits.iter().map(|e| e.3.len()).max().unwrap_or(0) < MANY;
        // A system call in every turn costs more than the rest of it in bad code.
        let ends: Vec<B> = n.body.iter().copied().filter(|&b| f.blocks[b].term.succ().iter().any(|(s, _)| *s == n.h)).collect();
        let slow = n.body.iter().any(|&b| f.blocks[b].ins.iter().any(|&v| matches!(f.ops[v as usize], Op::Rt(Rt::Write | Rt::Read, ..))) && ends.iter().all(|&e| dominates(&was.dom, b, e)));
        let can = small && !(slow && pace.start > 1) && n.around.len() < FLAGS && f.blocks[n.h].params.iter().chain(&n.outs).all(plain) && n.exits.iter().all(|e| f.blocks[e.2].params.iter().all(plain));
        let work = n.turns.zip(least).map(|(t, _)| t.saturating_mul(each));
        let leaf = !inner.iter().any(|&m| out[m].take);
        let n = &mut out[l];
        n.work = work; n.leaf = leaf; n.take = can && work.is_none_or(|w| w > pace.start);
        n.start = if leaf { (pace.start / each).max(1) } else { 1 };
    }
    out
}

/// Adds instructions to a block.
struct At<'a> { f: &'a mut Func, b: B, area: V }
impl At<'_> {
    fn put(&mut self, o: Op, t: P) -> V { let v = self.f.val(o, t); self.f.blocks[self.b].ins.push(v); v }
    fn ci(&mut self, c: i64) -> V { self.put(Op::CI(c), P::I64) }
    fn index(&mut self, slot: usize, t: P) -> V { self.ci(slot as i64 * 8 / t.size()) }
    fn save(&mut self, slot: usize, x: V, t: P) { let (a, i) = (self.area, self.index(slot, t)); self.put(Op::Store(t, a, i, x), P::Bool); }
    fn read(&mut self, slot: usize, t: P) -> V { let (a, i) = (self.area, self.index(slot, t)); self.put(Op::Load(a, i), t) }
}
fn block(f: &mut Func, params: Vec<V>, depth: u32) -> B { f.blocks.push(Block { params, ins: vec![], term: Term::None, depth }); f.blocks.len() - 1 }
fn begin(f: &mut Func, area: usize, params: Vec<V>, depth: u32) -> At<'_> { let b = block(f, params, depth); let a = f.val(Op::Str(area), P::Ptr); f.blocks[b].ins.push(a); At { f, b, area: a } }
fn fresh(f: &mut Func, like: &[P]) -> Vec<V> { like.iter().map(|&t| f.val(Op::Param, t)).collect() }

/// Values of the old function as the new one sees them.
struct Bring<'a> { was: &'a Before<'a>, map: HashMap<V, V>, ins: Vec<V>, given: Vec<V> }
impl Bring<'_> {
    /// Something made before the loop: computed again if that is cheap, or a parameter. Computing it again cannot
    /// fail, not even a division, because it did not fail the first time. It lets the optimiser know it. Arrays
    /// are always passed from their beginning: two parameters stand for arrays that do not overlap.
    fn get(&mut self, g: &mut Func, v: V, deep: u32) -> V {
        if let Some(&n) = self.map.get(&v) { return n; }
        let f = self.was.f;
        let o = &f.ops[v as usize];
        let again = match o {
            Op::PtrAdd(..) | Op::CI(_) | Op::CF(_) | Op::Str(_) => true,
            o => o.pure() && deep < AGAIN && !self.was.left.contains(&v),
        };
        let n = if again {
            let mut o = o.clone();
            o.map(&mut |x| self.get(g, x, deep + 1));
            let n = g.val(o, f.ty[v as usize]); self.ins.push(n); n
        } else { let n = g.val(Op::Param, carrier(f, v)); self.given.push(v); g.params.push(n); n };
        self.map.insert(v, n); n
    }
}

/// The function that does up to `fuel` turns of a loop. It returns 0 if it handed back, with the next values of the loop
/// in the state, or 1 + the number of the exit, with what that passes and what is read after the loop. Its
/// parameters: those of the loop, the fuel, and the values that come back in the second result.
fn outline(was: &Before, n: &Nest, name: String, area: usize) -> (Func, Vec<V>) {
    let f = was.f;
    let mut g = Func::new(&name, Some(P::I32));
    g.engine = true;
    let types: Vec<P> = f.blocks[n.h].params.iter().map(|&p| f.ty[p as usize]).collect();
    let first = fresh(&mut g, &types);
    let fuel = g.val(Op::Param, P::I64);
    g.params = first.clone(); g.params.push(fuel);
    let here = g.val(Op::Here, P::Bool);
    let order: Vec<B> = rpo(f).into_iter().filter(|b| n.body.contains(b)).collect();
    let mut w = Bring { was, map: HashMap::new(), ins: vec![here], given: vec![] };
    let mut to: HashMap<B, B> = HashMap::new();
    for &b in &order {
        for &v in f.blocks[b].params.iter().chain(&f.blocks[b].ins) { let x = g.val(Op::Param, f.ty[v as usize]); w.map.insert(v, x); }
        let d = f.blocks[b].depth - (f.blocks[n.h].depth - 1);
        to.insert(b, block(&mut g, vec![], d));
    }
    // Handing back, and each exit, from the block that `to` names.
    let keep = |g: &mut Func, w: &mut Bring, args: &[V], types: &[P], code: i64, outs: &[V]| -> B {
        let vals: Vec<(V, P)> = outs.iter().map(|&v| (w.map[&v], carrier(f, v))).collect();
        let mut at = begin(g, area, vec![], 0);
        for (k, (&x, &t)) in args.iter().zip(types).enumerate() { at.save(FLAGS + k, x, t); }
        for (&v, (x, t)) in outs.iter().zip(vals) { at.save(FLAGS + slot(f, n) + index(n, v), x, t); }
        let c = at.put(Op::CI(code), P::I32);
        let b = at.b; g.blocks[b].term = Term::Ret(Some(c)); b
    };
    let leave = |g: &mut Func, w: &mut Bring, e: usize, args: &[V]| -> B {
        let (src, _, t, _) = &n.exits[e];
        let types: Vec<P> = f.blocks[*t].params.iter().map(|&p| f.ty[p as usize]).collect();
        let outs: Vec<V> = n.outs.iter().copied().filter(|v| dominates(&was.dom, was.home[v], *src)).collect();
        keep(g, w, args, &types, e as i64 + 1, &outs)
    };
    let mut left = None;
    let mut turn = None;
    if n.count.is_none() {
        // Counts turns down in a parameter of its own, tested in a block that every way round goes through.
        let p = g.val(Op::Param, P::I64); left = Some(p);
        let ps = fresh(&mut g, &types);
        let b = block(&mut g, ps.clone(), 1);
        turn = Some((b, ps));
    }
    for &b in &order {
        let bl = &f.blocks[b];
        let mut at = vec![];
        for &v in &bl.ins {
            let mut o = f.ops[v as usize].clone();
            o.map(&mut |x| w.get(&mut g, x, 0));
            let x = w.map[&v]; g.ops[x as usize] = o; at.push(x);
            if let Some(m) = f.free.get(&v) { let m = *w.map.get(m).unwrap_or(&here); g.free.insert(x, m); }
        }
        let mut term = bl.term.clone();
        term.map(&mut |x| w.get(&mut g, x, 0));
        let nb = to[&b];
        g.blocks[nb].params = bl.params.iter().map(|p| w.map[p]).collect();
        g.blocks[nb].ins = at;
        let mut k = 0;
        let mut aim = |g: &mut Func, w: &mut Bring, s: &mut B, a: &mut Vec<V>| {
            let side = k; k += 1;
            if let Some(e) = n.exits.iter().position(|e| (e.0, e.1) == (b, side)) {
                // The end of a counted loop is made below.
                if n.count.as_ref().is_some_and(|c| c.latch == b) { return; }
                *s = leave(g, w, e, a); a.clear();
            } else if let (true, Some((t, _))) = (*s == n.h, &turn) { *s = *t } else { *s = to[s] }
        };
        match &mut term { Term::Jmp(s, a) => aim(&mut g, &mut w, s, a), Term::Br(_, s, a, e, ea) => { aim(&mut g, &mut w, s, a); aim(&mut g, &mut w, e, ea) } _ => {} }
        if let Some(c) = n.count.as_ref().filter(|c| c.latch == b) {
            // Goes on up to the nearer of the bound and where the fuel ends, `stop`. That needs no counter in the
            // loop. Any `stop` that is not beyond the bound is right, because the bound itself is asked after it. So
            // it does not matter that the product can wrap, or that the step can lead away from the bound: as
            // unsigned numbers, what is below the distance to the bound does not pass it.
            let (next, step, bound) = (w.map[&c.next], w.get(&mut g, c.step, 0), w.get(&mut g, c.bound, 0));
            let (i, t) = (first[c.at], types[c.at]);
            let up = matches!(c.cc, CC::Lt | CC::Le | CC::B | CC::Be);
            let (low, high) = if up { (i, bound) } else { (bound, i) };
            let mut put = |o: Op, t: P| { let v = g.val(o, t); w.ins.push(v); v };
            let less = put(Op::Cmp(if matches!(c.cc, CC::Lt | CC::Le | CC::Gt | CC::Ge) { CC::Lt } else { CC::B }, low, high), P::Bool);
            let far = put(Op::Bin(BO::Sub, high, low), P::U64); // exact as an unsigned number if `less`
            let speed = if up { step } else { let zero = put(Op::CI(0), P::I64); put(Op::Bin(BO::Sub, zero, step), P::I64) };
            let reach = put(Op::Bin(BO::Mul, fuel, speed), P::I64);
            let some = put(Op::Cmp(CC::B, reach, far), P::Bool);
            let near = put(Op::Bin(if up { BO::Add } else { BO::Sub }, i, reach), t);
            // A loop that tests at its end may begin at or beyond the bound.
            let both = put(Op::Bin(BO::And, less, some), P::Bool);
            let stop = put(Op::Sel(both, near, bound), t);
            let go = g.val(Op::Cmp(c.cc, next, stop), P::Bool);
            g.blocks[nb].ins.push(go);
            let Term::Br(_, _, args, _, ea) = term else { unreachable!() };
            let e = n.exits.iter().position(|e| e.0 == b).expect("a counted loop has an end");
            // What the loop leaves goes through parameters, as the vectoriser expects.
            let (ps, es) = (fresh(&mut g, &types), { let ts: Vec<P> = n.exits[e].3.iter().zip(&f.blocks[n.exits[e].2].params).map(|(_, &p)| f.ty[p as usize]).collect(); fresh(&mut g, &ts) });
            let back = keep(&mut g, &mut w, &ps, &types, 0, &[]);
            let end = leave(&mut g, &mut w, e, &es);
            let more = g.val(Op::Cmp(c.cc, ps[c.at], bound), P::Bool);
            let out = block(&mut g, [ps, es].concat(), 0);
            g.blocks[out].ins.push(more);
            g.blocks[out].term = Term::Br(more, back, vec![], end, vec![]);
            term = Term::Br(go, to[&n.h], args.clone(), out, [args, ea].concat());
        }
        g.blocks[nb].term = term;
    }
    let mut enter = first;
    if let (Some(p), Some((b, ps))) = (left, turn) {
        g.blocks[to[&n.h]].params.push(p);
        enter.push(fuel);
        let one = g.val(Op::CI(1), P::I64);
        let less = g.val(Op::Bin(BO::Sub, p, one), P::I64);
        let back = keep(&mut g, &mut w, &ps, &types, 0, &[]);
        let zero = g.val(Op::CI(0), P::I64);
        let more = g.val(Op::Cmp(CC::Ne, less, zero), P::Bool);
        g.blocks[b].ins = vec![one, less, zero, more];
        let mut args = ps; args.push(less);
        g.blocks[b].term = Term::Br(more, to[&n.h], args, back, vec![]);
    }
    g.blocks[0].ins = w.ins;
    g.blocks[0].term = Term::Jmp(to[&n.h], enter);
    (g, w.given)
}
/// Where in the state the values read after the loop begin: behind what is passed on.
fn slot(f: &Func, n: &Nest) -> usize { n.exits.iter().map(|e| e.3.len()).max().unwrap_or(0).max(f.blocks[n.h].params.len()) }
fn index(n: &Nest, v: V) -> usize { n.outs.iter().position(|&x| x == v).expect("a value read after the loop") }

/// Puts calls of function `call.0` in the place of loop `l`, and for a loop with others inside keeps the loop too.
#[allow(clippy::too_many_arguments)]
fn replace(f: &mut Func, was: &Before, nests: &[Nest], l: usize, call: (usize, &[V]), area: usize, pace: Pace, now: &mut [HashSet<B>], name: &mut HashMap<V, V>, origin: &mut HashMap<(B, usize), (B, usize)>) {
    let n = &nests[l];
    let old = was.f;
    let depth = old.blocks[n.h].depth;
    let types: Vec<P> = old.blocks[n.h].params.iter().map(|&p| old.ty[p as usize]).collect();
    let inside = now[l].clone();
    let from = f.blocks.len();
    // What is read after the loop now comes from the state.
    let before: Vec<V> = n.outs.iter().map(|v| *name.get(v).unwrap_or(v)).collect();
    let after: Vec<V> = n.outs.iter().map(|&v| { let t = carrier(old, v); f.val(Op::Nop, t) }).collect();
    let sub: HashMap<V, V> = before.iter().copied().zip(after.iter().copied()).collect();
    for b in 0..from { if !inside.contains(&b) {
        let mut m = |x: V| *sub.get(&x).unwrap_or(&x);
        for v in f.blocks[b].ins.clone() { f.ops[v as usize].map(&mut m); }
        f.blocks[b].term.map(&mut m);
    } }
    name.extend(n.outs.iter().copied().zip(after.iter().copied()));
    // The ways out, as they are now, in the numbering of the new function.
    let mut ways: Vec<(B, usize, B, Vec<V>)> = vec![(0, 0, 0, vec![]); n.exits.len()];
    for &b in &inside { for (k, (s, a)) in f.blocks[b].term.succ().into_iter().enumerate() { if !inside.contains(&s) {
        let key = *origin.get(&(b, k)).unwrap_or(&(b, k));
        ways[n.exits.iter().position(|e| (e.0, e.1) == key).expect("a way out that the old loop had")] = (b, k, s, a.clone());
    } } }

    // drive(values, fuel): calls, and goes round with what came back.
    let ps = fresh(f, &types); let fuel = f.val(Op::Param, P::I64);
    let drive = block(f, [&ps[..], &[fuel]].concat(), depth);
    let args = [&ps[..], &[fuel], &call.1.iter().map(|v| *name.get(v).unwrap_or(v)).collect::<Vec<_>>()].concat();
    let code = f.val(Op::Call(call.0, args), P::I32);
    let zero = f.val(Op::CI(0), P::I32);
    let handed = f.val(Op::Cmp(CC::Eq, code, zero), P::Bool);
    f.blocks[drive].ins = vec![code, zero, handed];
    let mut at = begin(f, area, vec![], depth);
    let round = at.b;
    let next: Vec<V> = types.iter().enumerate().map(|(k, &t)| at.read(FLAGS + k, t)).collect();
    let long = at.ci(if n.leaf { pace.long } else { pace.long_nest });
    let long = at.put(Op::Cmp(CC::Ge, fuel, long), P::Bool);
    for &m in n.around.iter().filter(|&&m| nests[m].take) { let d = nests[m].around.len(); let x = at.read(d, P::Bool); let x = at.put(Op::Bin(BO::Or, x, long), P::Bool); at.save(d, x, P::Bool); }
    let most = at.ci(MOST); let more = at.put(Op::Cmp(CC::Lt, fuel, most), P::Bool);
    let twice = at.put(Op::Bin(BO::Add, fuel, fuel), P::I64);
    let twice = at.put(Op::Sel(more, twice, fuel), P::I64);
    f.blocks[round].term = Term::Jmp(drive, [next, vec![twice]].concat());

    // leave(exit): reads what the loop left and goes on where that exit leads.
    let which = f.val(Op::Param, P::I32);
    let leave = begin(f, area, vec![which], depth - 1).b;
    f.blocks[drive].term = Term::Br(handed, round, vec![], leave, vec![code]);
    for (k, &v) in after.iter().enumerate() {
        let t = f.ty[v as usize];
        let mut at = At { area: f.blocks[leave].ins[0], f, b: leave };
        let i = at.index(FLAGS + slot(old, n) + k, t);
        let area = at.area; at.f.ops[v as usize] = Op::Load(area, i); at.f.blocks[leave].ins.push(v);
    }
    let mut ask = leave;
    for (e, (_, _, t, _)) in ways.iter().enumerate() {
        let types: Vec<P> = f.blocks[*t].params.iter().map(|&p| f.ty[p as usize]).collect();
        assert_eq!(types.len(), n.exits[e].3.len(), "a way out passes what it passed in the old loop");
        let mut at = begin(f, area, vec![], depth - 1);
        let args = types.iter().enumerate().map(|(k, &t)| at.read(FLAGS + k, t)).collect();
        let go = at.b;
        f.blocks[go].term = Term::Jmp(*t, args);
        origin.insert((go, 0), (n.exits[e].0, n.exits[e].1));
        if e + 1 == ways.len() { f.blocks[ask].term = Term::Jmp(go, vec![]); break; }
        let mut at = At { area: 0, f, b: ask };
        let c = at.put(Op::CI(e as i64 + 1), P::I32); let c = at.put(Op::Cmp(CC::Eq, which, c), P::Bool);
        let other = block(f, vec![], depth - 1);
        f.blocks[ask].term = Term::Br(c, go, vec![], other, vec![]); ask = other;
    }
    // A loop without a way out only comes back to be called again.
    if ways.is_empty() { f.blocks[drive].term = Term::Jmp(round, vec![]); }

    // The ways in. They keep their arguments, because loops around this one still count them.
    let aim = |f: &mut Func, b: B, to: B| match &mut f.blocks[b].term {
        Term::Jmp(t, _) => if *t == n.h { *t = to },
        Term::Br(_, t, _, e, _) => { if *t == n.h { *t = to } if *e == n.h { *e = to } }
        _ => {}
    };
    let ps = fresh(f, &types);
    if n.leaf {
        let mut at = begin(f, area, ps.clone(), depth - 1); let fuel = at.ci(n.start); let enter = at.b;
        f.blocks[enter].term = Term::Jmp(drive, [ps, vec![fuel]].concat());
        for b in (0..from).filter(|b| !inside.contains(b)) { aim(f, b, enter); }
        for &b in &inside { f.blocks[b] = Block::default(); }
    } else {
        // step(values): one turn here, with a clear flag. turn(values): what to do with the rest.
        let flag = n.around.len();
        let mut at = begin(f, area, ps.clone(), depth); let no = at.ci(0); at.save(flag, no, P::Bool); let step = at.b;
        f.blocks[step].term = Term::Jmp(n.h, ps);
        let ps = fresh(f, &types);
        let mut at = begin(f, area, ps.clone(), depth); let long = at.read(flag, P::Bool); let fuel = at.ci(n.start); let turn = at.b;
        f.blocks[turn].term = Term::Br(long, step, ps.clone(), drive, [ps, vec![fuel]].concat());
        for b in 0..from { aim(f, b, if inside.contains(&b) { turn } else { step }); }
        for (e, (b, k, t, args)) in ways.iter().enumerate() {
            let types: Vec<P> = f.blocks[*t].params.iter().map(|&p| f.ty[p as usize]).collect();
            let mut at = begin(f, area, vec![], depth - 1);
            for (k, (&x, &t)) in args.iter().zip(&types).enumerate() { at.save(FLAGS + k, x, t); }
            for (k, v) in n.outs.iter().enumerate() { if dominates(&was.dom, was.home[v], n.exits[e].0) { let t = at.f.ty[after[k] as usize]; at.save(FLAGS + slot(old, n) + k, before[k], t); } }
            let c = at.put(Op::CI(e as i64 + 1), P::I32); let out = at.b;
            f.blocks[out].term = Term::Jmp(leave, vec![c]);
            match &mut f.blocks[*b].term { Term::Jmp(t, a) => { *t = out; a.clear() } Term::Br(_, t, a, s, ea) => if *k == 0 { *t = out; a.clear() } else { *s = out; ea.clear() }, _ => unreachable!() }
        }
    }
    for &m in &n.around {
        if n.leaf { now[m].retain(|b| !inside.contains(b)); }
        now[m].extend(from..f.blocks.len());
    }
}

/// Gives the loops of functions that run a few times functions of their own. Returns the changed functions.
pub fn run(fns: &mut Vec<Func>, strs: &mut Vec<Vec<u8>>, pace: Pace) -> Vec<usize> {
    let mut changed = vec![];
    let area = strs.len();
    let mut size = 0;
    for (i, _) in brief(fns).into_iter().enumerate().filter(|x| x.1) {
        let old = fns[i].clone();
        let order = rpo(&old);
        let home = order.iter().flat_map(|&b| old.blocks[b].params.iter().chain(&old.blocks[b].ins).map(move |&v| (v, b))).collect();
        let mut was = Before { f: &old, dom: idoms(&old, &order), home, left: HashSet::new() };
        let nests = survey(&was, pace);
        was.left = nests.iter().filter(|n| n.take).flat_map(|n| n.outs.iter().copied()).collect();
        if !nests.iter().any(|n| n.take) { continue; }
        changed.push(i);
        // What changes while the loops are replaced, from the inside out: the blocks of each, the value that now
        // stands for one of the old function, and the old way out that a new one stands for.
        let mut now: Vec<HashSet<B>> = nests.iter().map(|n| n.body.clone()).collect();
        let mut name: HashMap<V, V> = HashMap::new();
        let mut origin: HashMap<(B, usize), (B, usize)> = HashMap::new();
        for (l, n) in nests.iter().enumerate().filter(|x| x.1.take) {
            let (g, given) = outline(&was, n, format!("{}.loop{l}", old.name), area);
            size = size.max(FLAGS + slot(&old, n) + n.outs.len());
            if g.params.len() > MANY * 2 { continue; }
            let id = fns.len(); fns.push(g);
            replace(&mut fns[i], &was, &nests, l, (id, &given), area, pace, &mut now, &mut name, &mut origin);
            changed.push(id);
        }
    }
    if size > 0 { strs.push(vec![0; size * 8]); }
    changed
}

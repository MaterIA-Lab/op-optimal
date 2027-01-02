//! Turns the branches of an innermost loop into selections, so that the vectoriser can compute it.
//!
//! Both sides of every `if` are computed and the condition chooses between their results. That is only
//! done when the loop is vectorised afterwards: a predictable branch costs less than the work it skips,
//! so a loop that stays scalar keeps its branches (notes/design/if-conversion.md).
//!
//! What moves in front of its condition must be safe to do when the condition is false:
//! - Arithmetic is: it cannot trap, and a meaningless result is not chosen. Division can trap.
//! - A load is, if `sema` proved its index without the condition (`Func::free`).
//! - A store under the same rule becomes "load, choose, store". Arrays belong to one thread.
//! - Checks, calls and anything with an effect never move; such a loop is left alone.
use crate::ir::*;
use crate::opt::{dominates, idoms, loops, preds, preheader, rewrite, root, rpo};
use crate::skip::Skip;
use crate::vec::{self, Join, Link};
use std::collections::{HashMap, HashSet};

/// Instructions that may be copied for blocks that several branches lead to (`a || b`, `continue`).
const COPIES: usize = 48;
/// Values that one loop may need to be rewritten as a sum of choices.
const PIECES: usize = 400;

/// `tidy` cleans up a function after its branches are gone. `all` takes every branch that can be taken,
/// also where that is slower: it is for finding compiler bugs.
pub fn run(f: &mut Func, all: bool, tidy: impl Fn(&mut Func)) {
    let mut list = loops(f);
    for at in 0..list.len() {
        let (h, body) = list[at].clone();
        if body.len() == 1 || list.iter().any(|(i, _)| *i != h && body.contains(i)) { continue; }
        let stays = |&v: &V| matches!(f.ops[v as usize], Op::Call(..) | Op::Rt(..) | Op::Check(..) | Op::OvBin(..));
        if body.iter().any(|&b| f.blocks[b].ins.iter().any(stays)) { continue; }
        let before = preheader(f, &mut list, at);
        let Some(alone) = Alone::new(f, h, &body, before) else { continue };
        let flat = |mut g: Func| -> Option<Func> {
            if !straighten(&mut g, h, body.clone()) { return None; }
            // The marks have served.
            let ins = std::mem::take(&mut g.blocks[h].ins);
            g.blocks[h].ins = ins.into_iter().filter(|&v| g.ops[v as usize] != Op::Here).collect();
            tidy(&mut g);
            if !matches!(g.blocks[h].term, Term::Br(_, t, ..) if t == h) { return None; }
            if ended(&mut g, h) { tidy(&mut g); }
            if choose_terms(&mut g, h) { tidy(&mut g); }
            overwritten(&mut g, h);
            Some(g)
        };
        let Some(mut g) = flat(alone.f.clone()) else { continue };
        let least = way(f, h, &body, 0.25, f64::min);
        let fits = vec::fits(&g, h);
        let mut rare = false;
        match fits {
            Some((lane, turns, skip)) => {
                let wide = f64::max(g.blocks[h].ins.iter().map(|&v| cycles(&g, v, Some(lane))).sum(), waiting(&g, &g.blocks[h].ins, lane, &|_| false));
                let lanes = 32.0 / lane as f64;
                if wide > WORSE * least * lanes {
                    // Too much work to do always, but perhaps not if a vector may jump over it.
                    rare = skip.is_some_and(|s: Skip| s.pays(lanes, way(f, h, &body, 0.0, f64::min), way(f, h, &body, 0.0, f64::max)));
                    if !all && !rare { continue; }
                }
                // The turns left over are done one by one. If that would cost much more than the branches
                // did, they keep the branches.
                let one: f64 = g.blocks[h].ins.iter().map(|&v| cycles(&g, v, None)).sum();
                if one > least + SPARE {
                    let mut two = alone.f.clone();
                    if !split(&mut two, h, &body, turns) { continue; }
                    match flat(two) { Some(two) if vec::fits(&two, h).is_some() => g = two, _ => continue }
                }
            }
            None => if !all { continue; }
        }
        alone.put_back(f, g, before, &body);
        if rare { f.rare.insert(h); }
    }
}

/// A loop taken out of its function, so that a trial costs what the loop is long and not what the
/// function is. Block 0 leads to it. Behind it, one block reads what the rest of the function reads.
struct Alone { f: Func, exit: B, args: Vec<V>, live: Vec<V>, known: Vec<V> }
impl Alone {
    fn new(f: &Func, h: B, body: &HashSet<B>, before: B) -> Option<Alone> {
        // One way out, at the end of a turn.
        let outs: Vec<(B, Vec<V>)> = body.iter().flat_map(|&b| f.blocks[b].term.succ()).filter(|(s, _)| !body.contains(s)).map(|(s, a)| (s, a.clone())).collect();
        let [(exit, args)] = &outs[..] else { return None };
        let made: HashSet<V> = body.iter().flat_map(|&b| f.blocks[b].params.iter().chain(&f.blocks[b].ins)).copied().collect();
        let mut live = args.clone();
        for (b, o) in f.blocks.iter().enumerate() { if !body.contains(&b) { live.extend(o.term.uses()); for &v in &o.ins { live.extend(f.ops[v as usize].uses()); } } }
        live.retain(|v| made.contains(v)); live.sort(); live.dedup();
        let blocks = f.blocks.iter().enumerate().map(|(b, o)| if body.contains(&b) { o.clone() } else { Block::default() }).collect();
        let mut g = Func { name: f.name.clone(), params: vec![], blocks, ops: f.ops.clone(), ty: f.ty.clone(), lanes: f.lanes.clone(), ret: None, free: f.free.clone(), rare: f.rare.clone(), engine: f.engine };
        let Term::Jmp(_, first) = f.blocks[before].term.clone() else { unreachable!("a preheader only leads to its loop") };
        // The constants that the loop reads come along, so that equal ones are found to be equal.
        let mut known: Vec<V> = body.iter().flat_map(|&b| f.blocks[b].ins.iter().flat_map(|&v| f.ops[v as usize].uses()).chain(f.blocks[b].term.uses())).chain(first.iter().copied()).collect();
        known.retain(|v| !made.contains(v) && matches!(f.ops[*v as usize], Op::CI(_) | Op::CF(_))); known.sort(); known.dedup();
        let depth = f.blocks[h].depth.saturating_sub(1);
        g.blocks[0] = Block { params: vec![], ins: known.clone(), term: Term::Jmp(h, first), depth };
        let out = g.blocks.len();
        let ps: Vec<V> = live.iter().map(|&v| g.val(Op::Param, f.ty[v as usize])).collect();
        // A call to no function keeps the values alive.
        let read = g.val(Op::Call(usize::MAX, ps.clone()), P::Bool);
        g.blocks.push(Block { params: ps, ins: vec![read], term: Term::Ret(None), depth });
        for &b in body { match &mut g.blocks[b].term { Term::Jmp(s, a) => if s == exit { *s = out; *a = live.clone(); }, Term::Br(_, s, a, e, ea) => { if s == exit { *s = out; *a = live.clone(); } if e == exit { *e = out; *ea = live.clone(); } } _ => {} } }
        Some(Alone { f: g, exit: *exit, args: args.clone(), live, known })
    }
    /// Puts the changed loop `g` in place of the blocks `body` of `f`, which are entered from `before`.
    fn put_back(self, f: &mut Func, mut g: Func, before: B, body: &HashSet<B>) {
        let base = f.blocks.len();
        // The block `out` may have become the end of another one.
        let end = (0..g.blocks.len()).find(|&b| matches!(g.blocks[b].term, Term::Ret(_))).expect("a way out");
        let Op::Call(_, now) = g.ops[g.blocks[end].ins.pop().unwrap() as usize].clone() else { unreachable!() };
        let now: HashMap<V, V> = self.live.into_iter().zip(now).collect();
        let mut of = |v: V| *now.get(&v).unwrap_or(&v);
        g.blocks[end].term = Term::Jmp(self.exit, self.args.into_iter().map(&mut of).collect());
        // The passes may have changed instructions outside that they knew nothing about: keep the old ones.
        for b in (0..base).filter(|b| !body.contains(b)) {
            for &v in &f.blocks[b].ins { let mut o = f.ops[v as usize].clone(); o.map(&mut of); g.ops[v as usize] = o; }
            f.blocks[b].term.map(&mut of);
        }
        (f.ops, f.ty, f.lanes, f.free) = (g.ops, g.ty, g.lanes, g.free);
        let first = std::mem::take(&mut g.blocks[0]);
        f.blocks[before].ins.extend(first.ins.into_iter().filter(|v| !self.known.contains(v)));
        f.blocks[before].term = first.term;
        for (b, o) in g.blocks.into_iter().enumerate() { if b >= base { f.blocks.push(o); } else if body.contains(&b) { f.blocks[b] = o; } }
    }
}

/// The condition of the loop is false wherever the loop has ended. Tests behind the loop that compare the
/// same values have become that condition. Returns whether there were any.
fn ended(f: &mut Func, h: B) -> bool {
    let Term::Br(c, ..) = f.blocks[h].term else { return false };
    let reads = |f: &Func, b: B| b != h && (f.blocks[b].term.uses().contains(&c) || f.blocks[b].ins.iter().any(|&v| f.ops[v as usize].uses().contains(&c)));
    let outside: Vec<B> = (0..f.blocks.len()).filter(|&b| reads(f, b)).collect();
    if outside.is_empty() || !f.blocks[h].ins.contains(&c) { return false; }
    let no = f.val(Op::CI(0), P::Bool);
    f.blocks[0].ins.insert(0, no);
    for b in outside {
        for v in f.blocks[b].ins.clone() { f.ops[v as usize].map(&mut |x| if x == c { no } else { x }); }
        f.blocks[b].term.map(&mut |x| if x == c { no } else { x });
    }
    true
}

/// How much slower than the shortest way through the branches the vector loop may be, by the estimate
/// below. That way is the best case for the branches: always taken, and always predicted.
const WORSE: f64 = 1.1;
/// Cycles that a turn of the scalar loop may cost more than that.
const SPARE: f64 = 1.0;
/// Cycles that an instruction adds to a long loop, by how many of its kind a current x86-64 core starts
/// per cycle: one scalar, or one vector with lanes of some bytes. Checked against measured break-even
/// points (notes/design/if-conversion.md).
pub fn cycles(f: &Func, v: V, lane: Option<i64>) -> f64 {
    let double = f.ty[v as usize].size() == 8;
    let plain = if lane.is_some() { 1.0 / 3.0 } else { 0.25 };
    match f.ops[v as usize] {
        Op::CI(_) | Op::CF(_) | Op::Here | Op::Nop => 0.0,
        Op::Bin(BO::FDiv, ..) => match (lane, double) { (None, _) => 4.0, (_, true) => 8.0, _ => 5.0 },
        Op::Un(UO::Sqrt, _) => match (lane, double) { (None, true) => 6.0, (None, _) => 3.0, (_, true) => 12.0, _ => 6.0 },
        Op::Bin(BO::DivS | BO::DivU | BO::RemS | BO::RemU, ..) => 6.0,
        Op::Bin(BO::Mul | BO::Mul32, ..) if lane.is_some_and(|l| l >= 4) => 1.0,
        Op::Sel(..) if lane.is_some() => 1.0,
        // Elements narrower than the lane are widened and packed.
        Op::Load(..) if lane.is_some_and(|l| f.ty[v as usize].size() < l) => 2.0 * plain,
        Op::Store(p, ..) if lane.is_some_and(|l| p.size() < l) => 4.0 * plain,
        _ => plain,
    }
}
/// Instructions that can wait for their operands at a time. Measured with long chains of 8-bit and 16-bit
/// lanes, which took as long as 120 to 190 would.
const WINDOW: f64 = 140.0;
/// The cycles of a turn that is mostly waiting: each instruction of a long chain waits for the one before,
/// and only so many turns overlap. `free`: what becomes no instruction.
pub fn waiting(f: &Func, ins: &[V], lane: i64, free: &dyn Fn(V) -> bool) -> f64 {
    let mut ready: HashMap<V, f64> = HashMap::new();
    let mut count = 0.0;
    for &v in ins {
        let o = &f.ops[v as usize];
        let takes = match o {
            Op::CI(_) | Op::CF(_) => continue,
            _ if free(v) => 0.0,
            Op::Bin(BO::FDiv, ..) => 12.0, Op::Un(UO::Sqrt, _) => 16.0,
            Op::Bin(BO::Mul | BO::Mul32, ..) => if lane >= 4 { 10.0 } else { 5.0 },
            Op::Bin(BO::FAdd | BO::FSub | BO::FMul | BO::FMin | BO::FMax | BO::FAddR | BO::FMulR, ..) | Op::Load(..) => 4.0,
            _ => 1.0,
        };
        if takes > 0.0 { count += 1.0; }
        let at = o.uses().iter().filter_map(|u| ready.get(u)).fold(0.0, |a: f64, &b| a.max(b));
        ready.insert(v, at + takes);
    }
    count * ready.values().fold(0.0, |a: f64, &b| a.max(b)) / WINDOW
}
/// The cycles of the shortest way through the loop, or of the longest: `pick` chooses at every branch, which
/// costs `jump`. Against loops that jump over work nothing is counted for it, because the processor joins it
/// with the comparison before it.
fn way(f: &Func, h: B, body: &HashSet<B>, jump: f64, pick: fn(f64, f64) -> f64) -> f64 {
    let order = rpo(f);
    let mut to: HashMap<B, f64> = HashMap::new();
    for &b in order.iter().rev().filter(|b| body.contains(b)) {
        let own: f64 = f.blocks[b].ins.iter().map(|&v| cycles(f, v, None)).sum::<f64>() + jump * matches!(f.blocks[b].term, Term::Br(..)) as u32 as f64;
        let rest = f.blocks[b].term.succ().iter().filter(|(s, _)| *s != h && body.contains(s)).filter_map(|(s, _)| to.get(s).copied()).reduce(pick);
        to.insert(b, own + rest.unwrap_or(0.0));
    }
    to[&h]
}

/// Puts a copy of the loop behind it, for what is left after a multiple of `turns` turns, which is all
/// that the loop itself still does. False, with nothing changed, if it is not a counted loop.
fn split(f: &mut Func, h: B, body: &HashSet<B>, turns: i64) -> bool {
    let Some(&latch) = body.iter().find(|&&b| f.blocks[b].term.succ().iter().any(|(s, _)| *s == h)) else { return false };
    let Term::Br(c, t, ta, exit, ea) = f.blocks[latch].term.clone() else { return false };
    let Op::Cmp(CC::Lt, nx, bound) = f.ops[c as usize] else { return false };
    let Op::Bin(BO::Add, iv, one) = f.ops[nx as usize] else { return false };
    let Some(at) = f.blocks[h].params.iter().position(|&p| p == iv) else { return false };
    let mut list: Vec<B> = body.iter().copied().collect(); list.sort();
    let made: HashSet<V> = list.iter().flat_map(|&b| f.blocks[b].params.iter().chain(&f.blocks[b].ins)).copied().collect();
    if t != h || body.contains(&exit) || ta[at] != nx || !matches!(f.ops[one as usize], Op::CI(1)) || made.contains(&bound) { return false; }
    let (depth, base) = (f.blocks[h].depth, f.blocks.len());

    // The copy. Its marks stay behind: nothing will be moved in it.
    let mut new: HashMap<V, V> = HashMap::new();
    for v in list.iter().flat_map(|&b| f.blocks[b].params.iter().chain(&f.blocks[b].ins)).copied().collect::<Vec<_>>() { let n = f.val(f.ops[v as usize].clone(), f.ty[v as usize]); new.insert(v, n); }
    let of = |x: V| *new.get(&x).unwrap_or(&x);
    for &n in new.values() { f.ops[n as usize].map(&mut |x| of(x)); }
    let place: HashMap<B, B> = list.iter().enumerate().map(|(k, &b)| (b, base + k)).collect();
    let (enter, between, out) = (base + list.len(), base + list.len() + 1, base + list.len() + 2);
    for &b in &list {
        let mut n = f.blocks[b].clone();
        n.params.iter_mut().for_each(|v| *v = of(*v));
        n.ins = n.ins.into_iter().filter(|&v| f.ops[v as usize] != Op::Here).map(of).collect();
        n.term.map(&mut |x| of(x));
        match &mut n.term { Term::Jmp(s, _) => *s = *place.get(s).unwrap_or(s), Term::Br(_, s, _, e, _) => { *s = *place.get(s).unwrap_or(s); *e = *place.get(e).unwrap_or(e) } _ => {} }
        f.blocks.push(n);
    }

    // Two ways lead out now, so what is read outside becomes a parameter of the block where they meet.
    let mut seen: Vec<V> = ea.clone();
    for b in (0..base).filter(|b| !body.contains(b)) { seen.extend(f.blocks[b].term.uses()); for &v in &f.blocks[b].ins { seen.extend(f.ops[v as usize].uses()); } }
    seen.retain(|v| made.contains(v)); seen.sort(); seen.dedup();
    let last: HashMap<V, V> = seen.iter().map(|&v| { let t = f.ty[v as usize]; (v, f.val(Op::Param, t)) }).collect();
    let end = |x: V| *last.get(&x).unwrap_or(&x);
    for b in (0..base).filter(|b| !body.contains(b)) {
        for v in f.blocks[b].ins.clone() { f.ops[v as usize].map(&mut |x| end(x)); }
        f.blocks[b].term.map(&mut |x| end(x));
        match &mut f.blocks[b].term { Term::Jmp(s, _) => if *s == h { *s = enter }, Term::Br(_, s, _, e, _) => { if *s == h { *s = enter } if *e == h { *e = enter } } _ => {} }
    }
    let o = place[&h];
    let first: Vec<V> = f.blocks[h].params.clone().into_iter().map(|p| { let t = f.ty[p as usize]; f.val(Op::Param, t) }).collect();
    let (from, ty) = (first[at], f.ty[iv as usize]);
    // `left` is exact read as unsigned if there is a turn to do. Without one, the old loop decides.
    let left = f.val(Op::Bin(BO::Sub, bound, from), ty);
    let k = f.val(Op::CI(-turns), ty);
    let whole = f.val(Op::Bin(BO::And, left, k), ty);
    let limit = f.val(Op::Bin(BO::Add, from, whole), ty);
    let (under, zero) = (f.val(Op::Cmp(CC::Lt, from, bound), P::Bool), f.val(Op::CI(0), ty));
    let some = f.val(Op::Cmp(CC::Ne, whole, zero), P::Bool);
    let both = f.val(Op::Bin(BO::And, under, some), P::Bool);
    f.blocks.push(Block { params: first.clone(), ins: vec![left, k, whole, limit, under, zero, some, both], term: Term::Br(both, h, first.clone(), o, first), depth: depth - 1 });
    let more = f.val(Op::Cmp(CC::Lt, nx, bound), P::Bool);
    f.blocks.push(Block { params: vec![], ins: vec![more], term: Term::Br(more, o, ta.clone(), out, seen.clone()), depth: depth - 1 });
    f.blocks.push(Block { params: seen.iter().map(|&v| last[&v]).collect(), ins: vec![], term: Term::Jmp(exit, ea.iter().map(|&v| end(v)).collect()), depth: depth - 1 });
    let again = f.val(Op::Cmp(CC::Lt, nx, limit), P::Bool);
    f.blocks[latch].ins.push(again);
    f.blocks[latch].term = Term::Br(again, h, ta, between, vec![]);
    let Term::Br(_, _, _, e, a) = &mut f.blocks[place[&latch]].term else { unreachable!() };
    (*e, *a) = (out, seen.iter().map(|&v| of(v)).collect());
    true
}

/// Removes the marks, which nothing after this pass needs.
pub fn unmark(f: &mut Func) {
    f.free.clear();
    for b in 0..f.blocks.len() { let ins = std::mem::take(&mut f.blocks[b].ins); f.blocks[b].ins = ins.into_iter().filter(|&v| f.ops[v as usize] != Op::Here).collect(); }
}

/// Makes the loop one block. Returns false, with `f` half changed, if it cannot be done.
fn straighten(f: &mut Func, h: B, mut body: HashSet<B>) -> bool {
    let mut copies = COPIES;
    loop {
        let order = rpo(f);
        let ps = preds(f, &order);
        let inside: Vec<B> = order.iter().copied().filter(|b| body.contains(b)).collect();
        // The only way round and the only way out must be the same test at the end.
        let ends: Vec<B> = inside.iter().copied().filter(|&b| f.blocks[b].term.succ().iter().any(|(s, _)| *s == h || !body.contains(s))).collect();
        let &[latch] = &ends[..] else { return false };
        if latch == h { return inside.len() == 1; }
        // A block with one way in, from a jump, continues the block before it.
        if let Some((b, t, a)) = inside.iter().find_map(|&b| match &f.blocks[b].term { Term::Jmp(t, a) if *t != h && body.contains(t) && ps[*t].len() == 1 => Some((b, *t, a.clone())), _ => None }) {
            let n = std::mem::take(&mut f.blocks[t]);
            f.blocks[b].ins.extend(n.ins); f.blocks[b].term = n.term;
            rewrite(f, &n.params.into_iter().zip(a).collect());
            body.remove(&t);
            continue;
        }
        let d = idoms(f, &order);
        let mut marks: HashMap<V, B> = HashMap::new();
        for &b in &order { for &v in &f.blocks[b].ins { if f.ops[v as usize] == Op::Here { marks.insert(v, b); } } }
        // Where a side of the branch at the end of `a` leads, if all of it can be done before the branch.
        let side = |s: B, a: B| -> Option<B> {
            let Term::Jmp(j, _) = &f.blocks[s].term else { return None };
            let free = |v: V| f.free.get(&v).and_then(|m| marks.get(m)).is_some_and(|&m| dominates(&d, m, a));
            let may = |&v: &V| match &f.ops[v as usize] {
                Op::Load(..) | Op::Store(..) => free(v),
                Op::Bin(BO::DivS | BO::DivU | BO::RemS | BO::RemU, _, y) => matches!(f.ops[*y as usize], Op::CI(c) if c != 0 && c != -1),
                Op::Here => true,
                o => o.pure(),
            };
            (s != h && ps[s].len() == 1 && f.blocks[s].ins.iter().all(may)).then_some(*j)
        };
        // Innermost branches come last in the order.
        let hit = inside.iter().rev().filter(|&&a| a != latch).find_map(|&a| {
            let Term::Br(_, x, _, y, _) = f.blocks[a].term else { return None };
            let (sx, sy) = (side(x, a), side(y, a));
            if x == y { Some((a, x, false, false)) } else if sx == Some(y) { Some((a, y, true, false)) } else if sy == Some(x) { Some((a, x, false, true)) }
            else if sx.is_some() && sx == sy { sx.map(|j| (a, j, true, true)) } else { None }
        });
        if let Some((a, j, first, second)) = hit {
            let Term::Br(c, x, mut xa, y, mut ya) = f.blocks[a].term.clone() else { unreachable!() };
            if first { xa = absorb(f, a, x, xa, c, true); body.remove(&x); }
            if second { ya = absorb(f, a, y, ya, c, false); body.remove(&y); }
            let mut out = vec![];
            let types: Vec<P> = f.blocks[j].params.iter().map(|&p| f.ty[p as usize]).collect();
            let args = xa.iter().zip(&ya).zip(types).map(|((&x, &y), t)| choose(f, &mut out, c, x, y, t)).collect();
            f.blocks[a].ins.extend(out);
            f.blocks[a].term = Term::Jmp(j, args);
            continue;
        }
        // Several branches lead to the same block: each gets a copy of its own. Nothing but the block
        // itself reads the values it makes, because another way leads to where it goes.
        let Some(&s) = inside.iter().find(|&&s| s != h && ps[s].len() > 1 && matches!(f.blocks[s].term, Term::Jmp(..))) else { return false };
        let size = f.blocks[s].ins.len() + 1;
        let from: HashSet<B> = ps[s].iter().copied().collect();
        let mut from: Vec<B> = from.into_iter().collect(); from.sort();
        if size * (ps[s].len() - 1) > copies { return false; }
        copies -= size * (ps[s].len() - 1);
        let mut kept = false;
        for q in from {
            let mut t = f.blocks[q].term.clone();
            let mut own = |f: &mut Func, to: &mut B, a: &mut Vec<V>| if *to == s { if kept { *to = copy(f, s, a); body.insert(*to); a.clear(); } kept = true; };
            match &mut t { Term::Jmp(x, a) => own(f, x, a), Term::Br(_, x, a, y, b) => { own(f, x, a); own(f, y, b) } _ => {} }
            f.blocks[q].term = t;
        }
    }
}

/// A copy of block `s` for one way in, which passes `args`.
fn copy(f: &mut Func, s: B, args: &[V]) -> B {
    let b = f.blocks[s].clone();
    let mut new: HashMap<V, V> = b.params.iter().copied().zip(args.iter().copied()).collect();
    let mut ins = vec![];
    for v in b.ins {
        let mut o = f.ops[v as usize].clone();
        // A mark belongs to its place. What refers to it stays behind the branch in the copy.
        if o == Op::Here { continue; }
        o.map(&mut |x| *new.get(&x).unwrap_or(&x));
        let n = f.val(o, f.ty[v as usize]);
        if let Some(&m) = f.free.get(&v) { f.free.insert(n, m); }
        new.insert(v, n); ins.push(n);
    }
    let mut term = b.term;
    term.map(&mut |x| *new.get(&x).unwrap_or(&x));
    f.blocks.push(Block { params: vec![], ins, term, depth: b.depth });
    f.blocks.len() - 1
}

/// Moves the block `s`, one side of the branch on `c` at the end of `a`, in front of the branch.
/// Returns what it passes on.
fn absorb(f: &mut Func, a: B, s: B, args: Vec<V>, c: V, when: bool) -> Vec<V> {
    let b = std::mem::take(&mut f.blocks[s]);
    let sub: HashMap<V, V> = b.params.into_iter().zip(args).collect();
    rewrite(f, &sub);
    let mut out = vec![];
    for v in b.ins {
        match f.ops[v as usize] {
            // It was only reached behind the branch, so it says nothing in front of it.
            Op::Here => {}
            Op::Store(p, base, i, x) => {
                let old = f.val(Op::Load(base, i), p); out.push(old);
                if let Some(&m) = f.free.get(&v) { f.free.insert(old, m); }
                let n = if when { choose(f, &mut out, c, x, old, p) } else { choose(f, &mut out, c, old, x, p) };
                f.ops[v as usize] = Op::Store(p, base, i, n); out.push(v);
            }
            _ => out.push(v),
        }
    }
    f.blocks[a].ins.extend(out);
    let Term::Jmp(_, args) = b.term else { unreachable!() };
    args.into_iter().map(|v| { let mut v = v; while let Some(&n) = sub.get(&v) { v = n; } v }).collect()
}

/// Conditions that one choice may be split into. Variables that are used twice could double it each time.
const PARTS: usize = 32;
/// What is left of `left` after counting the conditions that `c` is made of; None if there are more.
fn parts(f: &Func, c: V, left: usize) -> Option<usize> {
    let left = left.checked_sub(1)?;
    match f.ops[c as usize] { Op::Sel(a, p, q) => parts(f, q, parts(f, p, parts(f, a, left)?)?), Op::Bin(BO::Xor, a, _) | Op::Cmp(_, a, _) if f.ty[a as usize] == P::Bool => parts(f, a, left), _ => Some(left) }
}

/// `c ? x : y` of type `t`. A condition made of others becomes one choice for each.
fn choose(f: &mut Func, out: &mut Vec<V>, c: V, x: V, y: V, t: P) -> V {
    if x == y { return x; }
    let bit = |v: V| match f.ops[v as usize] { Op::CI(k) => Some(k != 0), _ => None };
    let truth = |v: V| f.ty[v as usize] == P::Bool;
    match f.ops[c as usize] {
        Op::CI(k) => return if k != 0 { x } else { y },
        // `!a`, in the two forms it takes.
        Op::Bin(BO::Xor, a, k) if truth(a) && bit(k) == Some(true) => return choose(f, out, a, y, x, t),
        Op::Cmp(CC::Eq, a, k) if truth(a) && bit(k) == Some(false) => return choose(f, out, a, y, x, t),
        Op::Cmp(CC::Ne, a, k) if truth(a) && bit(k) == Some(false) => return choose(f, out, a, x, y, t),
        // `a && b` and `a || b` kept in a variable.
        Op::Sel(a, p, q) if (bit(p).is_some() || bit(q).is_some()) && parts(f, c, PARTS).is_some() => { let (p, q) = (choose(f, out, p, x, y, t), choose(f, out, q, x, y, t)); return choose(f, out, a, p, q, t); }
        _ => {}
    }
    // The same choice made before.
    let x = match f.ops[x as usize] { Op::Sel(k, a, _) if k == c => a, _ => x };
    let y = match f.ops[y as usize] { Op::Sel(k, _, b) if k == c => b, _ => y };
    if x == y { return x; }
    let v = f.val(Op::Sel(c, x, y), t); out.push(v); v
}

/// Drops stores whose element the same turn writes again before anything reads the array.
fn overwritten(f: &mut Func, h: B) {
    let mut later: HashSet<(V, V, P)> = HashSet::new();
    let mut ins = std::mem::take(&mut f.blocks[h].ins);
    ins.reverse();
    ins.retain(|&v| match f.ops[v as usize] {
        Op::Store(p, b, i, _) => later.insert((b, i, p)),
        Op::Load(b, _) => { let r = root(f, b); later.retain(|k| root(f, k.0) != r); true }
        _ => true,
    });
    ins.reverse();
    f.blocks[h].ins = ins;
}

/// `if c { s = s + x; }` is now `s = c ? s + x : s`. Rewrites it as `s = s + (c ? x : 0)`, the form in
/// which a vector can keep partial results, and the same for the other operations that `vec::link`
/// knows, each with the value that changes nothing. Returns whether anything changed.
fn choose_terms(f: &mut Func, h: B) -> bool {
    let bl = f.blocks[h].clone();
    let Term::Br(_, _, ta, ..) = &bl.term else { return false };
    let mut changed = HashMap::new();
    for (&p, &next) in bl.params.iter().zip(ta) {
        let t = f.ty[p as usize];
        if next == p || changed.contains_key(&next) || !(t.int() || t.float()) { continue; }
        let mut from: HashSet<V> = HashSet::from([p]);
        for &v in &bl.ins { if f.ops[v as usize].uses().iter().any(|u| from.contains(u)) { from.insert(v); } }
        let mut r = Terms { f, p, t, from, op: None, chosen: false, out: vec![], lines: HashMap::new(), left: PIECES };
        let Some(new) = r.rebuild(next) else { continue };
        if !r.chosen { continue; }
        let out = r.out;
        f.blocks[h].ins.extend(out);
        changed.insert(next, new);
    }
    if changed.is_empty() { return false; }
    // The two are equal, so whoever reads the value the loop hands over may read the new one.
    for (b, o) in f.blocks.iter_mut().enumerate() {
        o.term.map(&mut |x| *changed.get(&x).unwrap_or(&x));
        if b != h { for &v in &o.ins { f.ops[v as usize].map(&mut |x| *changed.get(&x).unwrap_or(&x)); } }
    }
    true
}

/// Something to combine into a carried value: for sums, whether it is subtracted.
type Term1 = (bool, V);
struct Terms<'a> { f: &'a mut Func, p: V, t: P, from: HashSet<V>, op: Option<Join>, chosen: bool, out: Vec<V>, lines: HashMap<V, Vec<V>>, left: usize }
impl Terms<'_> {
    fn put(&mut self, o: Op, t: P) -> V { let v = self.f.val(o, t); self.out.push(v); v }
    /// How `v` follows from an earlier value that comes from the parameter: that value and the term.
    fn link(&mut self, v: V) -> Option<(V, Option<Term1>)> {
        self.left = self.left.checked_sub(1)?;
        match vec::link(self.f, v, self.t)? {
            Link::Same(a) => Some((a, None)),
            Link::Join { op, minus, a, b, .. } => {
                if self.op.is_some_and(|o| o != op) { return None; }
                self.op = Some(op);
                match (self.from.contains(&a), self.from.contains(&b)) { (true, false) => Some((a, Some((minus, b)))), (false, true) if !minus => Some((b, Some((false, a)))), _ => None }
            }
        }
    }
    /// A choice between two values that both come from the parameter.
    fn choice(&self, v: V) -> Option<(V, V, V)> {
        let Op::Sel(c, a, b) = self.f.ops[v as usize] else { return None };
        (vec::link(self.f, v, self.t).is_none() && !self.from.contains(&c) && self.from.contains(&a) && self.from.contains(&b)).then_some((c, a, b))
    }
    /// The values from `v` back to the parameter that every choice on the way goes through.
    fn line(&mut self, v: V) -> Option<Vec<V>> {
        if let Some(l) = self.lines.get(&v) { return Some(l.clone()); }
        let mut l = vec![v];
        if v != self.p { let q = if let Some((_, a, b)) = self.choice(v) { self.meet(a, b)? } else { self.link(v)?.0 }; l.extend(self.line(q)?); }
        self.lines.insert(v, l.clone());
        Some(l)
    }
    fn meet(&mut self, a: V, b: V) -> Option<V> { let (x, y) = (self.line(a)?, self.line(b)?); x.into_iter().find(|v| y.contains(v)) }
    /// What has to be combined into `q` to get `v`; None inside if nothing.
    fn since(&mut self, v: V, q: V) -> Option<Option<Term1>> {
        if v == q { return Some(None); }
        if let Some((c, a, b)) = self.choice(v) {
            let (x, y) = (self.since(a, q)?, self.since(b, q)?);
            return Some(self.either(c, x, y)?);
        }
        let (a, x) = self.link(v)?;
        let d = self.since(a, q)?;
        Some(match (d, x) { (d, None) => d, (None, x) => x, (Some(d), Some(x)) => Some(self.both(d, x)) })
    }
    fn both(&mut self, d: Term1, x: Term1) -> Term1 {
        let t = self.t;
        match self.op.unwrap() {
            Join::Op(BO::Add) => match (d.0, x.0) {
                (a, b) if a == b => (a, self.put(Op::Bin(if t == P::U32 { BO::Add32 } else { BO::Add }, d.1, x.1), t)),
                (a, _) => { let (p, m) = if a { (x.1, d.1) } else { (d.1, x.1) }; (false, self.put(Op::Bin(if t == P::U32 { BO::Sub32 } else { BO::Sub }, p, m), t)) }
            },
            Join::Op(o) => (false, self.put(Op::Bin(if o == BO::Mul && t == P::U32 { BO::Mul32 } else { o }, d.1, x.1), t)),
            Join::Best(cc) => { let k = self.put(Op::Cmp(cc, d.1, x.1), P::Bool); (false, self.put(Op::Sel(k, d.1, x.1), t)) }
        }
    }
    /// The term that is `x` if `c`, and otherwise `y`; a missing one is the value that changes nothing.
    fn either(&mut self, c: V, x: Option<Term1>, y: Option<Term1>) -> Option<Option<Term1>> {
        let t = self.t;
        let (minus, x, y) = match (x, y) {
            (None, None) => return Some(None),
            (Some(a), Some(b)) if a.0 != b.0 => {
                let z = self.put(Op::CI(0), t);
                let o = if t == P::U32 { BO::Sub32 } else { BO::Sub };
                let [a, b] = [a, b].map(|d| if d.0 { self.put(Op::Bin(o, z, d.1), t) } else { d.1 });
                (false, Some(a), Some(b))
            }
            (a, b) => (a.or(b).unwrap().0, a.map(|d| d.1), b.map(|d| d.1)),
        };
        // 0 and 1 are numbers of every type, so the choice has the type of the other side.
        let small = !t.float() && matches!(self.op?, Join::Op(BO::Add | BO::Mul | BO::Or | BO::Xor));
        let ty = match (x, y) { (Some(v), None) | (None, Some(v)) if small && self.f.ty[v as usize].int() => self.f.ty[v as usize], _ => t };
        let none = if x.is_none() || y.is_none() { let o = vec::nothing(self.op?, t)?; Some(self.put(o, ty)) } else { None };
        let (x, y) = (x.or(none)?, y.or(none)?);
        let mut out = std::mem::take(&mut self.out);
        let v = choose(self.f, &mut out, c, x, y, ty);
        self.out = out;
        Some(Some((minus, v)))
    }
    /// `v` as a chain over the parameter, with every choice turned into a term.
    fn rebuild(&mut self, v: V) -> Option<V> {
        if v == self.p { return Some(v); }
        let (q, d) = if let Some((_, a, b)) = self.choice(v) {
            self.chosen = true;
            let q = self.meet(a, b)?;
            (q, self.since(v, q)?)
        } else { self.link(v)? };
        let r = self.rebuild(q)?;
        if r == q && !self.chosen { return Some(v); }
        let Some((minus, x)) = d else { return Some(r) };
        let t = self.t;
        Some(match self.op? {
            Join::Best(cc) => { let k = self.put(Op::Cmp(cc, r, x), P::Bool); self.put(Op::Sel(k, r, x), t) }
            Join::Op(o) => {
                let o = match (o, t) { (BO::Add, P::U32) => if minus { BO::Sub32 } else { BO::Add32 }, (BO::Mul, P::U32) => BO::Mul32, (BO::Add, _) if minus => BO::Sub, (o, _) => o };
                let n = self.put(Op::Bin(o, r, x), t);
                // The term of a wrapping sum may lie outside its type, as long as the sum is cut to it.
                if t.int() && t.size() < 8 && t != P::U32 && matches!(o, BO::Add | BO::Sub | BO::Mul) { self.put(Op::Un(UO::Wrap, n), t) } else { n }
            }
        })
    }
}

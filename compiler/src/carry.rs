//! Keeps in a register what a later turn of a loop would read back from memory.
//!
//! `a[i + 1]` of one turn is `a[i]` of the next, and what a turn stores in `w[i]` is what a later one
//! loads as `w[i - 2]`. If nothing else in the loop can write there, a new parameter of the loop hands
//! the value over and the later load goes away. What the first turns need is loaded before the loop.
//!
//! Runs after the vectoriser, which wants loops that carry nothing. See notes/design/carried-values.md.
use crate::ir::*;
use crate::opt::{dominates, idoms, loops, preds, preheader, rewrite, root, rpo};
use std::collections::{HashMap, HashSet};

/// The furthest turn a value is kept for.
const REACH: i128 = 4;
/// New parameters one loop may get. Each takes a register for the whole loop.
const ROOM: usize = 4;

/// `skip`: loops that only do the few turns a vector loop leaves over.
pub fn run(f: &mut Func, skip: &[B]) {
    let mut all = loops(f);
    for at in 0..all.len() { if !skip.contains(&all[at].0) { carry(f, &mut all, at); } }
}

/// The constant `c` for which `v` is `x + c`.
fn offset(f: &Func, v: V, x: V) -> Option<i64> {
    if v == x { return Some(0); }
    match f.ops[v as usize] { Op::Bin(BO::Add, a, k) if a == x => if let Op::CI(c) = f.ops[k as usize] { Some(c) } else { None }, _ => None }
}

/// Whether loading `v` back after storing it as a `t` gives the same register. The type of a constant
/// says nothing, and widening conversions are gone by now, so a 64-bit element may come from any integer.
fn survives(f: &Func, v: V, t: P) -> bool {
    let of = f.ty[v as usize];
    match f.ops[v as usize] { Op::CI(c) => t.int() && t.range().0 <= c as i128 && c as i128 <= t.range().1, _ => of == t || (t.int() && t.size() == 8 && of.int()) }
}

/// A load that can go: it reads at `counter + at` what the access `by` had as `value` `turns` turns ago.
struct Kept { load: V, by: V, value: V, counter: usize, at: i64, turns: usize }

fn carry(f: &mut Func, all: &mut [(B, HashSet<B>)], at: usize) {
    let (h, body) = all[at].clone();
    let order = rpo(f);
    if !order.contains(&h) { return; }
    let d = idoms(f, &order);
    let latches: Vec<B> = preds(f, &order)[h].iter().copied().filter(|b| body.contains(b)).collect();
    let [latch] = latches[..] else { return };
    let inside: HashSet<V> = body.iter().flat_map(|&b| f.blocks[b].params.iter().chain(&f.blocks[b].ins)).copied().collect();
    // Memory accesses, with whether they run on every turn that reaches the next one.
    let (mut stores, mut loads): (Vec<(V, bool)>, Vec<V>) = (vec![], vec![]);
    for &b in order.iter().filter(|b| body.contains(b)) { let every = dominates(&d, b, latch); for &v in &f.blocks[b].ins { match f.ops[v as usize] {
        Op::Store(..) | Op::VStore(..) => stores.push((v, every)),
        Op::Load(..) if every => loads.push(v),
        Op::Call(..) | Op::Rt(..) => return,
        _ => {}
    } } }
    // What certainly runs as soon as the loop is entered: nothing before it can stop the program.
    let sure: Vec<V> = f.blocks[h].ins.iter().copied().take_while(|&v| !matches!(f.ops[v as usize], Op::Check(..) | Op::OvBin(..))).collect();
    let back = f.blocks[latch].term.succ().into_iter().find(|(s, _)| *s == h).unwrap().1.clone();
    let step = |f: &Func, n: usize| offset(f, back[n], f.blocks[h].params[n]).filter(|s| *s != 0);

    let mut plan: Vec<Kept> = vec![];
    for &x in &sure {
        let Op::Load(base, ix) = f.ops[x as usize] else { continue };
        if inside.contains(&base) { continue; }
        let t = f.ty[x as usize];
        // Arrays with different roots never overlap.
        let writers: Vec<(V, bool)> = stores.iter().copied().filter(|(s, _)| match f.ops[*s as usize] { Op::Store(_, p, ..) | Op::VStore(_, p, ..) => root(f, p) == root(f, base), _ => unreachable!() }).collect();
        // The accesses that can hand over a value: every load if the loop never writes to the array,
        // otherwise its only store.
        let from: Vec<(V, V, V)> = match writers[..] {
            [] => loads.iter().filter_map(|&y| match f.ops[y as usize] { Op::Load(p, i) if p == base && f.ty[y as usize] == t => Some((y, i, y)), _ => None }).collect(),
            [(w, true)] => match f.ops[w as usize] {
                Op::Store(p, q, i, value) if q == base && p == t && survives(f, value, t) => vec![(w, i, value)],
                _ => vec![],
            },
            _ => vec![],
        };
        let mut best: Option<Kept> = None;
        for n in 0..f.blocks[h].params.len() {
            let iv = f.blocks[h].params[n];
            let (Some(c), Some(s)) = (offset(f, ix, iv), step(f, n)) else { continue };
            for &(by, i, value) in &from {
                let Some(c2) = offset(f, i, iv) else { continue };
                let gap = c2 as i128 - c as i128;
                if gap % s as i128 != 0 { continue; }
                let turns = gap / s as i128;
                // Over more than one turn, the elements in between are loaded too. They are inside the
                // array because both ends are, which needs both ends to be reached for certain.
                if !(1..=REACH).contains(&turns) || (turns > 1 && !sure.contains(&by)) { continue; }
                if best.as_ref().is_none_or(|b| (turns as usize) < b.turns) { best = Some(Kept { load: x, by, value, counter: n, at: c, turns: turns as usize }); }
            }
        }
        plan.extend(best);
    }
    if plan.is_empty() { return; }

    let pre = preheader(f, all, at);
    let Term::Jmp(_, start) = f.blocks[pre].term.clone() else { unreachable!() };
    let mut sub: HashMap<V, V> = HashMap::new();
    // For an access and a counter: the parameters that hold its value one turn later, two turns later, ...
    // Not for a value: two arrays may store the same one and still differ before the loop.
    let mut chains: HashMap<(V, usize), Vec<V>> = HashMap::new();
    let mut room = ROOM;
    for Kept { load, by, value, counter: n, at, turns } in plan {
        let chain = chains.entry((by, n)).or_default();
        if turns > chain.len() + room { continue; }
        let Op::Load(base, _) = f.ops[load as usize] else { unreachable!() };
        let (t, ti, s) = (f.ty[load as usize], f.ty[start[n] as usize], step(f, n).unwrap());
        for j in chain.len() + 1..=turns {
            // Entering turn m, this parameter holds what the load reads in turn m + turns - j.
            let c = f.val(Op::CI(at.wrapping_add((turns - j) as i64 * s)), ti);
            let i = f.val(Op::Bin(BO::Add, start[n], c), ti);
            let first = f.val(Op::Load(base, i), t);
            f.blocks[pre].ins.extend([c, i, first]);
            let q = f.val(Op::Param, t);
            let next = *chain.last().unwrap_or(&value);
            chain.push(q);
            f.blocks[h].params.push(q);
            for (b, v) in [(pre, first), (latch, next)] {
                match &mut f.blocks[b].term { Term::Jmp(_, a) => a.push(v), Term::Br(_, t, ta, e, ea) => { if *t == h { ta.push(v); } if *e == h { ea.push(v); } } _ => unreachable!() }
            }
            room -= 1;
        }
        sub.insert(load, chain[turns - 1]);
    }
    rewrite(f, &sub);
}

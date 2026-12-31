//! Scalar rewrites that prepare the program for x86-64: `andn`, common factors of bitwise
//! operations, and the order in which chains of one operation are combined.
//! Runs once, after every other optimisation. Every rule is an identity on 64-bit integers or on
//! the low bits that the operation keeps; floats are never touched. See notes/design/instruction-selection.md.
use crate::ir::*;
use crate::opt::{ci, loops, rpo};
use std::collections::{HashMap, HashSet};

pub fn run(f: &mut Func) {
    while combine(f) {}
    // The second round sees the arrival times that the first one produced.
    for _ in 0..2 { balance(f); }
}
fn uses(f: &Func, order: &[B]) -> Vec<u32> {
    let mut n = vec![0; f.ops.len()];
    for &b in order { for &v in &f.blocks[b].ins { for u in f.ops[v as usize].uses() { n[u as usize] += 1; } } for u in f.blocks[b].term.uses() { n[u as usize] += 1; } }
    n
}
/// The value with every bit of an unsigned type set, or -1 for the signed ones and 64 bits.
fn ones(t: P) -> i64 { match t { P::Bool => 1, P::U8 => 0xff, P::U16 => 0xffff, P::U32 => 0xffff_ffff, _ => -1 } }

/// A commutative operation with its constant, if any, second: the back end expects it there.
fn second(f: &Func, o: BO, x: V, y: V) -> Op { match (ci(f, x), ci(f, y)) { (Some(a), Some(b)) => crate::opt::fold_bin(o, a, b).map_or(Op::Bin(o, x, y), Op::CI), (Some(_), None) => Op::Bin(o, y, x), _ => Op::Bin(o, x, y) } }

fn combine(f: &mut Func) -> bool {
    let order = rpo(f);
    let mut n = uses(f, &order);
    let mut changed = false;
    for &b in &order {
        let mut i = 0;
        while i < f.blocks[b].ins.len() {
            let v = f.blocks[b].ins[i];
            let t = f.ty[v as usize];
            match f.ops[v as usize] {
                // (x ^ 11..1) & y = !x & y. The mask only needs to cover the bits y can have.
                Op::Bin(BO::And, p, q) => for (p, y) in [(p, q), (q, p)] {
                    let Op::Bin(BO::Xor, x, c) = f.ops[p as usize] else { continue };
                    if n[p as usize] == 1 && ci(f, y).is_none() && ci(f, c).is_some_and(|c| c == -1 || c == ones(f.ty[y as usize])) {
                        n[p as usize] = 0; n[c as usize] -= 1; f.ops[v as usize] = Op::Bin(BO::AndN, x, y); changed = true; break;
                    }
                },
                // (a & b) ^ (a & c) = a & (b ^ c), and the same with |.
                Op::Bin(o @ (BO::Xor | BO::Or), p, q) if p != q && n[p as usize] == 1 && n[q as usize] == 1 => {
                    let (Op::Bin(BO::And, a, b1), Op::Bin(BO::And, c, d)) = (&f.ops[p as usize], &f.ops[q as usize]) else { i += 1; continue };
                    let (a, b1, c, d) = (*a, *b1, *c, *d);
                    if let Some((s, x, y)) = [(a, c, b1, d), (a, d, b1, c), (b1, c, a, d), (b1, d, a, c)].iter().find(|m| m.0 == m.1).map(|m| (m.0, m.2, m.3)) {
                        let k = f.val(second(f, o, x, y), t); n.push(1); n[s as usize] -= 1;
                        (n[p as usize], n[q as usize]) = (0, 0);
                        f.ops[v as usize] = second(f, BO::And, s, k); f.blocks[b].ins.insert(i, k); i += 1; changed = true;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    if changed { crate::opt::clean(f); }
    changed
}

/// Rough latency in cycles; only the order of arrival matters.
fn latency(o: &Op) -> u32 {
    match o {
        Op::CI(_) | Op::CF(_) | Op::Param | Op::Str(_) => 0,
        Op::Load(..) | Op::VLoad(..) => 5,
        Op::Bin(BO::Mul | BO::Mul32, ..) => 3,
        Op::Bin(BO::DivS | BO::DivU | BO::RemS | BO::RemU, ..) => 20,
        Op::Bin(BO::MulHU | BO::FAdd | BO::FSub | BO::FMul | BO::FMin | BO::FMax, ..) | Op::FCmp(..) => 4,
        Op::Bin(BO::FDiv, ..) | Op::Un(UO::Sqrt, _) => 14,
        Op::Un(UO::IToF | UO::UToF | UO::FToI | UO::FToF | UO::BitsToF | UO::FToBits, _) => 4,
        _ => 1,
    }
}
/// When each value of `blocks` is ready. In a loop, after several turns, so that a value the
/// previous turn finished late counts as late. Everything from outside is ready at 0.
fn arrival(f: &Func, blocks: &[B], head: Option<B>) -> HashMap<V, u32> {
    let mut at: HashMap<V, u32> = HashMap::new();
    let mut from: HashMap<B, Vec<&Vec<V>>> = HashMap::new();
    for &q in blocks { for (s, a) in f.blocks[q].term.succ() { from.entry(s).or_default().push(a); } }
    let get = |at: &HashMap<V, u32>, v: V| at.get(&v).copied().unwrap_or(0);
    for turn in 0..if head.is_some() { 8 } else { 1 } {
        for &b in blocks {
            if Some(b) != head || turn > 0 {
                let mut new = vec![0; f.blocks[b].params.len()];
                for a in from.get(&b).into_iter().flatten() { for (n, v) in new.iter_mut().zip(*a) { *n = get(&at, *v).max(*n); } }
                for (p, n) in f.blocks[b].params.iter().zip(new) { at.insert(*p, n); }
            }
            for &v in &f.blocks[b].ins { let o = &f.ops[v as usize]; let t = o.uses().iter().map(|u| get(&at, *u)).max().unwrap_or(0) + latency(o); at.insert(v, t); }
        }
    }
    at
}
/// Rebuilds chains such as a + b + c + d so that what is ready first is combined first.
fn balance(f: &mut Func) {
    let order = rpo(f);
    let ls = loops(f);
    let mut groups: HashMap<Option<B>, Vec<B>> = HashMap::new();
    let mut heads = vec![];
    for &b in &order { let h = ls.iter().find(|(_, s)| s.contains(&b)).map(|l| l.0); if !groups.contains_key(&h) { heads.push(h); } groups.entry(h).or_default().push(b); }
    let n = uses(f, &order);
    let index: HashSet<V> = order.iter().flat_map(|&b| &f.blocks[b].ins).filter_map(|&v| match f.ops[v as usize] { Op::Load(_, i) | Op::Store(_, _, i, _) | Op::VLoad(_, i) | Op::VStore(_, _, i, _) => Some(i), _ => None }).collect();
    for h in heads {
        let at = arrival(f, &groups[&h], h);
        for &b in &groups[&h] { chains(f, b, &n, &index, &at); }
    }
}
fn chains(f: &mut Func, b: B, n: &[u32], index: &HashSet<V>, at: &HashMap<V, u32>) {
    let ins = f.blocks[b].ins.clone();
    let place: HashMap<V, usize> = ins.iter().enumerate().map(|(i, v)| (*v, i)).collect();
    let chain = |f: &Func, v: V| match f.ops[v as usize] { Op::Bin(o @ (BO::Add | BO::Mul | BO::And | BO::Or | BO::Xor | BO::Add32 | BO::Mul32), x, y) if f.lanes[v as usize] == 1 => Some((o, x, y)), _ => None };
    // Values that are only a step of a longer chain in this block.
    let mut step: HashSet<V> = HashSet::new();
    for &v in &ins { if let Some((o, x, y)) = chain(f, v) { for u in [x, y] { if n[u as usize] == 1 && place.contains_key(&u) && chain(f, u).is_some_and(|c| c.0 == o) { step.insert(u); } } } }
    let (mut gone, mut after): (HashSet<V>, HashMap<usize, Vec<V>>) = Default::default();
    for &v in &ins {
        let Some((o, ..)) = chain(f, v) else { continue };
        if step.contains(&v) { continue; }
        let (mut leaves, mut steps, mut todo) = (vec![], vec![], vec![v]);
        while let Some(x) = todo.pop() {
            if x != v && !step.contains(&x) { leaves.push(x); continue; }
            if x != v { steps.push(x); }
            let (_, p, q) = chain(f, x).unwrap(); todo.extend([q, p]);
        }
        // A constant added last to an index costs nothing: it is part of the address.
        if steps.is_empty() || (index.contains(&v) && leaves.iter().any(|&l| ci(f, l).is_some())) { continue; }
        let first = steps.iter().map(|s| place[s]).min().unwrap();
        // (ready at, order, value, position it is available from)
        let mut w: Vec<(u32, usize, V, usize)> = leaves.iter().enumerate().map(|(i, &l)| (at.get(&l).copied().unwrap_or(0), i, l, place.get(&l).copied().unwrap_or(0))).collect();
        let cost = latency(&f.ops[v as usize]);
        // Would the result be ready earlier? Decide before touching anything.
        let mut ts: Vec<u32> = w.iter().map(|x| x.0).collect();
        while ts.len() > 1 { ts.sort(); let t = ts[1] + cost; ts.drain(..2); ts.push(t); }
        if ts[0] >= at[&v] { continue; }
        let mut next = w.len();
        loop {
            w.sort();
            let (x, y) = (w[0], w[1]);
            if w.len() == 2 { f.ops[v as usize] = second(f, o, x.2, y.2); break; }
            // A partial sum may leave the range of the written type, so it does not claim that type.
            let t = match o { BO::Add | BO::Mul => P::I64, _ => f.ty[v as usize] };
            let k = f.val(second(f, o, x.2, y.2), t);
            let pos = x.3.max(y.3).max(first);
            after.entry(pos).or_default().push(k);
            w.drain(..2); w.push((x.0.max(y.0) + cost, next, k, pos)); next += 1;
        }
        gone.extend(steps);
    }
    if gone.is_empty() { return; }
    f.blocks[b].ins = ins.iter().enumerate().flat_map(|(i, v)| (!gone.contains(v)).then_some(*v).into_iter().chain(after.remove(&i).unwrap_or_default())).collect();
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The function with one block, evaluated on the given arguments.
    fn eval(f: &Func, args: &[i64]) -> i64 {
        let mut m: HashMap<V, i64> = f.params.iter().copied().zip(args.iter().copied()).collect();
        for &v in &f.blocks[0].ins { let x = match f.ops[v as usize] { Op::CI(c) => c, Op::Bin(o, a, b) => crate::opt::fold_bin(o, m[&a], m[&b]).unwrap(), _ => unreachable!() }; m.insert(v, x); }
        let Term::Ret(Some(r)) = f.blocks[0].term else { unreachable!() }; m[&r]
    }
    /// Random straight-line programs give the same answer before and after, and every value is
    /// defined before it is used (`eval` fails otherwise).
    #[test]
    fn rewrites_keep_the_value() {
        let mut s = 0x9E3779B97F4A7C15u64;
        let mut r = move |n: usize| { s ^= s << 13; s ^= s >> 7; s ^= s << 17; (s >> 20) as usize % n };
        let (mut andn, mut moved) = (0, 0);
        for _ in 0..20000 {
            let t = [P::U8, P::U32, P::I32, P::I64, P::U64][r(5)];
            let mut f = Func::new("t", Some(t));
            let mut vs: Vec<V> = (0..4).map(|_| f.val(Op::Param, t)).collect(); f.params = vs.clone();
            let k = f.val(Op::CI(ones(t)), t); f.blocks[0].ins.push(k); vs.push(k);
            let main = [BO::And, BO::Xor, BO::Or, BO::Add, BO::Mul, BO::Add32][r(if t == P::U32 { 6 } else { 5 })];
            for _ in 0..3 + r(10) {
                let o = if r(2) == 0 { main } else { [BO::And, BO::Xor, BO::Or][r(3)] };
                let pick = |r: &mut dyn FnMut(usize) -> usize| if r(2) == 0 { vs[vs.len() - 1] } else { vs[r(vs.len())] };
                let (a, b) = (pick(&mut r), pick(&mut r));
                let op = second(&f, o, a, b); let mut v = f.val(op, t); f.blocks[0].ins.push(v);
                // As the front end does: a wrapped result is cut to its type.
                if t.size() < 8 && matches!(o, BO::Add | BO::Mul) { let c = f.val(Op::CI(if t == P::I32 { 0xff } else { ones(t) }), t); v = f.val(Op::Bin(BO::And, v, c), t); f.blocks[0].ins.extend([c, v]); }
                vs.push(v);
            }
            f.blocks[0].term = Term::Ret(vs.last().copied());
            let mut g = f.clone(); run(&mut g);
            andn += g.blocks[0].ins.iter().any(|v| matches!(g.ops[*v as usize], Op::Bin(BO::AndN, ..))) as usize; moved += (g.ops.len() > f.ops.len()) as usize;
            for _ in 0..4 { let a: Vec<i64> = (0..4).map(|_| crate::opt::wrap_to([0, 1, -1, i64::MIN, i64::MAX, r(1 << 30) as i64 * 0x1_0000_1237][r(6)], t)).collect(); assert_eq!(eval(&f, &a), eval(&g, &a), "{}\n{}", f.dump(), g.dump()); }
            for &v in &g.blocks[0].ins { if let Op::Bin(_, a, b) = g.ops[v as usize] { assert!(ci(&g, a).is_none() || ci(&g, b).is_some(), "a constant became the first operand"); } }
        }
        assert!(andn > 200 && moved > 200, "the test reaches the rules: {andn} {moved}");
    }
}

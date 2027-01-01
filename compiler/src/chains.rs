//! Reorders chains of one associative operation so that the value that arrives last is used last.
//!
//! `a + b + c + d` written left to right makes `a` wait for three additions. If `a` is the value the
//! previous turn of the loop has just produced, that delay is paid on every turn. The operations here
//! (addition modulo 2^n, and, or, exclusive or) give the same bits in any order, so the order is
//! free. Floating point is never touched.
//!
//! Runs last, on scalar code only: the vectoriser wants the written order.
use crate::ir::*;
use crate::opt::rpo;
use std::collections::{HashMap, HashSet};

/// Operations whose result does not depend on grouping or order.
fn free(o: BO) -> bool { matches!(o, BO::Add | BO::Add32 | BO::And | BO::Or | BO::Xor) }
/// Cycles from operands to result on current x86-64 cores. Only the order they produce matters.
fn latency(o: &Op) -> u32 {
    match o {
        Op::Param | Op::CI(_) | Op::CF(_) | Op::Str(_) => 0,
        Op::Load(..) | Op::VLoad(..) => 5,
        Op::Bin(BO::Mul | BO::Mul32 | BO::MulHU, ..) => 3,
        Op::Bin(BO::DivS | BO::DivU | BO::RemS | BO::RemU, ..) => 15,
        Op::Bin(BO::FDiv, ..) | Op::Un(UO::Sqrt, _) => 14,
        Op::Bin(BO::FAdd | BO::FSub | BO::FMul | BO::FMin | BO::FMax | BO::FAddR | BO::FMulR, ..) | Op::Un(UO::IToF | UO::UToF | UO::FToI | UO::FToF, _) => 4,
        Op::Call(..) | Op::Rt(..) => 50,
        _ => 1,
    }
}

/// When each value is ready, if every instruction starts as soon as its operands are. Loops are
/// followed for a few turns, so a value carried round the loop arrives later than one that is not.
fn arrivals(f: &Func, order: &[B]) -> Vec<u32> {
    let mut at = vec![0u32; f.ops.len()];
    let follow = |at: &mut Vec<u32>, b: B| for &v in &f.blocks[b].ins { let o = &f.ops[v as usize]; at[v as usize] = o.uses().iter().map(|u| at[*u as usize]).max().unwrap_or(0) + latency(o); };
    for _ in 0..12 {
        for &b in order {
            follow(&mut at, b);
            for (s, a) in f.blocks[b].term.succ() {
                // Parameters are written at once: read every argument first.
                let new: Vec<u32> = a.iter().map(|v| at[*v as usize]).collect();
                for (p, n) in f.blocks[s].params.iter().zip(new) { at[*p as usize] = at[*p as usize].max(n); }
            }
        }
    }
    // The last turn left in the parameters what the next one starts with. Compare values of one turn.
    for &b in order { follow(&mut at, b); }
    at
}

/// The operands of the largest tree of `op` rooted at `v`. A node joins it only if nothing else uses
/// its value and it is computed in the same block.
fn leaves(f: &Func, v: V, op: BO, uses: &[u32], here: &HashSet<V>, out: &mut Vec<V>, inner: &mut Vec<V>) {
    let Op::Bin(_, a, b) = f.ops[v as usize] else { unreachable!() };
    for x in [a, b] {
        if uses[x as usize] == 1 && here.contains(&x) && matches!(f.ops[x as usize], Op::Bin(o, ..) if o == op) { inner.push(x); leaves(f, x, op, uses, here, out, inner); } else { out.push(x); }
    }
}

fn count(f: &Func, order: &[B]) -> Vec<u32> {
    let mut n = vec![0; f.ops.len()];
    for &b in order { for &v in &f.blocks[b].ins { for u in f.ops[v as usize].uses() { n[u as usize] += 1; } } for u in f.blocks[b].term.uses() { n[u as usize] += 1; } }
    n
}

/// Two of the values that are both `d` of a shared operand and something else: their positions
/// (the smaller first), the shared operand and the two others. The shared operand that arrives last wins.
fn shared(f: &Func, d: BO, xs: &[V], uses: &[u32], here: &HashSet<V>, at: &[u32]) -> Option<(usize, usize, V, V, V)> {
    // The search is quadratic; a longer chain is only put in order.
    if xs.len() > 64 { return None; }
    let part = |x: V| match f.ops[x as usize] { Op::Bin(o, a, b) if o == d && uses[x as usize] == 1 && here.contains(&x) => Some((a, b)), _ => None };
    let mut best: Option<(usize, usize, V, V, V)> = None;
    for j in 0..xs.len() { let Some((a, b)) = part(xs[j]) else { continue }; for i in 0..j {
        let Some((c, e)) = part(xs[i]) else { continue };
        for (k, p, l, q) in [(a, b, c, e), (a, b, e, c), (b, a, c, e), (b, a, e, c)] { if k == l && best.is_none_or(|x| at[k as usize] > at[x.2 as usize]) { best = Some((i, j, k, p, q)); } }
    } }
    best
}

/// `!x & y` is one instruction. `!x` is written `x ^ m`, where every bit `y` can have is in `m`.
fn and_not(f: &mut Func, order: &[B]) {
    for &b in order { for &v in &f.blocks[b].ins {
        let Op::Bin(BO::And, x, y) = f.ops[v as usize] else { continue };
        for (n, y) in [(x, y), (y, x)] {
            let (Op::Bin(BO::Xor, z, m), false) = (&f.ops[n as usize], matches!(f.ops[y as usize], Op::CI(_))) else { continue };
            let (z, t) = (*z, f.ty[y as usize]);
            if matches!(f.ops[*m as usize], Op::CI(m) if m == -1 || (!t.signed() && t.int() && m as i128 == t.range().1)) { f.ops[v as usize] = Op::Bin(BO::AndN, z, y); break; }
        }
    } }
}

/// The type of a new value made from `x` and `y`. And, or and exclusive or of two values of one type
/// stay in it; anything else is only known to be 64 bits. Value numbering keeps one constant for
/// every type that uses its value, so the type of a constant says nothing: only its value counts.
fn meet(f: &Func, op: BO, x: V, y: V) -> P {
    let ty = |v: V| f.ty[v as usize];
    let is = |v: V, t: P| match f.ops[v as usize] { Op::CI(c) => t.int() && t.range().0 <= c as i128 && c as i128 <= t.range().1, _ => ty(v) == t };
    let t = if matches!(f.ops[x as usize], Op::CI(_)) { ty(y) } else { ty(x) };
    match op { BO::Add32 => P::U32, BO::Add => P::I64, _ if is(x, t) && is(y, t) => t, _ => P::I64 }
}

pub fn run(f: &mut Func) {
    let order = rpo(f);
    and_not(f, &order);
    let mut at = arrivals(f, &order);
    let mut uses = count(f, &order);
    for &b in &order {
        // Users come after their operands, so walking backwards meets the root of each tree first.
        let ins = f.blocks[b].ins.clone();
        let mut here: HashSet<V> = ins.iter().copied().collect();
        let mut gone: HashSet<V> = HashSet::new();
        // New instructions go just before the root of their tree.
        let mut before: HashMap<V, Vec<V>> = HashMap::new();
        for &root in ins.iter().rev() {
            if gone.contains(&root) { continue; }
            let Op::Bin(op, ..) = f.ops[root as usize] else { continue };
            if !free(op) || f.lanes[root as usize] > 1 { continue; }
            let (mut todo, mut inner) = (vec![], vec![]);
            leaves(f, root, op, &uses, &here, &mut todo, &mut inner);
            // The dual operation distributes over this one: (a & b) ^ (a & c) is a & (b ^ c).
            let dual = match op { BO::And => Some(BO::Or), BO::Or | BO::Xor => Some(BO::And), _ => None };
            if todo.len() < 3 && !dual.is_some_and(|d| shared(f, d, &todo, &uses, &here, &at).is_some()) { continue; }
            // Addresses fold a constant only when it is added last.
            let last = if op == BO::Add { todo.iter().position(|&x| matches!(f.ops[x as usize], Op::CI(_))).map(|i| todo.remove(i)) } else { None };
            gone.extend(&inner);
            let mut make = |f: &mut Func, at: &mut Vec<u32>, here: &mut HashSet<V>, uses: &mut Vec<u32>, op: BO, x: V, y: V| {
                let both = match (&f.ops[x as usize], &f.ops[y as usize]) { (Op::CI(a), Op::CI(b)) => crate::opt::fold_bin(op, *a, *b), _ => None };
                let n = match both { Some(c) => f.val(Op::CI(c), P::I64), None => f.val(Op::Bin(op, x, y), meet(f, op, x, y)) };
                at.push(if both.is_some() { 0 } else { at[x as usize].max(at[y as usize]) + 1 }); uses.push(1);
                here.insert(n); before.entry(root).or_default().push(n);
                n
            };
            while let Some((i, j, k, p, q)) = dual.and_then(|d| shared(f, d, &todo, &uses, &here, &at)) {
                gone.extend([todo[i], todo[j]]);
                todo.remove(j); todo.remove(i);
                let n = make(f, &mut at, &mut here, &mut uses, op, p, q);
                let n = make(f, &mut at, &mut here, &mut uses, dual.unwrap(), k, n);
                todo.push(n);
            }
            if todo.len() == 1 && last.is_none() { f.ops[root as usize] = f.ops[todo[0] as usize].clone(); at[root as usize] = at[todo[0] as usize]; uses[todo[0] as usize] = 0; continue; }
            // Always joining the two values that arrive first gives the earliest possible result.
            let keep = if last.is_some() { 1 } else { 2 };
            while todo.len() > keep {
                let mut pick = |at: &Vec<u32>| { let i = (0..todo.len()).min_by_key(|&i| at[todo[i] as usize]).unwrap(); todo.remove(i) };
                let (x, y) = (pick(&at), pick(&at));
                let n = make(f, &mut at, &mut here, &mut uses, op, x, y); todo.push(n);
            }
            let (x, y) = (todo[0], last.unwrap_or_else(|| todo[1]));
            f.ops[root as usize] = Op::Bin(op, x, y);
            at[root as usize] = at[x as usize].max(at[y as usize]) + 1;
        }
        if before.is_empty() { continue; }
        f.blocks[b].ins = ins.into_iter().filter(|v| !gone.contains(v)).flat_map(|v| { let mut n = before.remove(&v).unwrap_or_default(); n.push(v); n }).collect();
    }
    and_not(f, &order);
}

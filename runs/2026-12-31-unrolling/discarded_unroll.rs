//! Unrolls innermost loops. EXPERIMENT: switches come from the environment.
use crate::ir::*;
use crate::opt::loops;
use std::collections::{HashMap, HashSet};

fn env(k: &str, d: i128) -> i128 { std::env::var(k).ok().and_then(|x| x.parse().ok()).unwrap_or(d) }

pub fn run(f: &mut Func) {
    if env("U_OFF", 0) == 1 { return; }
    for (h, body) in loops(f) { if body.len() == 1 { try_loop(f, h); } }
}

fn gcd(a: usize, b: usize) -> usize { if b == 0 { a } else { gcd(b, a % b) } }
/// After how many turns every parameter holds a value made since, or is back where it started.
fn period(params: &[V], args: &[V]) -> usize {
    let from: Vec<Option<usize>> = args.iter().map(|a| params.iter().position(|p| p == a)).collect();
    let mut all = 1;
    for j in 0..params.len() {
        if from.contains(&Some(j)) && { // not an end of a chain, unless it is on a cycle
            let (mut x, mut n) = (from[j], 1); while let Some(k) = x { if k == j || n > params.len() { break; } x = from[k]; n += 1; } x != Some(j) } { continue; }
        let (mut x, mut n) = (from[j], 1);
        while let Some(k) = x { if k == j || n > params.len() { break; } x = from[k]; n += 1; }
        all = all / gcd(all, n) * n;
        if all > 64 { return all; }
    }
    all
}

fn try_loop(f: &mut Func, h: B) -> Option<()> {
    let bl = f.blocks[h].clone();
    let Term::Br(c, t, ta, exit, ea) = &bl.term else { return None };
    if *t != h || *exit == h { return None; }
    let Op::Cmp(cc @ (CC::Lt | CC::Le), nx, bound) = f.ops[*c as usize] else { return None };
    let Op::Bin(BO::Add, iv, step) = f.ops[nx as usize] else { return None };
    let Op::CI(s) = f.ops[step as usize] else { return None };
    let p = bl.params.iter().position(|x| *x == iv)?;
    let inside: HashSet<V> = bl.ins.iter().chain(&bl.params).copied().collect();
    if s <= 0 || ta[p] != nx || inside.contains(&bound) { return None; }
    if bl.ins.iter().any(|&v| matches!(f.ops[v as usize], Op::Call(..) | Op::Rt(..))) { return None; }
    let vector = bl.ins.iter().any(|&v| f.lanes[v as usize] > 1);
    if vector { return None; }
    let real = bl.ins.iter().filter(|&&v| !matches!(f.ops[v as usize], Op::CI(_))).count();
    if std::env::var("U_SHOW").is_ok() { eprintln!("{} b{h}: {real} period {} params {}", f.name, period(&bl.params, ta), bl.params.len()); }
    if real > env("U_SMAX", 12) as usize || (env("U_CARRY", 1) == 1 && bl.params.len() < 2) { return None; }
    let u = env("U_SC", 4) as usize;
    let max = if vector { env("U_VMAX", 1000) } else { 256 } as usize;
    if u < 2 || u > 16 || bl.ins.len() * u > max { return None; }
    let tests = env("U_TESTS", 0) == 1;
    let d = bl.depth;
    let base = f.blocks.len();
    // How often the loop runs, if every way in starts the counter at the same constant.
    let mut starts: Vec<V> = vec![];
    for (b, o) in f.blocks.iter().enumerate() { if b != h { for (t, a) in o.term.succ() { if t == h { starts.push(a[p]); } } } }
    let ci = |v: V| if let Op::CI(c) = f.ops[v as usize] { Some(c as i128) } else { None };
    let turns = match (ci(bound), starts.first().and_then(|x| ci(*x))) {
        (Some(b), Some(a)) if starts.iter().all(|x| ci(*x) == Some(a)) => { let b = if cc == CC::Lt { b } else { b + 1 }; Some(((b - a + s as i128 - 1) / s as i128).max(1)) }
        _ => None,
    };
    if turns.is_some_and(|n| n < u as i128) { return None; }
    let (guard, main, rest, out) = (base, base + 1, base + 2, base + 3);
    // Values of the loop that are read after it arrive through the parameters of `out`.
    let mut escape: Vec<V> = vec![];
    let mut see = |v: V| if inside.contains(&v) && !escape.contains(&v) { escape.push(v) };
    for (b, o) in f.blocks.iter().enumerate() { if b != h { o.term.uses().into_iter().for_each(&mut see); for &v in &o.ins { f.ops[v as usize].uses().into_iter().for_each(&mut see); } } }
    ea.iter().copied().for_each(&mut see);
    let merged: Vec<V> = escape.iter().map(|&v| { let t = f.ty[v as usize]; let l = f.lanes[v as usize]; let n = f.val(Op::Param, t); f.lanes[n as usize] = l; n }).collect();
    let to: HashMap<V, V> = escape.iter().copied().zip(merged.iter().copied()).collect();
    let after = |v: V| *to.get(&v).unwrap_or(&v);
    for b in 0..base { if b != h { for v in f.blocks[b].ins.clone() { f.ops[v as usize].map(&mut |x| after(x)); } f.blocks[b].term.map(&mut |x| after(x)); } }
    for b in 0..base { if b != h { match &mut f.blocks[b].term { Term::Jmp(t, _) => if *t == h { *t = guard }, Term::Br(_, t, _, e, _) => { if *t == h { *t = guard } if *e == h { *e = guard } } _ => {} } } }
    let ty = f.ty[iv as usize];
    let like = |f: &mut Func| -> Vec<V> { bl.params.iter().map(|&x| { let t = f.ty[x as usize]; let l = f.lanes[x as usize]; let n = f.val(Op::Param, t); f.lanes[n as usize] = l; n }).collect() };
    let gp = like(f);
    let mp = like(f);
    let sub = (u as i64 - 1).checked_mul(s)?;
    let k = f.val(Op::CI(sub), ty);
    let lim = match f.ops[bound as usize] { Op::CI(b) => f.val(Op::CI(b.wrapping_sub(sub)), ty), _ => f.val(Op::Bin(BO::Sub, bound, k), ty) };
    let fits = f.val(Op::Cmp(CC::Le, lim, bound), P::Bool);
    let enter = f.val(Op::Cmp(cc, gp[p], lim), P::Bool);
    let both = f.val(Op::Bin(BO::And, fits, enter), P::Bool);
    let g = if turns.is_some() || tests { Term::Jmp(main, gp.clone()) } else { Term::Br(both, main, vec![], h, gp.clone()) };
    let g = if let Term::Br(c, m, _, h, a) = g { Term::Br(c, m, gp.clone(), h, a) } else { g };
    f.blocks.push(Block { params: gp, ins: vec![k, lim, fits, enter, both], term: g, depth: d - 1 });
    for _ in 0..3 { f.blocks.push(Block::default()); }
    let mut at: HashMap<V, V> = bl.params.iter().copied().zip(mp.iter().copied()).collect();
    let mut ins = vec![];
    let mut cur = main;
    // iv + constant, once each
    let mut offs: HashMap<i64, V> = HashMap::new();
    for turn in 0..u {
        let get = |x: V, at: &HashMap<V, V>| *at.get(&x).unwrap_or(&x);
        for &v in &bl.ins {
            if v == *c && !tests { continue; }
            let t = f.ty[v as usize]; let l = f.lanes[v as usize];
            let mut o = f.ops[v as usize].clone();
            if let Op::Bin(BO::Add, x, y) = o { if x == iv { if let Op::CI(c) = f.ops[y as usize] {
                let c = (turn as i64 * s).wrapping_add(c);
                let n = *offs.entry(c).or_insert_with(|| { let k = f.val(Op::CI(c), ty); let n = f.val(Op::Bin(BO::Add, mp[p], k), t); ins.extend([k, n]); n });
                at.insert(v, n); continue;
            } } }
            o.map(&mut |x| get(x, &at));
            let n = f.val(o, t); f.lanes[n as usize] = l; at.insert(v, n); ins.push(n);
        }
        let next: Vec<V> = ta.iter().map(|&a| get(a, &at)).collect();
        if turn + 1 == u {
            let outs: Vec<V> = escape.iter().map(|&a| get(a, &at)).collect();
            if tests {
                f.blocks[cur] = Block { params: if cur == main { mp.clone() } else { vec![] }, ins: std::mem::take(&mut ins), term: Term::Br(get(*c, &at), main, next, out, outs), depth: d };
            } else {
                let more = f.val(Op::Cmp(cc, next[p], lim), P::Bool); ins.push(more);
                f.blocks[main] = Block { params: mp.clone(), ins: std::mem::take(&mut ins), term: Term::Br(more, main, next.clone(), rest, vec![]), depth: d };
                let left = f.val(Op::Cmp(cc, next[p], bound), P::Bool);
                let term = match turns { Some(n) if n % u as i128 == 0 => Term::Jmp(out, outs), Some(_) => Term::Jmp(h, next), None => Term::Br(left, h, next, out, outs) };
                f.blocks[rest] = Block { params: vec![], ins: vec![left], term, depth: d - 1 };
            }
        } else {
            if tests {
                let outs: Vec<V> = escape.iter().map(|&a| get(a, &at)).collect();
                let nb = f.blocks.len(); f.blocks.push(Block::default());
                f.blocks[cur] = Block { params: if cur == main { mp.clone() } else { vec![] }, ins: std::mem::take(&mut ins), term: Term::Br(get(*c, &at), nb, vec![], out, outs), depth: d };
                cur = nb;
            }
            for (&q, n) in bl.params.iter().zip(next) { at.insert(q, n); }
        }
    }
    let ea = ea.iter().map(|&a| after(a)).collect();
    f.blocks[out] = Block { params: merged, ins: vec![], term: Term::Jmp(*exit, ea), depth: d - 1 };
    let Term::Br(_, _, _, e, a) = &mut f.blocks[h].term else { unreachable!() };
    (*e, *a) = (out, escape);
    if env("U_COLD", 1) == 1 { f.blocks[h].depth = d - 1; }
    Some(())
}

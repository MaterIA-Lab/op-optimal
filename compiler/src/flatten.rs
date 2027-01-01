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
use crate::opt::{dominates, idoms, loops, preds, rewrite, root, rpo};
use crate::vec::{self, Join, Link};
use std::collections::{HashMap, HashSet};

/// Instructions that may be copied for blocks that several branches lead to (`a || b`, `continue`).
const COPIES: usize = 48;
/// Values that one loop may need to be rewritten as a sum of choices.
const PIECES: usize = 400;

/// `tidy` cleans up a function after its branches are gone.
pub fn run(f: &mut Func, tidy: impl Fn(&mut Func)) {
    for (h, _) in loops(f) {
        // Another loop may have changed the blocks.
        let all = loops(f);
        let Some((_, body)) = all.iter().find(|l| l.0 == h) else { continue };
        if body.len() == 1 || all.iter().any(|(i, _)| *i != h && body.contains(i)) { continue; }
        let stays = |&v: &V| matches!(f.ops[v as usize], Op::Call(..) | Op::Rt(..) | Op::Check(..) | Op::OvBin(..));
        if body.iter().any(|&b| f.blocks[b].ins.iter().any(stays)) { continue; }
        let mut g = f.clone();
        if !straighten(&mut g, h, body.clone()) { continue; }
        unmark(&mut g);
        tidy(&mut g);
        if !matches!(g.blocks[h].term, Term::Br(_, t, ..) if t == h) { continue; }
        if choose_terms(&mut g, h) { tidy(&mut g); }
        overwritten(&mut g, h);
        if vec::fits(&g, h) { g.free = f.free.clone(); *f = g; }
    }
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
        Op::Sel(a, p, q) if bit(p).is_some() || bit(q).is_some() => { let (p, q) = (choose(f, out, p, x, y, t), choose(f, out, q, x, y, t)); return choose(f, out, a, p, q, t); }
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
        let mut r = Terms { f, p, t, from, op: None, chosen: false, out: vec![], left: PIECES };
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
struct Terms<'a> { f: &'a mut Func, p: V, t: P, from: HashSet<V>, op: Option<Join>, chosen: bool, out: Vec<V>, left: usize }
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
    fn line(&mut self, mut v: V) -> Option<Vec<V>> {
        let mut l = vec![v];
        while v != self.p {
            v = if let Some((_, a, b)) = self.choice(v) { self.meet(a, b)? } else { self.link(v)?.0 };
            l.push(v);
        }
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

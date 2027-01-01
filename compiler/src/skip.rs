//! Finds the part of a vector loop that only matters where some condition holds, so that a vector in
//! which it holds nowhere can jump over it (notes/design/skip-empty-vectors.md).
//!
//! Every value gets a *need*: a condition such that each lane where the value is read satisfies it. A
//! selection reads one side only where its condition holds, and the other only where it does not. A store
//! that writes back what it loaded, and a reduction that adds the value that changes nothing, can be left
//! out as well: their *change* says in which lanes they do more than that.
//!
//! For one condition `when`, the body is then split in three. `Head` runs always and finds `when`. `Work`
//! runs if `when` holds in some lane. `Tail` runs always, after it. What `Work` hands to `Tail` has a known
//! other value if it was skipped (`instead`), or is read by nobody in that case; `sound` checks the second.
use crate::flatten::{cycles, waiting};
use crate::ir::*;
use crate::opt::root;
use crate::vec::{nothing, Reduction};
use std::collections::{HashMap, HashSet};

/// Any of these, each of which is all of its comparisons with these answers. `vec![vec![]]` is always
/// true and `vec![]` never.
pub type Need = Vec<Vec<(V, bool)>>;
/// Longer conditions count as always true.
const LONGEST: usize = 6;

/// Simplifies, which also keeps equal conditions equal in most cases. A result may only ever be true more often.
fn tidy(mut n: Need) -> Need {
    for c in &mut n { c.sort(); c.dedup(); }
    n.retain(|c| !c.iter().any(|&(v, t)| t && c.contains(&(v, false))));
    loop {
        n.sort_by(|a, b| (a.len(), a).cmp(&(b.len(), b))); n.dedup();
        // `a || (a && b)` is `a`, and `a || (!a && b)` is `a || b`.
        let hit = (0..n.len()).find_map(|i| (0..n.len()).filter(|&j| j != i).find_map(|j| {
            if n[i].iter().all(|l| n[j].contains(l)) { return Some((j, None)); }
            n[i].iter().find(|&&(v, t)| n[j].contains(&(v, !t)) && n[i].iter().all(|l| *l == (v, t) || n[j].contains(l))).map(|&(v, t)| (j, Some((v, !t))))
        }));
        match hit { Some((j, None)) => { n.remove(j); } Some((j, Some(l))) => n[j].retain(|x| *x != l), None => break }
    }
    if n.len() > LONGEST || n.iter().any(|c| c.len() > LONGEST) { vec![vec![]] } else { n }
}
fn or(a: &Need, b: &Need) -> Need { tidy(a.iter().chain(b).cloned().collect()) }
fn and(a: &Need, c: V, t: bool) -> Need { tidy(a.iter().map(|x| { let mut x = x.clone(); x.push((c, t)); x }).collect()) }
/// Whether `b` holds wherever `a` does. May say no when it is true.
fn implies(a: &Need, b: &Need) -> bool { a.iter().all(|x| b.iter().any(|y| y.iter().all(|l| x.contains(l)))) }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place { Head, Work, Tail }
pub struct Skip {
    pub when: Need,
    /// Where each instruction of the body goes, and each term of each reduction.
    pub place: HashMap<V, Place>, pub terms: Vec<Vec<Place>>,
    /// What a selection in `Work` is equal to if that is skipped: a value of `Head`, or from outside.
    pub instead: HashMap<V, V>,
    /// Estimated cycles of `Work`, and of the rest, for one vector.
    pub work: f64, pub rest: f64,
    /// Cycles that jumping over `Work` saves for certain: without the time its instructions may wait for each other.
    pub sure: f64,
}

/// Cycles lost when the processor guesses a branch wrong.
pub const MISS: f64 = 16.0;
/// How much slower than its branches a loop may be by the estimate, at the worst share of elements. That
/// happens if the processor has learnt where the elements are, which takes the same answers many times over.
/// When they are new, no loop that this lets through was slower in our measurements. A limit of 1.1 would
/// leave square roots and divisions of `f64` scalar (notes/design/skip-empty-vectors.md).
const LIMIT: f64 = 1.5;
/// How often a condition may hold. Nothing in the program says it, so each of these must do.
const SHARES: [f64; 9] = [0.0, 0.01, 0.03, 0.05, 0.1, 0.2, 0.3, 0.5, 1.0];
/// Cycles of a branch on a condition that holds with probability `p`, independently each time.
fn guess(p: f64) -> f64 { MISS * p.min(1.0 - p) }
impl Skip {
    /// Cycles of one vector of `lanes` elements if a condition holds for a share `p` of them, in no order.
    /// `wrong`: the share of the guesses that could go wrong which do.
    fn cycles(&self, p: f64, lanes: f64, wrong: f64) -> f64 {
        let some = 1.0 - (1.0 - p).powf(lanes * self.when.len() as f64);
        self.rest + 1.0 + some * self.work + wrong * guess(some)
    }
    /// Whether the loop is at most `LIMIT` times as slow as one element at a time with its branches, which
    /// takes between `least` and `most` cycles, whatever the share of elements, and whether or not the
    /// processor has learnt where they are.
    pub fn pays(&self, lanes: f64, least: f64, most: f64) -> bool {
        [0.0, 1.0].iter().all(|&w| SHARES.iter().all(|&p| self.cycles(p, lanes, w) <= LIMIT * lanes * (least + p * (most - least) + w * guess(p))))
    }
}

/// What the search reads: the loop's block, its reductions, and its instructions that are not vectors.
pub struct Body<'a> { pub f: &'a Func, pub bl: &'a Block, pub reds: &'a [Reduction], pub scalar: &'a HashSet<V>, pub lane: i64 }
struct Needs { of: HashMap<V, Need>, change: HashMap<V, Need>, terms: Vec<Vec<Need>> }

/// The best way to split the body, if there is one.
pub fn find(b: &Body) -> Option<Skip> {
    // Without a selection, everything is always needed.
    if !b.items().any(|v| matches!(b.f.ops[v as usize], Op::Sel(..))) { return None; }
    let n = b.needs();
    let always = vec![vec![]];
    let mut all: Vec<Need> = vec![];
    for x in b.items().filter_map(|v| n.change.get(&v).or(n.of.get(&v))).chain(n.terms.iter().flatten()) {
        if !x.is_empty() && *x != always && !all.contains(x) { all.push(x.clone()); }
    }
    let every = all.iter().fold(vec![], |a, x| or(&a, x));
    if !every.is_empty() && every != always && !all.contains(&every) { all.push(every); }
    let lanes = (32 / b.lane) as f64;
    let mean = |s: &Skip| SHARES.iter().map(|&p| s.cycles(p, lanes, 1.0)).sum::<f64>();
    all.into_iter().filter_map(|when| b.split(&n, when)).min_by(|x, y| mean(x).total_cmp(&mean(y)))
}

impl Body<'_> {
    fn op(&self, v: V) -> &Op { &self.f.ops[v as usize] }
    /// The instructions that the vector loop repeats, without the test of the counter.
    fn items(&self) -> impl DoubleEndedIterator<Item = V> + '_ {
        let Term::Br(c, ..) = self.bl.term else { unreachable!() };
        self.bl.ins.iter().copied().filter(move |v| *v != c && !self.reds.iter().any(|r| r.path.contains(v)))
    }
    /// Where `v` is not equal to what `same` recognises. Choices share their sides, so `memo` keeps the answers:
    /// without it the time doubles with every condition.
    fn change(&self, v: V, same: &dyn Fn(V) -> bool, memo: &mut HashMap<V, Need>) -> Need {
        if same(v) { return vec![]; }
        if let Some(n) = memo.get(&v) { return n.clone(); }
        // A choice made before the loop has no mask.
        let (Op::Sel(c, x, y), true) = (self.op(v).clone(), self.bl.ins.contains(&v)) else { return vec![vec![]] };
        let (x, y) = (self.change(x, same, memo), self.change(y, same, memo));
        let n = or(&and(&x, c, true), &and(&y, c, false));
        memo.insert(v, n.clone());
        n
    }
    fn needs(&self) -> Needs {
        let mut n = Needs { of: HashMap::new(), change: HashMap::new(), terms: vec![] };
        for r in self.reds {
            let none = nothing(r.op, self.f.ty[r.param as usize]);
            n.terms.push(r.terms.iter().map(|&(_, x)| self.change(x, &|v| Some(self.op(v)) == none.as_ref(), &mut HashMap::new())).collect());
            for &(_, x) in &r.terms { n.of.insert(x, vec![vec![]]); }
        }
        let list: Vec<V> = self.items().collect();
        for (k, &v) in list.iter().enumerate().rev() {
            if let Op::Store(t, base, i, x) = *self.op(v) {
                // The element as it was: loaded with nothing stored to the array since.
                let old = |w: V| *self.op(w) == Op::Load(base, i) && self.f.ty[w as usize] == t
                    && list[..k].iter().position(|&u| u == w).is_some_and(|at| !list[at..k].iter().any(|&u| matches!(*self.op(u), Op::Store(_, q, ..) if root(self.f, q) == root(self.f, base))));
                n.change.insert(v, self.change(x, &old, &mut HashMap::new()));
                n.of.insert(v, vec![vec![]]);
            }
            let me = n.of.entry(v).or_default().clone();
            let mut add = |u: V, x: &Need| { let e = n.of.entry(u).or_default(); *e = or(e, x); };
            match *self.op(v) {
                Op::Sel(c, x, y) => { add(c, &me); add(x, &and(&me, c, true)); add(y, &and(&me, c, false)); }
                ref o => for u in o.uses() { add(u, &me); }
            }
        }
        n
    }
    /// Whether `u`, which runs always, reads `w` only in lanes where `when` holds.
    fn sound(&self, n: &Needs, when: &Need, u: V, w: V) -> bool {
        match *self.op(u) {
            Op::Store(..) => false,
            Op::Sel(c, x, y) => (c != w || implies(&n.of[&u], when)) && (x != w || implies(&and(&n.of[&u], c, true), when)) && (y != w || implies(&and(&n.of[&u], c, false), when)),
            _ => implies(&n.of[&u], when),
        }
    }
    fn split(&self, n: &Needs, when: Need) -> Option<Skip> {
        let list: Vec<V> = self.items().collect();
        // What nobody needs when `when` holds in no lane: all its readers are left out too, or read it
        // only where `when` holds.
        let mut extra: HashMap<V, bool> = HashMap::new();
        for r in self.reds.iter().zip(&n.terms) { for (&(_, x), change) in r.0.terms.iter().zip(r.1) { *extra.entry(x).or_insert(true) &= implies(change, &when); } }
        for &v in list.iter().rev() {
            let me = match n.change.get(&v) { Some(c) => implies(c, &when), None => *extra.get(&v).unwrap_or(&false) };
            extra.insert(v, me);
            for u in self.op(v).uses() { let ok = me || self.sound(n, &when, v, u); *extra.entry(u).or_insert(true) &= ok; }
        }
        // What decides it runs always, with everything that this is computed from.
        let mut first: HashSet<V> = when.iter().flatten().map(|l| l.0).collect();
        for &v in list.iter().rev() { if first.contains(&v) { first.extend(self.op(v).uses()); } }
        let mut s = Skip { when, place: HashMap::new(), terms: vec![], instead: HashMap::new(), work: 0.0, rest: 0.0, sure: 0.0 };
        let mut memory: Vec<(V, bool, Place)> = vec![];
        for &v in &list {
            let access = match *self.op(v) { Op::Load(b, _) => Some((root(self.f, b), false)), Op::Store(_, b, ..) => Some((root(self.f, b), true)), _ => None };
            let behind = |p: Place| self.op(v).uses().iter().any(|u| s.place.get(u) == Some(&p)) || access.is_some_and(|(r, w)| memory.iter().any(|&(r2, w2, q)| r == r2 && (w || w2) && q == p));
            let (work, tail) = (behind(Place::Work), behind(Place::Tail));
            let mut place = if tail || work { Place::Tail } else { Place::Head };
            // The arithmetic of addresses and the counter stays in front: it costs little and nothing may go without it.
            if self.scalar.contains(&v) { place = Place::Head; }
            else {
                // A selection that reads the work may still have a known value without it.
                if let (false, Op::Sel(c, x, y)) = (tail, self.op(v).clone()) {
                    let gone = |t: bool| implies(&and(&n.of[&v], c, t), &s.when);
                    let now = |w: V| if s.place.get(&w) == Some(&Place::Work) { s.instead.get(&w).copied() } else { Some(w) };
                    let left = if gone(true) { now(y) } else if gone(false) { now(x) } else { now(x).filter(|&l| now(y) == Some(l)) };
                    if let (Some(l), true) = (left, work || extra[&v]) { s.instead.insert(v, l); }
                }
                if !tail && !first.contains(&v) && (extra[&v] || s.instead.contains_key(&v)) { place = Place::Work; }
            }
            s.place.insert(v, place);
            if let Some((r, w)) = access { memory.push((r, w, place)); }
        }
        for (r, changes) in self.reds.iter().zip(&n.terms) {
            let mut row: Vec<Place> = vec![];
            for (&(_, x), c) in r.terms.iter().zip(changes) {
                let on = [s.place.get(&x), row.last()];
                let tail = on.contains(&Some(&Place::Tail));
                row.push(if !tail && implies(c, &s.when) { Place::Work } else if tail || on.contains(&Some(&Place::Work)) { Place::Tail } else { Place::Head });
            }
            s.terms.push(row);
        }
        // Everything that is in front or behind must be able to do without the work.
        let missing = |w: V| s.place.get(&w) == Some(&Place::Work) && !s.instead.contains_key(&w);
        for &u in &list { if s.place[&u] != Place::Work && self.op(u).uses().into_iter().any(|w| missing(w) && !self.sound(n, &s.when, u, w)) { return None; } }
        for (r, row) in self.reds.iter().zip(&s.terms) { for (&(_, x), &p) in r.terms.iter().zip(row) { if p != Place::Work && missing(x) { return None; } } }
        if s.when.iter().flatten().any(|(c, _)| s.place.get(c).is_some_and(|&p| p != Place::Head)) { return None; }
        let (mut work, mut rest) = (0.0, 0.0);
        for &v in &list { let c = cycles(self.f, v, Some(self.lane)); if s.place[&v] == Place::Work { work += c } else { rest += c } }
        for &p in s.terms.iter().flatten() { if p == Place::Work { work += 1.0 / 3.0 } else { rest += 1.0 / 3.0 } }
        // A truncation to the width of the lane is no instruction.
        let free = |v: V| matches!(self.op(v), Op::Un(UO::Wrap, _)) && self.f.ty[v as usize].size() >= self.lane;
        s.sure = work - list.iter().filter(|&&v| s.place[&v] == Place::Work && free(v)).map(|&v| cycles(self.f, v, Some(self.lane))).sum::<f64>();
        let (own, other): (Vec<V>, Vec<V>) = list.iter().partition(|v| s.place[v] == Place::Work);
        (s.work, s.rest) = (s.sure.max(waiting(self.f, &own, self.lane, &free)), rest.max(waiting(self.f, &other, self.lane, &free)));
        (work > 0.0).then_some(s)
    }
}

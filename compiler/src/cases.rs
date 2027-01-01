//! Proofs by cases. After an `if`, one of two things is true: control came through the first branch,
//! with the values and the facts that branch left, or through the second. A `Split` records that.
//! A goal holds after the `if` if it holds in every case, each proved and re-checked on its own.
//!
//! What this file must get right for a proof to be valid is small: that every case of a split is
//! visited, and that `subst` replaces a value by the one it has in that case.
use crate::kernel::{self, Cert};
use crate::prove::{self, as_const, atom, cst, lin, mul, Poly};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Fact { /// The polynomial is not negative.
    Ge(Poly), /// At least one of the cases holds.
    Either(Rc<Split>) }
#[derive(Debug)]
pub struct Split { pub cases: Vec<Case> }
/// `is` gives the values that exist only after the branches joined; `when` says it to a reader.
#[derive(Debug)]
pub struct Case { pub when: String, pub is: HashMap<u32, Poly>, pub facts: Vec<Fact> }

/// A case in which the goal could not be proved: the way there, what is known in it, and what is missing.
#[derive(Debug)]
pub struct Open { pub when: Vec<String>, pub known: Vec<Poly>, pub goal: Poly, pub gave_up: bool }

/// Proof attempts for one goal. A goal that needs more is reported as not proved.
pub const ATTEMPTS: usize = 300;

/// Replaces values by what they are in a case. None on overflow.
pub fn subst(p: &Poly, is: &HashMap<u32, Poly>) -> Option<Poly> {
    if !p.keys().flatten().any(|v| is.contains_key(v)) { return Some(p.clone()); }
    let mut r = Poly::new();
    for (m, c) in p {
        let mut t = cst(*c);
        for v in m { t = mul(&t, is.get(v).unwrap_or(&atom(*v)))?; }
        r = lin(&r, 1, &t, 1)?;
    }
    Some(r)
}

struct Search<'a> { range: &'a dyn Fn(u32) -> (i128, i128), left: usize }

/// Proves `goal >= 0` from the facts, or returns the first case where that fails.
pub fn prove(facts: &[Fact], goal: &Poly, range: &dyn Fn(u32) -> (i128, i128)) -> Result<(), Open> { prove_within(ATTEMPTS, facts, goal, range) }
/// The same with another limit on the attempts.
pub fn prove_within(attempts: usize, facts: &[Fact], goal: &Poly, range: &dyn Fn(u32) -> (i128, i128)) -> Result<(), Open> {
    let (mut ge, mut splits) = (vec![], vec![]);
    for f in facts { match f { Fact::Ge(p) => ge.push(p.clone()), Fact::Either(s) => splits.push(s) } }
    Search { range, left: attempts }.go(ge, goal.clone(), splits, &HashMap::new(), &mut vec![])
}

impl Search<'_> {
    fn direct(&self, ge: &[Poly], goal: &Poly) -> bool {
        // A fact that is a negative constant: this case cannot happen.
        if let Some(i) = ge.iter().position(|h| as_const(h).is_some_and(|c| c < 0)) { return kernel::verify(ge, goal, &Cert { terms: vec![(1, vec![i])], goal_mult: 0 }); }
        let mut hyps = ge.to_vec();
        for v in goal.keys().chain(ge.iter().flat_map(|h| h.keys())).flatten().copied().collect::<BTreeSet<u32>>() {
            let (lo, hi) = (self.range)(v);
            hyps.extend(lin(&atom(v), 1, &cst(1), -lo)); hyps.extend(lin(&atom(v), -1, &cst(1), hi));
        }
        // The kernel decides. The search is not trusted.
        prove::prove(&hyps, goal).is_some_and(|c| kernel::verify(&hyps, goal, &c))
    }
    /// `is` holds every value settled by the choices so far, in terms of values that are not.
    fn go(&mut self, ge: Vec<Poly>, goal: Poly, splits: Vec<&Rc<Split>>, is: &HashMap<u32, Poly>, when: &mut Vec<String>) -> Result<(), Open> {
        if self.left > 0 { self.left -= 1; if self.direct(&ge, &goal) { return Ok(()); } }
        let pick = if self.left == 0 { None } else { pick(&ge, &goal, &splits, is) };
        // Nothing more to look into. The facts may still exclude this case, through values the goal does not name.
        if pick.is_none() && !when.is_empty() && self.direct(&ge, &cst(-1)) { return Ok(()); }
        let Some(at) = pick else { return Err(Open { when: when.clone(), known: ge, goal, gave_up: self.left == 0 }) };
        for c in &splits[at].cases {
            when.push(c.when.clone());
            let too_big = || Open { when: when.clone(), known: vec![], goal: goal.clone(), gave_up: true };
            let settled = || {
                let new = c.is.iter().map(|(v, p)| Some((*v, subst(p, is)?))).collect::<Option<HashMap<_, _>>>()?;
                let mut all = is.iter().map(|(v, p)| Some((*v, subst(p, &new)?))).collect::<Option<HashMap<_, _>>>()?;
                all.extend(new);
                Some((subst(&goal, &all)?, all))
            };
            let Some((g, all)) = settled() else { return Err(too_big()) };
            let (mut h, mut s) = (vec![], splits[..at].to_vec());
            // Without a fact that overflows, less can be proved and nothing false.
            let mut add = |p: &Poly| if let Some(p) = subst(p, &all) { if as_const(&p).is_none_or(|c| c < 0) && !h.contains(&p) { h.push(p); } };
            for p in &ge { add(p); }
            for f in &c.facts { match f { Fact::Ge(p) => add(p), Fact::Either(e) => s.push(e) } }
            s.extend(&splits[at + 1..]);
            self.go(h, g, s, &all, when)?;
            when.pop();
        }
        Ok(())
    }
}

/// The split to look into next: the latest one that gives a value the goal names, or else the latest
/// one that says something about a value connected to the goal.
fn pick(ge: &[Poly], goal: &Poly, splits: &[&Rc<Split>], is: &HashMap<u32, Poly>) -> Option<usize> {
    if splits.is_empty() { return None; }
    let mut near: BTreeSet<u32> = goal.keys().flatten().copied().collect();
    if near.is_empty() { return Some(splits.len() - 1); }
    if let Some(i) = splits.iter().rposition(|s| s.cases.iter().any(|c| c.is.keys().any(|v| near.contains(v)))) { return Some(i); }
    let said: Vec<BTreeSet<u32>> = splits.iter().map(|s| {
        let mut vs = BTreeSet::new();
        for c in &s.cases { vs.extend(c.is.keys()); for f in &c.facts { if let Fact::Ge(p) = f { vs.extend(p.keys().flatten()); } } }
        for (v, p) in is { if vs.contains(v) { vs.extend(p.keys().flatten()); } }
        vs
    }).collect();
    loop {
        if let Some(i) = said.iter().rposition(|vs| !vs.is_disjoint(&near)) { return Some(i); }
        let n = near.len();
        for h in ge { if h.keys().flatten().any(|v| near.contains(v)) { near.extend(h.keys().flatten()); } }
        if near.len() == n { return None; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at_least(v: u32, c: i128) -> Poly { lin(&atom(v), 1, &cst(1), -c).unwrap() }
    fn case(is: &[(u32, Poly)], facts: Vec<Poly>) -> Case { Case { when: String::new(), is: is.iter().cloned().collect(), facts: facts.into_iter().map(Fact::Ge).collect() } }
    fn split(cases: Vec<Case>) -> Fact { Fact::Either(Rc::new(Split { cases })) }
    fn ok(facts: &[Fact], goal: &Poly) -> bool { prove(facts, goal, &|_| (-1000, 1000)).is_ok() }
    #[test]
    fn every_case_must_hold() {
        // v2 is v1 + 1 or 5; v1 >= 3.
        let up = lin(&atom(1), 1, &cst(1), 1).unwrap();
        let f = [Fact::Ge(at_least(1, 3)), split(vec![case(&[(2, up.clone())], vec![]), case(&[(2, cst(5))], vec![])])];
        assert!(ok(&f, &at_least(2, 4)));
        assert!(!ok(&f, &at_least(2, 5)), "false in the first case");
        let g = [Fact::Ge(at_least(1, 3)), split(vec![case(&[(2, cst(5))], vec![]), case(&[(2, up)], vec![])])];
        assert!(!ok(&g, &at_least(2, 5)), "false in the second case");
        assert!(!ok(&[split(vec![case(&[], vec![at_least(1, 3)]), case(&[], vec![])])], &at_least(1, 3)), "known in one case only");
    }
    #[test]
    fn values_settle_in_any_order() {
        // v2 is v1 or v1 + 1, then v3 is v2 + 1 or v2: v1 <= v3 <= v1 + 2, in products too.
        let plus = |v: u32, c: i128| lin(&atom(v), 1, &cst(1), c).unwrap();
        let f = [split(vec![case(&[(2, atom(1))], vec![]), case(&[(2, plus(1, 1))], vec![])]), split(vec![case(&[(3, plus(2, 1))], vec![]), case(&[(3, atom(2))], vec![])])];
        assert!(ok(&f, &lin(&atom(3), 1, &atom(1), -1).unwrap()));
        assert!(ok(&f, &lin(&plus(1, 2), 1, &atom(3), -1).unwrap()));
        assert!(!ok(&f, &lin(&plus(1, 1), 1, &atom(3), -1).unwrap()));
        let w = [f[0].clone(), f[1].clone(), Fact::Ge(atom(4))];
        let by = |v: u32| mul(&atom(v), &atom(4)).unwrap();
        assert!(ok(&w, &lin(&by(3), 1, &by(1), -1).unwrap()));
        assert!(!ok(&w, &lin(&by(1), 1, &by(3), -1).unwrap()));
    }
}

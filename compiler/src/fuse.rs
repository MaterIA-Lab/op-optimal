//! Stage fusion. Loops over rows that follow each other, each reading what the one before wrote, become
//! one loop that runs every stage on a few rows at a time, and the arrays between them keep only those rows.
//!
//! It works on the syntax tree, so what it writes is a program that is checked like any other: every index
//! is proved again. What makes the new order and the small arrays right is stated as `prove` statements in
//! a copy of the function, and holds only if the same checker accepts them. This file must get right which
//! statements to ask for: every pair of accesses that could meet, and every condition of `ring`.
//! See notes/design/stage-fusion.md.
use crate::ast::*;
use crate::{sema, show};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The most turns that one stage may run behind another that it reads from.
const MOST_BEHIND: i128 = 16;
/// A step of more elements than this goes to another row, and more rows than this are many.
const MANY: i128 = 16;
/// What was decided about one row of loops, for `optimal fuse`.
pub struct Note { pub func: String, pub pos: Pos, pub joined: bool, pub lines: Vec<String> }

/// A sum of products of names.
type Sum = BTreeMap<Vec<String>, i128>;
#[derive(Clone, Debug)]
enum Ctx { For(String, Expr, Expr), Let(String, Option<STy>, Expr), If(Expr, bool), /// A variable with a range type.
    Any(String, Expr, Expr) }
/// `path` is what encloses the access inside its stage. `each_row`: nothing but loops decides whether it happens.
#[derive(Clone, Debug)]
struct Access { arr: String, write: bool, idx: Expr, path: Vec<Ctx>, each_row: bool }
#[derive(Clone, Debug)]
struct Stage { var: String, lo: Expr, hi: Expr, body: Vec<Stmt>, pos: Pos, call: Option<usize>, name: String, acc: Vec<Access>, sets: HashSet<String>, names: HashSet<String>, own: HashSet<String>,
    /// Only one loop, over all elements. And the loop as it was, if this one has been cut into rows.
    flat: bool, was: Option<Stmt> }
enum Item { Stage(Stage), /// A definition that can be made before the loops in front of it.
    Early(Stmt, Option<usize>) }
#[derive(Clone)]
enum Known { Let(Expr), Fixed, Changes, /// An array and its length.
    Arr(Expr) }
type Env = HashMap<String, Known>;
#[derive(Clone)]
struct Row { by: Expr, name: Option<String>, num: i128 }
/// An array cut to its last `rows` rows. Row r is at r & (rows - 1). In each turn of the joined loop, row turn + `ahead` is new.
/// `always`: it is cleared first. `last`: it is cleared once the stage `first`, which writes it first, has ended.
struct Ring { arr: String, elem: P, row: Row, rows: i128, first: usize, ahead: i128, always: bool, last: bool, why: String }
type Group = Vec<(usize, i128)>;

fn e(k: EK, pos: Pos) -> Expr { Expr { k, pos } }
fn int(v: i128, pos: Pos) -> Expr { e(EK::Int(v), pos) }
fn var(n: &str, pos: Pos) -> Expr { e(EK::Var(n.into()), pos) }
fn bin(o: BinOp, a: Expr, b: Expr) -> Expr { let pos = a.pos; e(EK::Bin(o, Box::new(a), Box::new(b)), pos) }
fn plus(a: Expr, k: i128) -> Expr { let p = a.pos; if k == 0 { a } else if let EK::Int(v) = a.k { int(v + k, p) } else if k > 0 { bin(BinOp::Add, a, int(k, p)) } else { bin(BinOp::Sub, a, int(-k, p)) } }
fn st(k: SK, pos: Pos) -> Stmt { Stmt { k, pos } }

// ---- walking the tree ---------------------------------------------------------
fn subs(x: &Expr) -> Vec<&Expr> {
    match &x.k { EK::Neg(a) | EK::Not(a) | EK::Cast(_, _, a) | EK::Index(_, a) => vec![a], EK::Bin(_, a, b) => vec![a, b], EK::Call(_, v) => v.iter().collect(), _ => vec![] }
}
fn each(x: &Expr, f: &mut dyn FnMut(&Expr)) { f(x); for s in subs(x) { each(s, f); } }
fn each_in(b: &[Stmt], fs: &mut dyn FnMut(&Stmt), f: &mut dyn FnMut(&Expr)) {
    for s in b {
        fs(s);
        match &s.k {
            SK::Let { ty, init, .. } => { if let Some(t) = ty { for x in [&t.lo, &t.hi].into_iter().flatten() { each(x, f); } } each(init, f); }
            SK::Alloc { elem, len, .. } => { for x in [&elem.lo, &elem.hi].into_iter().flatten() { each(x, f); } each(len, f); }
            SK::Assign(_, x) | SK::Return(Some(x)) | SK::Check(x) | SK::Prove(x) | SK::Expr(x) => each(x, f),
            SK::Store(_, i, x) => { each(i, f); each(x, f); }
            SK::If(c, a, b) => { each(c, f); each_in(a, fs, f); each_in(b, fs, f); }
            SK::While(c, inv, b) => { each(c, f); for x in inv { each(x, f); } each_in(b, fs, f); }
            SK::For { lo, hi, inv, body, .. } => { each(lo, f); each(hi, f); for x in inv { each(x, f); } each_in(body, fs, f); }
            SK::Region(b) => each_in(b, fs, f),
            SK::Return(None) | SK::Break | SK::Continue => {}
        }
    }
}
fn said(x: &Expr, out: &mut HashSet<String>) { each(x, &mut |x| match &x.k { EK::Var(n) | EK::Index(n, _) | EK::Ref(_, n) => { out.insert(n.clone()); } _ => {} }); }
/// Every name that the statements define, assign or use.
fn names(b: &[Stmt]) -> HashSet<String> {
    let (mut a, mut c) = (HashSet::new(), HashSet::new());
    each_in(b, &mut |s| match &s.k { SK::Let { name, .. } | SK::Alloc { name, .. } => { a.insert(name.clone()); } SK::Assign(n, _) | SK::Store(n, ..) => { a.insert(n.clone()); } SK::For { var, .. } => { a.insert(var.clone()); } _ => {} },
        &mut |x| match &x.k { EK::Var(n) | EK::Index(n, _) | EK::Ref(_, n) => { c.insert(n.clone()); } _ => {} });
    a.extend(c); a
}
fn mentions(x: &Expr, set: &HashSet<String>) -> bool { let mut s = HashSet::new(); said(x, &mut s); !s.is_disjoint(set) }
fn loads(x: &Expr) -> bool { let mut r = false; each(x, &mut |x| r |= matches!(x.k, EK::Index(..))); r }

fn each_mut(x: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
    match &mut x.k { EK::Neg(a) | EK::Not(a) | EK::Cast(_, _, a) | EK::Index(_, a) => each_mut(a, f), EK::Bin(_, a, b) => { each_mut(a, f); each_mut(b, f) } EK::Call(_, v) => for a in v { each_mut(a, f) }, _ => {} }
    f(x);
}
fn rename_expr(x: &mut Expr, map: &HashMap<String, String>) {
    each_mut(x, &mut |x| if let EK::Var(n) | EK::Index(n, _) | EK::Ref(_, n) = &mut x.k { if let Some(m) = map.get(n) { *n = m.clone(); } });
}
fn rename_sty(t: &mut STy, map: &HashMap<String, String>) { for x in [&mut t.lo, &mut t.hi].into_iter().flatten() { rename_expr(x, map); } }
fn rename(b: &mut [Stmt], map: &HashMap<String, String>) {
    let to = |n: &mut String| if let Some(m) = map.get(n) { *n = m.clone(); };
    for s in b { match &mut s.k {
        SK::Let { name, ty, init, .. } => { to(name); if let Some(t) = ty { rename_sty(t, map); } rename_expr(init, map); }
        SK::Alloc { name, elem, len } => { to(name); rename_sty(elem, map); rename_expr(len, map); }
        SK::Assign(n, x) => { to(n); rename_expr(x, map); }
        SK::Store(n, i, x) => { to(n); rename_expr(i, map); rename_expr(x, map); }
        SK::If(c, a, b) => { rename_expr(c, map); rename(a, map); rename(b, map); }
        SK::While(c, inv, b) => { rename_expr(c, map); for x in inv { rename_expr(x, map); } rename(b, map); }
        SK::For { var, lo, hi, inv, body } => { to(var); rename_expr(lo, map); rename_expr(hi, map); for x in inv { rename_expr(x, map); } rename(body, map); }
        SK::Region(b) => rename(b, map),
        SK::Return(Some(x)) | SK::Check(x) | SK::Prove(x) | SK::Expr(x) => rename_expr(x, map),
        SK::Return(None) | SK::Break | SK::Continue => {}
    } }
}

// ---- sums of products ---------------------------------------------------------
fn number(c: i128) -> Sum { if c == 0 { Sum::new() } else { Sum::from([(vec![], c)]) } }
fn name(n: &str) -> Sum { Sum::from([(vec![n.to_string()], 1)]) }
fn add(a: &Sum, b: &Sum, k: i128) -> Option<Sum> {
    let mut r = a.clone();
    for (m, c) in b { let x = r.entry(m.clone()).or_insert(0); *x = x.checked_add(c.checked_mul(k)?)?; }
    r.retain(|_, c| *c != 0); Some(r)
}
fn times(a: &Sum, b: &Sum) -> Option<Sum> {
    let mut r = Sum::new();
    for (ma, ca) in a { for (mb, cb) in b { let mut m = ma.clone(); m.extend(mb.iter().cloned()); m.sort(); let x = r.entry(m).or_insert(0); *x = x.checked_add(ca.checked_mul(*cb)?)?; } }
    r.retain(|_, c| *c != 0); Some(r)
}
fn constant(s: &Sum) -> Option<i128> { match s.len() { 0 => Some(0), 1 => s.get(&vec![] as &Vec<String>).copied(), _ => None } }
fn write_sum(s: &Sum, pos: Pos) -> Expr {
    let mut r: Option<Expr> = None;
    // Products first, those that are added before those that are taken away, and the number at the end.
    for neg in [false, true] { for (m, c) in s.iter().rev() {
        if m.is_empty() || (*c < 0) != neg { continue; }
        let mut t: Option<Expr> = if c.abs() != 1 { Some(int(c.abs(), pos)) } else { None };
        for n in m { let v = atom(n, pos); t = Some(match t { Some(t) => bin(BinOp::Mul, t, v), None => v }); }
        let t = t.unwrap();
        r = Some(match r { Some(r) => bin(if neg { BinOp::Sub } else { BinOp::Add }, r, t), None if neg => e(EK::Neg(Box::new(t)), pos), None => t });
    } }
    let k = s.get(&vec![] as &Vec<String>).copied().unwrap_or(0);
    match r { Some(r) => plus(r, k), None => int(k, pos) }
}
/// The names in a sum, also in its limits.
fn inside_of(s: &Sum) -> HashSet<String> { let mut r = HashSet::new(); for n in s.keys().flatten() { said(&atom(n, Pos { line: 0, col: 0 }), &mut r); } r }
/// A factor of a sum: a name, or `min` or `max` of something, which is kept as text.
fn atom(n: &str, pos: Pos) -> Expr { if n.ends_with(')') { let mut x = crate::parse::expression(n); each_mut(&mut x, &mut |x| x.pos = pos); x } else { var(n, pos) } }
/// Splits an index into a row and a place in the row.
fn split(s: &Sum, row: &Row) -> (Sum, Sum) {
    let (mut r, mut c) = (Sum::new(), Sum::new());
    for (m, k) in s {
        match &row.name {
            Some(w) => if let Some(i) = m.iter().position(|n| n == w) { let mut m = m.clone(); m.remove(i); r.insert(m, *k); } else { c.insert(m.clone(), *k); },
            None if m.is_empty() => { let half = (row.num - 1) / 2; let q = (k + half).div_euclid(row.num); if q != 0 { r.insert(vec![], q); } if k - q * row.num != 0 { c.insert(vec![], k - q * row.num); } }
            None => if k % row.num == 0 { r.insert(m.clone(), k / row.num); } else { c.insert(m.clone(), *k); },
        }
    }
    // `y * w + w - 1` is the last place of row y, not one before row y + 1.
    if !c.is_empty() && c.values().all(|k| *k <= 0) {
        if let (Some(q), Some(d)) = (add(&r, &number(1), -1), add(&c, &row.name.as_ref().map_or(number(row.num), |w| name(w)), 1)) { return (q, d); }
    }
    (r, c)
}
/// `n + k`, as k.
fn offset(s: &Sum, n: &str) -> Option<i128> { constant(&add(s, &name(n), -1)?) }

struct Fuser<'a> { prog: &'a Program, used: HashSet<String>, notes: Vec<Note>, at: Vec<(usize, usize)>, left: usize, checks: HashMap<String, usize>, unproved: HashSet<Pos>, made: HashSet<String> }

/// Gives the program with its stages joined, and what was decided about each row of loops.
/// `report` belongs to `prog`, which has been accepted.
pub fn run(prog: &Program, report: &[sema::FnReport]) -> (Program, Vec<Note>) {
    let mut used: HashSet<String> = prog.consts.iter().map(|c| c.0.clone()).chain(prog.fns.iter().map(|f| f.name.clone())).collect();
    for f in &prog.fns { used.extend(f.params.iter().map(|p| p.0.clone())); used.extend(names(&f.body)); }
    let mut out = prog.clone();
    let mut z = Fuser { prog, used, notes: vec![], at: vec![], left: 0, checks: report.iter().map(|r| (r.name.clone(), r.pending.len())).collect(), unproved: HashSet::new(), made: HashSet::new() };
    for (i, f) in prog.fns.iter().enumerate() {
        if f.std { continue; }
        let Some(r) = report.iter().find(|r| r.name == f.name) else { continue };
        z.left = r.pending.len(); z.unproved = r.pending.iter().map(|p| p.0).collect();
        let mut env: Env = prog.consts.iter().map(|c| (c.0.clone(), Known::Let(c.2.clone()))).collect();
        for (n, t) in &f.params { env.insert(n.clone(), match t { Ty::S(_) => Known::Fixed, Ty::Arr { len, .. } => Known::Arr(len.clone()) }); }
        z.block(&mut out.fns[i], env);
    }
    (out, z.notes)
}
fn inside<'b>(mut b: &'b mut Vec<Stmt>, at: &[(usize, usize)]) -> &'b mut Vec<Stmt> {
    for &(i, k) in at { b = match &mut b[i].k { SK::If(_, x, y) => if k == 0 { x } else { y }, SK::While(_, _, x) | SK::For { body: x, .. } | SK::Region(x) => x, _ => unreachable!() }; }
    b
}

impl Fuser<'_> {
    fn fresh(&mut self, n: &str) -> String { let mut i = 1; loop { let m = format!("{n}_{i}"); if self.used.insert(m.clone()) { return m; } i += 1; } }

    fn block(&mut self, f: &mut Fn, mut env: Env) {
        let here = self.at.clone();
        let mut i = 0;
        while i < inside(&mut f.body, &here).len() {
            if let Some(next) = self.row(f, &env, i) {
                for s in inside(&mut f.body, &here)[i..next].to_vec() { self.define(&s, &mut env); }
                i = next; continue;
            }
            let s = inside(&mut f.body, &here)[i].clone();
            let mut inner = env.clone();
            if let SK::For { var, .. } = &s.k { inner.insert(var.clone(), Known::Fixed); }
            let parts = match &s.k { SK::If(..) => 2, SK::While(..) | SK::For { .. } | SK::Region(_) => 1, _ => 0 };
            let made = matches!(&s.k, SK::For { var, .. } if self.made.contains(var));
            if !made { for k in 0..parts { self.at.push((i, k)); self.block(f, inner.clone()); self.at.pop(); } }
            self.define(&s, &mut env);
            i += 1;
        }
    }
    fn define(&self, s: &Stmt, env: &mut Env) {
        match &s.k {
            SK::Let { name, mutable, init, .. } => { env.insert(name.clone(), if *mutable { Known::Changes } else { Known::Let(init.clone()) }); }
            SK::Alloc { name, len, .. } => { env.insert(name.clone(), Known::Arr(len.clone())); }
            _ => {}
        }
    }

    // ---- reading stages ---------------------------------------------------
    /// The loops that follow each other from statement `i` on, with the definitions between them, and where they end.
    fn collect(&mut self, b: &[Stmt], env: &Env, i: usize) -> (Vec<(usize, Item)>, usize, Option<String>) {
        let mut env = env.clone();
        let (mut items, mut j, mut stop) = (vec![], i, None);
        let mut sets: HashSet<String> = HashSet::new();
        while j < b.len() {
            let s = &b[j];
            let new = match &s.k {
                SK::For { .. } => self.stage(s, None, String::new()).map(|x| vec![Item::Stage(x)]),
                SK::Expr(Expr { k: EK::Call(n, a), .. }) => self.expand(n, a, b, j, &env),
                _ => self.early(s, None).map(|x| vec![x]),
            };
            let new = match new { Ok(n) => n, Err(w) => { stop = Some(w); break } };
            // A definition moves in front of the loops, so it must not need what they compute.
            let mut bad = false;
            for x in &new { match x {
                Item::Stage(x) => sets.extend(x.sets.iter().cloned()),
                Item::Early(x, _) => bad |= !names(std::slice::from_ref(x)).is_disjoint(&sets),
            } }
            if bad { stop = Some(format!("the statement at {}:{} needs a variable that the loops before it change", s.pos.line, s.pos.col)); break; }
            self.define(s, &mut env);
            items.extend(new.into_iter().map(|x| (j, x))); j += 1;
        }
        // Loops over all elements are cut into the rows of the others. The run ends before one that cannot be.
        // The length of a row is the one that another stage uses for an array that this loop writes, or else reads;
        // or else the first one in the run.
        let with_rows: Vec<Stage> = items.iter().filter_map(|x| if let (_, Item::Stage(s)) = x { (!s.flat).then(|| s.clone()) } else { None }).collect();
        let of = |x: &Stage| -> Vec<Row> {
            let mine = x.acc.iter().filter(|a| a.write).chain(x.acc.iter().filter(|a| !a.write));
            mine.flat_map(|m| with_rows.iter().flat_map(|s| s.acc.iter().filter(|a| a.arr == m.arr).filter_map(|a| row_in(s, a, &env)))).chain(with_rows.iter().filter_map(|s| self.row_of(s, &env))).collect()
        };
        let chosen: Vec<Vec<Row>> = items.iter().map(|x| if let Item::Stage(s) = &x.1 { if s.flat { of(s) } else { vec![] } } else { vec![] }).collect();
        let mut cut = None;
        let mut rows = vec![];
        for ((j, x), ws) in items.iter_mut().zip(chosen) { if let Item::Stage(x) = x { if x.flat {
            match ws.into_iter().find_map(|w| self.slice(x, &w, &env).map(|(n, h)| (n, h, w))) { Some((n, h, w)) => { rows.push((*j, h, w, x.call)); *x = n; } None => { stop = Some(format!("the loop at {}:{} has no loop inside, and is not one over all elements of an array with rows", x.pos.line, x.pos.col)); cut = Some(*j); break; } }
        } } }
        if let Some(j) = cut { items.retain(|x| x.0 < j); }
        rows.retain(|x| cut.is_none_or(|j| x.0 < j));
        // What follows the last loop stays where it is.
        while matches!(items.last(), Some((_, Item::Early(..)))) { items.pop(); }
        let end = items.last().map_or(i, |x| x.0 + 1);
        // Cutting is right if neither the length of a row nor the number of rows is negative.
        for (j, h, w, call) in rows {
            let pos = h.pos;
            let sizes = bin(BinOp::LAnd, bin(BinOp::Ge, w.by.clone(), int(0, pos)), bin(BinOp::Ge, h, int(0, pos)));
            items.push((j, Item::Early(st(SK::Prove(sizes), pos), call)));
        }
        (items, end, stop)
    }
    /// The length of a row, as the factor of the turn in the index of something that the stage writes or reads.
    fn row_of(&self, x: &Stage, env: &Env) -> Option<Row> {
        x.acc.iter().filter(|a| a.write).chain(x.acc.iter().filter(|a| !a.write)).find_map(|a| row_in(x, a, env))
    }
    /// A loop over all elements as one over rows, and how many rows there are.
    fn slice(&mut self, x: &Stage, row: &Row, env: &Env) -> Option<(Stage, Expr)> {
        let none = HashSet::new();
        let (lo, hi) = (sum(&x.lo, env, &HashMap::new(), &none)?, sum(&x.hi, env, &HashMap::new(), &none)?);
        let (h, rest) = split(&hi, row);
        // One row is a loop inside a row, not one over rows.
        if !lo.is_empty() || !rest.is_empty() || constant(&h).is_some_and(|h| h < 2) { return None; }
        let (pos, h) = (x.pos, write_sum(&h, x.hi.pos));
        let (y, c) = (self.fresh("row"), self.fresh("place"));
        let mut body = vec![st(SK::Let { name: x.var.clone(), mutable: false, ty: None, init: bin(BinOp::Add, bin(BinOp::Mul, var(&y, pos), row.by.clone()), var(&c, pos)) }, pos)];
        body.extend(x.body.iter().cloned());
        let inner = st(SK::For { var: c, lo: int(0, pos), hi: row.by.clone(), inv: vec![], body }, pos);
        let s = st(SK::For { var: y, lo: int(0, pos), hi: h.clone(), inv: vec![], body: vec![inner] }, pos);
        let mut n = self.stage(&s, x.call, x.name.clone()).ok()?;
        n.was = Some(st(SK::For { var: x.var.clone(), lo: x.lo.clone(), hi: x.hi.clone(), inv: vec![], body: x.body.clone() }, pos));
        Some((n, h))
    }
    fn early(&self, s: &Stmt, call: Option<usize>) -> Result<Item, String> {
        let plain = |x: &Expr| { let mut ok = true; each(x, &mut |x| match &x.k { EK::Index(..) | EK::Ref(..) | EK::Str(_) => ok = false, EK::Call(n, _) => ok &= ["min", "max", "select", "sqrt", "bits", "from_bits"].contains(&n.as_str()), _ => {} }); ok };
        let at = || format!("the statement at {}:{} is neither a loop over rows nor a definition that reads no array", s.pos.line, s.pos.col);
        let mut checks = false;
        each_in(std::slice::from_ref(s), &mut |x| checks |= self.unproved.contains(&x.pos), &mut |_| {});
        each_in(std::slice::from_ref(s), &mut |_| {}, &mut |x| checks |= self.unproved.contains(&x.pos));
        match &s.k {
            SK::Let { mutable: false, init, .. } if plain(init) && !checks => Ok(Item::Early(s.clone(), call)),
            SK::Alloc { len, .. } if plain(len) && !checks => Ok(Item::Early(s.clone(), call)),
            _ => Err(at()),
        }
    }
    /// The loops of a function that is called, with its names replaced.
    fn expand(&mut self, n: &str, args: &[Expr], b: &[Stmt], j: usize, env: &Env) -> Result<Vec<Item>, String> {
        let pos = b[j].pos;
        let Some(f) = self.prog.fns.iter().find(|f| f.name == n && !f.std) else { return Err(format!("`{n}` at {}:{} is not a stage", pos.line, pos.col)) };
        if f.ret.is_some() || f.effects.iter().any(|e| e != "trap") { return Err(format!("`{n}` returns a value or has effects other than `trap`")); }
        let mut map = HashMap::new();
        let mut items = vec![];
        for (a, (p, t)) in args.iter().zip(&f.params) { if let Ty::Arr { .. } = t { let EK::Ref(_, x) = &a.k else { return Err(format!("`{n}` gets a string")) }; map.insert(p.clone(), x.clone()); } }
        let mut own: Vec<String> = f.params.iter().filter(|p| matches!(p.1, Ty::S(_))).map(|p| p.0.clone()).collect();
        each_in(&f.body, &mut |s| match &s.k { SK::Let { name, .. } | SK::Alloc { name, .. } => own.push(name.clone()), SK::For { var, .. } => own.push(var.clone()), _ => {} }, &mut |_| {});
        for o in own { if !map.contains_key(&o) { let m = self.fresh(&o); map.insert(o, m); } }
        for (a, (p, t)) in args.iter().zip(&f.params) { if let Ty::S(t) = t {
            // `_` is the length of the array whose type names this parameter, if that cannot have changed.
            let a = if !matches!(a.k, EK::Infer) { a.clone() } else {
                let len = f.params.iter().find(|q| matches!(&q.1, Ty::Arr { len: Expr { k: EK::Var(x), .. }, .. } if x == p)).and_then(|q| env.get(&map[&q.0])).and_then(|k| if let Known::Arr(l) = k { Some(l.clone()) } else { None });
                let mut all = HashSet::new(); if let Some(l) = &len { said(l, &mut all); }
                match len { Some(l) if !all.iter().any(|v| matches!(env.get(v), Some(Known::Changes))) => l, _ => return Err(format!("the argument `_` of `{n}` at {}:{} depends on a variable that changes", a.pos.line, a.pos.col)) }
            };
            let mut ty = t.clone(); rename_sty(&mut ty, &map);
            items.push(self.early(&st(SK::Let { name: map[p].clone(), mutable: false, ty: Some(ty), init: a }, pos), Some(j))?);
        } }
        let mut body = f.body.clone(); rename(&mut body, &map);
        for s in &body { items.push(match &s.k { SK::For { .. } => Item::Stage(self.stage(s, Some(j), n.into())?), _ => self.early(s, Some(j)).map_err(|w| format!("in `{n}`, {w}"))? }); }
        Ok(items)
    }
    fn stage(&self, s: &Stmt, call: Option<usize>, name: String) -> Result<Stage, String> {
        let SK::For { var, lo, hi, inv, body } = &s.k else { unreachable!() };
        let at = format!("the loop at {}:{}", s.pos.line, s.pos.col);
        if !inv.is_empty() { return Err(format!("{at} has an invariant")); }
        let mut own = HashSet::new();
        each_in(body, &mut |s| if let SK::Let { name, mutable: true, .. } = &s.k { own.insert(name.clone()); }, &mut |_| {});
        let mut x = Stage { var: var.clone(), lo: lo.clone(), hi: hi.clone(), body: body.clone(), pos: s.pos, call, name, acc: vec![], sets: HashSet::new(), names: names(std::slice::from_ref(s)), own, flat: false, was: None };
        if loads(lo) || loads(hi) { return Err(format!("the bounds of {at} read an array")); }
        let mut nested = false;
        self.walk(body, &mut x, &mut vec![], 0, true, &mut nested).map_err(|w| format!("{at} {w}"))?;
        x.flat = !nested;
        // Cut into rows, a `break` would only leave one.
        if x.flat { let mut leaves = false; each_in(body, &mut |s| leaves |= matches!(s.k, SK::Break), &mut |_| {}); if leaves { return Err(format!("{at} is left early")); } }
        Ok(x)
    }
    fn walk(&self, b: &[Stmt], x: &mut Stage, path: &mut Vec<Ctx>, depth: usize, each_row: bool, nested: &mut bool) -> Result<(), String> {
        let n = path.len();
        // A loop over all elements will be inside one over rows.
        let flat = { let mut f = true; each_in(&x.body, &mut |s| f &= !matches!(s.k, SK::For { .. }), &mut |_| {}); f };
        for s in b {
            match &s.k {
                SK::Let { name, mutable, ty, init } => { self.reads(init, x, path, each_row)?; match ty {
                    _ if !*mutable => path.push(Ctx::Let(name.clone(), ty.clone(), init.clone())),
                    // Whatever it holds later, it is in the range of its type.
                    Some(STy { p: P::I64, lo: Some(l), hi: Some(h) }) => path.push(Ctx::Any(name.clone(), l.clone(), h.clone())),
                    _ => {}
                } }
                SK::Assign(v, a) => { self.reads(a, x, path, each_row)?; if !x.own.contains(v) { x.sets.insert(v.clone()); } }
                SK::Store(a, i, v) => {
                    self.reads(i, x, path, each_row)?; self.reads(v, x, path, each_row)?;
                    x.acc.push(Access { arr: a.clone(), write: true, idx: i.clone(), path: path.clone(), each_row });
                }
                SK::If(c, a, d) => {
                    self.reads(c, x, path, each_row)?;
                    for (b, t) in [(a, true), (d, false)] { path.push(Ctx::If(c.clone(), t)); self.walk(b, x, path, depth, false, nested)?; path.pop(); }
                }
                SK::For { var, lo, hi, body, .. } => {
                    *nested = true;
                    self.reads(lo, x, path, each_row)?; self.reads(hi, x, path, each_row)?;
                    let mut leaves = false;
                    each_in(body, &mut |s| leaves |= matches!(s.k, SK::Break | SK::Continue), &mut |_| {});
                    path.push(Ctx::For(var.clone(), lo.clone(), hi.clone()));
                    self.walk(body, x, path, depth + 1, each_row && !leaves, nested)?;
                    path.pop();
                }
                SK::Break | SK::Continue if depth > 0 || flat => {}
                SK::Break | SK::Continue => return Err("is left early".into()),
                SK::Prove(_) => {}
                SK::While(..) => return Err("contains a `while`, which may not end".into()),
                SK::Return(_) => return Err("contains a `return`".into()),
                SK::Check(c) => self.reads(c, x, path, each_row)?,
                SK::Region(_) | SK::Alloc { .. } => return Err("allocates memory".into()),
                SK::Expr(c) => return Err(format!("calls a function at {}:{} that may write or print", c.pos.line, c.pos.col)),
            }
        }
        path.truncate(n);
        Ok(())
    }
    /// Notes the array reads of an expression, each with what is known when it happens.
    fn reads(&self, a: &Expr, x: &mut Stage, path: &mut Vec<Ctx>, each_row: bool) -> Result<(), String> {
        match &a.k {
            EK::Index(n, i) => { self.reads(i, x, path, each_row)?; x.acc.push(Access { arr: n.clone(), write: false, idx: (**i).clone(), path: path.clone(), each_row }); }
            EK::Bin(o @ (BinOp::LAnd | BinOp::LOr), l, r) => {
                self.reads(l, x, path, each_row)?;
                path.push(Ctx::If((**l).clone(), *o == BinOp::LAnd)); let w = self.reads(r, x, path, false); path.pop(); w?;
            }
            EK::Ref(..) => return Err(format!("passes an array to a function at {}:{}", a.pos.line, a.pos.col)),
            EK::Call(n, v) => { if !self.scalar(n, 8) { return Err(format!("calls `{n}`, which has effects, takes an array or may not end")); } for s in v { self.reads(s, x, path, each_row)?; } }
            _ => for s in subs(a) { self.reads(s, x, path, each_row)?; },
        }
        Ok(())
    }
    /// Whether a function only computes a value from numbers, and ends.
    fn scalar(&self, n: &str, deep: usize) -> bool {
        if ["min", "max", "select", "sqrt", "bits", "from_bits"].contains(&n) { return true; }
        let Some(f) = self.prog.fns.iter().find(|f| f.name == n) else { return false };
        if deep == 0 || f.effects.iter().any(|e| e != "trap") || f.params.iter().any(|p| !matches!(p.1, Ty::S(_))) { return false; }
        let (mut a, mut b) = (true, true);
        each_in(&f.body, &mut |s| a &= !matches!(s.k, SK::While(..)), &mut |x| if let EK::Call(n, _) = &x.k { b = b && self.scalar(n, deep - 1); });
        a && b
    }

    // ---- asking the checker -----------------------------------------------
    /// Whether the function is accepted, with no more checks left for the run, if statements `i..end` are replaced.
    fn accepts(&self, f: &Fn, i: usize, end: usize, new: Vec<Stmt>) -> bool { self.accepts_with(f, i, end, new, 0) }
    fn accepts_with(&self, f: &Fn, i: usize, end: usize, new: Vec<Stmt>, more: usize) -> bool {
        let mut g = f.clone();
        inside(&mut g.body, &self.at).splice(i..end, new);
        sema::recheck(self.prog, &g).is_ok_and(|n| n == self.left + more)
    }
    /// What encloses an access, as far as it is known to be the same in any order of the loops: nothing that depends on
    /// a variable that changes. Leaving out a condition asks for more than is needed. None if the index depends on one.
    fn known(&self, x: &Stage, a: &Access, changes: &HashSet<String>) -> Option<Vec<Ctx>> {
        let mut dirty: HashSet<String> = changes.union(&x.own).cloned().collect();
        let mut keep = vec![Ctx::For(x.var.clone(), x.lo.clone(), x.hi.clone())];
        for c in &a.path { match c {
            Ctx::For(_, l, h) => { if mentions(l, &dirty) || mentions(h, &dirty) { return None; } keep.push(c.clone()); }
            Ctx::Any(n, l, h) => if mentions(l, &dirty) || mentions(h, &dirty) { dirty.insert(n.clone()); } else { dirty.remove(n); keep.push(c.clone()); },
            Ctx::Let(n, _, i) => if mentions(i, &dirty) { dirty.insert(n.clone()); } else { dirty.remove(n); keep.push(c.clone()); },
            Ctx::If(i, _) => if !mentions(i, &dirty) && !loads(i) { keep.push(c.clone()); },
        } }
        if mentions(&a.idx, &dirty) || mentions(&x.lo, changes) || mentions(&x.hi, changes) { return None; }
        // Of the definitions, those that the rest needs.
        let mut need = HashSet::new(); said(&a.idx, &mut need);
        let mut r = vec![];
        for c in keep.into_iter().rev() {
            match &c {
                Ctx::Any(n, ..) if !need.contains(n) => continue,
                Ctx::For(_, l, h) | Ctx::Any(_, l, h) => { said(l, &mut need); said(h, &mut need); }
                Ctx::If(i, _) => said(i, &mut need),
                Ctx::Let(n, t, i) => { if !need.contains(n) { continue; } said(i, &mut need); if let Some(t) = t { for s in [&t.lo, &t.hi].into_iter().flatten() { said(s, &mut need); } } }
            }
            r.push(c);
        }
        r.reverse(); Some(r)
    }

    // ---- joining ----------------------------------------------------------
    /// Joins what can be joined of the loops from statement `i` on. Gives the statement after them if it did.
    fn row(&mut self, f: &mut Fn, env: &Env, i: usize) -> Option<usize> {
        let b = inside(&mut f.body, &self.at).clone();
        if !matches!(b[i].k, SK::For { .. } | SK::Expr(_)) { return None; }
        let (items, end, stop) = self.collect(&b, env, i);
        let stages: Vec<&Stage> = items.iter().filter_map(|x| if let Item::Stage(s) = &x.1 { Some(s) } else { None }).collect();
        if stages.len() < 2 {
            if let (1, Some(w)) = (stages.len(), stop) { if b.get(end).is_some_and(|s| matches!(&s.k, SK::For { .. }) || matches!(&s.k, SK::Expr(Expr { k: EK::Call(n, _), .. }) if self.prog.fns.iter().any(|f| f.name == *n && !f.std && f.params.iter().any(|p| matches!(p.1, Ty::Arr { .. }))))) { self.notes.push(Note { func: f.name.clone(), pos: b[i].pos, joined: false, lines: vec![format!("not joined with what follows: {w}")] }); } }
            return None;
        }
        let mut env = env.clone();
        let early: Vec<Stmt> = items.iter().filter_map(|x| if let Item::Early(s, _) = &x.1 { Some(s.clone()) } else { None }).collect();
        for s in &early { self.define(s, &mut env); }
        if !self.accepts(f, i, end, early.iter().cloned().chain(plain(&b[i..end], &early)).collect()) { return None; }
        let changes: HashSet<String> = stages.iter().flat_map(|s| s.sets.iter().cloned()).collect();
        let fail = |z: &mut Self, w: Vec<String>| { z.notes.push(Note { func: f.name.clone(), pos: b[i].pos, joined: false, lines: w }); None };

        // Each stage goes to the last group it reads from, if nothing after that group is in its way.
        let mut groups: Vec<Group> = vec![];
        let (mut why, mut lines) = (vec![], vec![]);
        for j in 0..stages.len() {
            let mut place = None;
            for g in (0..groups.len()).rev() {
                let flows = groups[g].iter().any(|&(s, _)| stages[s].acc.iter().any(|a| a.write && stages[j].acc.iter().any(|r| r.arr == a.arr)));
                if flows {
                    let mut behind = 0; let mut ok = true; let mut told = vec![];
                    // Each turn of such a stage goes through many rows. Two of them, one after the other, can keep their array
                    // in the cache for the whole loop; in turns they would push each other's out.
                    let wide: Vec<usize> = groups[g].iter().map(|x| x.0).filter(|&s| self.wide(stages[s], &env)).collect();
                    if let (Some(&s), true) = (wide.first(), self.wide(stages[j], &env)) { why.push(format!("{} and {}: each turn of both goes through many rows of an array", self.call(stages[s]), self.call(stages[j]))); break; }
                    for &(s, d) in &groups[g] {
                        match self.behind(f, i, end, &early, &b, stages[s], stages[j], &changes) {
                            Ok((k, t)) => { behind = behind.max(d + k); told.extend(t); }
                            Err(w) => { why.push(format!("{} and {}: {w}", self.call(stages[s]), self.call(stages[j]))); ok = false; break; }
                        }
                    }
                    if ok { place = Some((g, behind)); lines.extend(told); }
                    break;
                }
                if groups[g].iter().any(|&(s, _)| meets(stages[s], stages[j]).is_some()) { break; }
            }
            match place { Some((g, d)) => groups[g].push((j, d)), None => groups.push(vec![(j, 0)]) }
        }
        if groups.iter().all(|g| g.len() < 2) { if why.is_empty() { return None; } return fail(self, why); }

        let split: HashSet<usize> = groups.iter().filter(|g| g.len() > 1).flatten().filter_map(|&(s, _)| stages[s].call).collect();
        for small in [true, false] {
            let mut rings = vec![];
            let mut told = vec![];
            for (g, m) in groups.iter().enumerate() { if m.len() > 1 { for (arr, elem, len) in allocs(&b[..end], &early) {
                if !m.iter().any(|&(s, _)| stages[s].acc.iter().any(|a| a.arr == arr)) { continue; }
                if !small { told.push(format!("`{arr}` keeps its size: the smaller version was not accepted")); continue; }
                match self.ring(f, i, end, &early, &b, &stages, m, (&arr, &elem, &len), &env, &changes) { Ok(r) => { told.push(r.why.clone()); rings.push((g, r)); } Err(w) => told.push(format!("`{arr}` keeps its size: {w}")) }
            } } }
            // The definitions first, then the groups in order.
            let mut new: Vec<Stmt> = items.iter().filter_map(|x| match &x.1 { Item::Early(s, c) if c.is_none_or(|c| split.contains(&c)) => Some(s.clone()), _ => None }).collect();
            let mut before = b[..i].to_vec();
            for (_, r) in &rings { for s in new.iter_mut().chain(before.iter_mut()) { if let SK::Alloc { name, len, .. } = &mut s.k { if *name == r.arr { *len = if r.rows == 1 { r.row.by.clone() } else { bin(BinOp::Mul, int(r.rows, len.pos), r.row.by.clone()) }; } } } }
            let mut whole = HashSet::new();
            let mut heads = vec![];
            for (g, m) in groups.iter().enumerate() {
                if m.len() > 1 {
                    let rs: Vec<&Ring> = rings.iter().filter(|r| r.0 == g).map(|r| &r.1).collect();
                    new.push(self.join(&stages, m, &rs, &env, &changes));
                    heads.push(format!("joined into one loop: {}", m.iter().map(|&(s, d)| if d == 0 { self.call(stages[s]) } else { format!("{}, {d} turn{} behind", self.call(stages[s]), if d == 1 { "" } else { "s" }) }).collect::<Vec<_>>().join("; ")));
                } else {
                    let s = stages[m[0].0];
                    match s.call { Some(c) if !split.contains(&c) => if whole.insert(c) { new.push(b[c].clone()); }, _ => if let Some(w) = &s.was { new.push(w.clone()); } else { new.push(st(SK::For { var: s.var.clone(), lo: s.lo.clone(), hi: s.hi.clone(), inv: vec![], body: s.body.clone() }, s.pos)); } }
                }
            }
            let next = i + new.len();
            let all: Vec<Stmt> = before.into_iter().chain(new).collect();
            let more = split.iter().map(|&c| if let SK::Expr(Expr { k: EK::Call(n, _), .. }) = &b[c].k { self.checks[n] } else { 0 }).sum();
            if self.accepts_with(f, 0, end, all.clone(), more) {
                inside(&mut f.body, &self.at).splice(0..end, all);
                heads.extend(lines); heads.extend(told); heads.extend(why.into_iter().map(|w| format!("not joined: {w}")));
                self.notes.push(Note { func: f.name.clone(), pos: b[i].pos, joined: true, lines: heads });
                return Some(next);
            }
            if rings.is_empty() { break; }
        }
        fail(self, vec!["the joined loop was not accepted by the checker, so the program stays as it was".into()])
    }
    fn call(&self, s: &Stage) -> String { if s.name.is_empty() { format!("the loop at {}:{}", s.pos.line, s.pos.col) } else { format!("`{}` ({}:{})", s.name, s.pos.line, s.pos.col) } }

    /// Whether one turn goes through more than a few rows of an array: a loop inside it steps from row to row.
    fn wide(&self, x: &Stage, env: &Env) -> bool {
        x.acc.iter().any(|a| {
            let loc = locals(&a.path, env, &x.own);
            let Some(s) = sum(&a.idx, env, &loc, &x.own) else { return false };
            a.path.iter().any(|c| if let Ctx::For(n, l, h) = c {
                let far = s.iter().any(|(m, k)| m.contains(n) && (m.len() > 1 || k.abs() > MANY));
                let turns = sum(h, env, &loc, &x.own).zip(sum(l, env, &loc, &x.own)).and_then(|(h, l)| constant(&add(&h, &l, -1)?));
                far && turns.is_none_or(|t| t > MANY)
            } else { false })
        })
    }
    /// How many turns `y` must run behind `x`, which comes first in the program. If y's turn v runs after x's turn v + d,
    /// the only accesses that change places are those of turn u of x and turn v of y with u > v + d.
    /// None of them may touch the same element, unless both only read it.
    fn behind(&self, f: &Fn, i: usize, end: usize, early: &[Stmt], b: &[Stmt], x: &Stage, y: &Stage, changes: &HashSet<String>) -> Result<(i128, Vec<String>), String> {
        for (a, c) in [(x, y), (y, x)] { if let Some(v) = a.sets.iter().find(|v| c.names.contains(*v)) { return Err(format!("one changes `{v}` and the other uses it")); } }
        let pairs: Vec<(&Access, &Access)> = x.acc.iter().flat_map(|p| y.acc.iter().filter(move |q| p.arr == q.arr && (p.write || q.write)).map(move |q| (p, q))).collect();
        if pairs.is_empty() { return Ok((0, vec![])); }
        let mut asks = vec![];
        let mut text = vec![];
        for (p, q) in pairs {
            let (Some(pp), Some(qp)) = (self.known(x, p, changes), self.known(y, q, changes)) else { return Err(format!("an index into `{}` depends on a variable that changes", p.arr)) };
            // The second copy gets names of its own.
            let map: HashMap<String, String> = qp.iter().filter_map(|c| match c { Ctx::For(n, ..) | Ctx::Any(n, ..) | Ctx::Let(n, ..) => Some((n.clone(), format!("{n}'"))), _ => None }).collect();
            let mut qp = qp; let mut qi = q.idx.clone(); rename_expr(&mut qi, &map);
            for c in &mut qp { match c { Ctx::For(n, l, h) | Ctx::Any(n, l, h) => { *n = map[n].clone(); rename_expr(l, &map); rename_expr(h, &map); } Ctx::Let(n, t, v) => { *n = map[n].clone(); if let Some(t) = t { rename_sty(t, &map); } rename_expr(v, &map); } Ctx::If(v, _) => rename_expr(v, &map) } }
            text.push((p.arr.clone(), format!("{} != {}", show::expr(&p.idx), show::expr(&qi))));
            asks.push((pp, qp, bin(BinOp::Ne, p.idx.clone(), qi)));
        }
        for d in 0..=MOST_BEHIND {
            let probe = asks.iter().flat_map(|(pp, qp, ne)| {
                let pos = x.pos;
                let later = bin(BinOp::Gt, var(&x.var, pos), plus(var(&format!("{}'", y.var), pos), d));
                nest(pp, nest(qp, vec![st(SK::If(later, vec![st(SK::Prove(ne.clone()), pos)], vec![]), pos)], pos), pos)
            });
            if self.accepts(f, i, end, early.iter().cloned().chain(probe).chain(plain(&b[i..end], early)).collect()) {
                let t = text.iter().map(|(a, t)| format!("proved for `{a}`, for all turns {} > {}' + {d}: {t}", x.var, y.var)).collect();
                return Ok((d, t));
            }
        }
        let arrs: HashSet<&String> = text.iter().map(|t| &t.0).collect();
        let mut arrs: Vec<String> = arrs.into_iter().map(|a| format!("`{a}`")).collect(); arrs.sort();
        Err(format!("not proved that the second can follow the first within {MOST_BEHIND} turns without touching the same elements of {}", arrs.join(", ")))
    }

    /// Whether an array can keep only the last rows. In turn t of the joined loop, a stage that runs S turns behind and uses row
    /// v + o in its own turn v uses row t + p, with p = o - S; a read may use
    /// several rows, then p is the last of them and `low` the first. The largest p of a write is `ahead`. Conditions:
    /// 1. Every index is row * length + place, with the place proved to be in 0..length, and row = v + o. So two elements that
    ///    are kept at the same place are a multiple of `rows` rows apart.
    /// 2. Every p is in ahead - rows < p <= ahead. So while a row is in use, no other row has its place.
    /// 3. When a row is used first, its place holds what the large array holds there, and not what an older row left:
    ///    a. one stage writes, always row `ahead`, and the same places in each row: the others have never been written; or
    ///    b. the first stage that writes a row writes all of it, and no other stage writes a row that this one does not; or
    ///    c. the row is cleared at the start of the turn.
    ///    In a and b, no read of row `ahead` comes before that stage has written it. Rows before its first are zero in both
    ///    versions: no row that is kept at the same place has been written yet. Rows after its last are cleared, unless it is
    ///    proved that nobody reads them.
    #[allow(clippy::too_many_arguments)]
    fn ring(&self, f: &Fn, i: usize, end: usize, early: &[Stmt], b: &[Stmt], stages: &[&Stage], m: &Group, (arr, elem, len): (&str, &STy, &Expr), env: &Env, changes: &HashSet<String>) -> Result<Ring, String> {
        struct Use<'u> { order: usize, k: usize, a: &'u Access, path: Vec<Ctx>, row: Sum, low: i128, p: i128, place: Sum }
        let no = |s: &str| Err(s.to_string());
        let here: HashSet<usize> = m.iter().map(|x| x.0).collect();
        let used = |s: &[Stmt]| names(s).contains(arr);
        let others: Vec<Stmt> = b[..i].iter().filter(|s| !matches!(&s.k, SK::Alloc { name, .. } if name == arr)).cloned().collect();
        if used(&others) || used(&b[end..]) || stages.iter().enumerate().any(|(k, s)| !here.contains(&k) && s.acc.iter().any(|a| a.arr == arr)) { return no("it is also used outside the joined loop"); }
        let Some(row) = m.iter().find_map(|&(k, _)| stages[k].acc.iter().filter(|a| a.write && a.arr == arr).find_map(|a| row_in(stages[k], a, env))) else { return no("no stage writes it at turn * length of a row + place") };
        let mut uses = vec![];
        for (order, &(k, d)) in m.iter().enumerate() { for a in stages[k].acc.iter().filter(|a| a.arr == arr) {
            let s = stages[k];
            let Some(path) = self.known(s, a, changes) else { return no("an index depends on a variable that changes") };
            let dirty: HashSet<String> = changes.union(&s.own).cloned().collect();
            let Some(x) = sum(&a.idx, env, &locals(&a.path, env, &dirty), &dirty) else { return no("an index is not a sum of products") };
            let (r, place) = split(&x, &row);
            // A read may go through a few rows, as with `dy in -1..2`, or stop at the border, as with `max(y - 1, 0)`.
            let (low, high) = match offset(&r, &s.var) { Some(o) => (o, o), None if a.write => return no("an index that writes is not in a row at a fixed distance from the turn"),
                None => match self.span(f, i, end, early, b, &path, &write_sum(&r, a.idx.pos), &s.var) { Some(x) => x, None => return no("an index is not in a row near the turn") } };
            uses.push(Use { order, k, a, path, row: r, low: low - d, p: high - d, place });
        } }
        if !uses.iter().any(|u| !u.a.write) { return no("nothing reads it"); }
        let ahead = uses.iter().filter(|u| u.a.write).map(|u| u.p).max().unwrap();
        if uses.iter().any(|u| u.p > ahead) { return no("a row may be read before its turn"); }
        let back = ahead - uses.iter().map(|u| u.low).min().unwrap();
        let rows = (back as u128 + 1).next_power_of_two() as i128;
        // Not worth it, or not known to be.
        if let (Some(l), true) = (sum(len, env, &HashMap::new(), changes).and_then(|s| constant(&s)), row.num > 0) { if rows * row.num >= l { return no("it has few rows"); } }

        let ask = |p: Vec<Stmt>| self.accepts(f, i, end, early.iter().cloned().chain(p).chain(plain(&b[i..end], early)).collect());
        let pos = len.pos;
        let within = |x: Expr, lo: Expr, hi: Expr| st(SK::Prove(bin(BinOp::LAnd, bin(BinOp::Ge, x.clone(), lo), bin(BinOp::Lt, x, hi))), pos);
        if !ask(uses.iter().flat_map(|u| nest(&u.path, vec![within(write_sum(&u.place, pos), int(0, pos), row.by.clone())], pos)).collect()) { return Err(format!("not proved that each index stays in its row of {}", show::expr(&row.by))); }

        let writes: Vec<&Use> = uses.iter().filter(|u| u.a.write).collect();
        let first = writes.iter().filter(|u| u.p == ahead).min_by_key(|u| u.order).unwrap();
        let (fs, fo) = (stages[first.k], offset(&first.row, &stages[first.k].var).unwrap());
        let early_read = uses.iter().any(|u| !u.a.write && u.p == ahead && u.order <= first.order);
        // a. The same places in each row: only loops with bounds that do not depend on the turn.
        let same = writes.iter().all(|u| {
            let s = stages[u.k]; let dirty: HashSet<String> = changes.union(&s.own).cloned().collect(); let loc = locals(&u.a.path, env, &dirty);
            // A name that is not a sum hides what it depends on.
            let fixed = |x: &Sum| !inside_of(x).iter().any(|n| *n == s.var || dirty.contains(n) || u.a.path.iter().any(|c| matches!(c, Ctx::Let(l, ..) if l == n)));
            u.k == first.k && u.p == ahead && u.a.each_row && fixed(&u.place)
                && u.a.path.iter().all(|c| if let Ctx::For(_, l, h) = c { [l, h].into_iter().all(|x| sum(x, env, &loc, &dirty).is_some_and(|s| fixed(&s))) } else { true })
        });
        // b. A loop over all places of the row, and nothing around it.
        let full = |u: &&&Use| u.k == first.k && u.p == ahead && u.a.each_row && {
            let s = stages[u.k]; let dirty: HashSet<String> = changes.union(&s.own).cloned().collect(); let loc = locals(&u.a.path, env, &dirty);
            let loops: Vec<&Ctx> = u.a.path.iter().filter(|c| matches!(c, Ctx::For(..))).collect();
            matches!(loops[..], [Ctx::For(x, l, h)] if u.place == name(x) && sum(l, env, &loc, &dirty).is_some_and(|l| l.is_empty()) && sum(h, env, &loc, &dirty) == sum(&row.by, env, &loc, &dirty))
        };
        // The turn of the first stage that writes the same row.
        let turn = |u: &Use| write_sum(&add(&u.row, &number(1), -fo).unwrap(), pos);
        let whole = || writes.iter().any(|u| full(&u)) && ask(writes.iter().filter(|u| u.k != first.k || u.p != ahead).flat_map(|u| nest(&u.path, vec![within(turn(u), fs.lo.clone(), fs.hi.clone())], pos)).collect());
        let always = early_read || !(same || whole());
        let last = !always && !ask(uses.iter().filter(|u| !u.a.write).flat_map(|u| nest(&u.path, vec![st(SK::Prove(bin(BinOp::Lt, turn(u), fs.hi.clone())), pos)], pos)).collect());
        let why = format!("`{arr}` keeps {rows} row{} of {} instead of {}: no row is used more than {back} turn{} after it is first written{}", if rows == 1 { "" } else { "s" }, show::expr(&row.by), show::expr(len), if back == 1 { "" } else { "s" },
            if always { "; each row is cleared first, because it may be used where nothing has been written" } else if last { "; rows after the last written one are cleared, because they may be read" } else { "" });
        Ok(Ring { arr: arr.into(), elem: elem.p, row, rows, first: first.k, ahead, always, last, why })
    }

    /// Numbers a and b, as close as can be proved, with v + a <= row <= v + b.
    #[allow(clippy::too_many_arguments)]
    fn span(&self, f: &Fn, i: usize, end: usize, early: &[Stmt], b: &[Stmt], path: &[Ctx], row: &Expr, v: &str) -> Option<(i128, i128)> {
        let pos = row.pos;
        let ask = |o: BinOp, k: i128| { let p = nest(path, vec![st(SK::Prove(bin(o, row.clone(), plus(var(v, pos), k))), pos)], pos); self.accepts(f, i, end, early.iter().cloned().chain(p).chain(plain(&b[i..end], early)).collect()) };
        let edge = |o: BinOp, sign: i128| {
            if !ask(o, sign * MOST_BEHIND) { return None; }
            // Proved at `yes`, not at `no`.
            let (mut yes, mut no) = (MOST_BEHIND, -MOST_BEHIND - 1);
            while yes - no > 1 { let m = (yes + no).div_euclid(2); if ask(o, sign * m) { yes = m } else { no = m } }
            Some(sign * yes)
        };
        Some((edge(BinOp::Ge, -1)?, edge(BinOp::Le, 1)?))
    }
    /// Sets the new row of this turn to zero.
    fn clear(&mut self, r: &Ring, turn: &str, pos: Pos) -> Stmt {
        let x = self.fresh("place");
        let zero = e(match r.elem { P::Bool => EK::Bool(false), p if p.float() => EK::Float(0.0), _ => EK::Int(0) }, pos);
        st(SK::For { var: x.clone(), lo: int(0, pos), hi: r.row.by.clone(), inv: vec![], body: vec![st(SK::Store(r.arr.clone(), place(r, plus(var(turn, pos), r.ahead), var(&x, pos)), zero), pos)] }, pos)
    }
    /// The loop that runs the stages of a group together.
    fn join(&mut self, stages: &[&Stage], m: &Group, rings: &[&Ring], env: &Env, changes: &HashSet<String>) -> Stmt {
        let pos = stages[m[0].0].pos;
        let t = self.fresh("turn"); self.made.insert(t.clone());
        let none = HashMap::new();
        // The smallest first turn and the largest last one. Those that a number tells apart are decided here.
        let ends = |lo: bool| {
            let mut v: Vec<(Expr, Option<Sum>)> = vec![];
            for &(s, d) in m {
                let x = plus(if lo { stages[s].lo.clone() } else { stages[s].hi.clone() }, d);
                let s = sum(&x, env, &none, changes);
                let mut add_it = true;
                for o in v.iter_mut() { if let (Some(a), Some(b)) = (&s, &o.1) { if let Some(k) = add(a, b, -1).and_then(|d| constant(&d)) { if (k < 0) == lo && k != 0 { *o = (x.clone(), s.clone()); } add_it = false; break; } } }
                if add_it { v.push((x, s)); }
            }
            let one = v.len() == 1;
            let s = if one { v[0].1.clone() } else { None };
            (v.into_iter().map(|x| x.0).reduce(|a, b| { let p = a.pos; e(EK::Call(if lo { "min" } else { "max" }.into(), vec![a, b]), p) }).unwrap(), s)
        };
        let ((lo, slo), (hi, shi)) = (ends(true), ends(false));
        let mut body: Vec<Stmt> = rings.iter().filter(|r| r.always).map(|r| self.clear(r, &t, pos)).collect();
        for &(k, d) in m {
            let s = stages[k];
            let (a, z) = (plus(s.lo.clone(), d), plus(s.hi.clone(), d));
            let is = |x: &Expr, y: &Option<Sum>| sum(x, env, &none, changes).is_some_and(|x| y.as_ref() == Some(&x));
            let turn = |b: Vec<Stmt>| { let mut v = vec![st(SK::Let { name: s.var.clone(), mutable: false, ty: None, init: plus(var(&t, pos), -d) }, s.pos)]; v.extend(b); v };
            let mut inner = s.body.clone();
            for r in rings { let dirty = changes.union(&s.own).cloned().collect(); cut(&mut inner, r, env, &HashMap::new(), &dirty); }
            let inner = turn(inner);
            let conds: Vec<Expr> = [(!is(&a, &slo)).then(|| bin(BinOp::Ge, var(&t, pos), a)), (!is(&z, &shi)).then(|| bin(BinOp::Lt, var(&t, pos), z.clone()))].into_iter().flatten().collect();
            match conds.into_iter().reduce(|a, b| bin(BinOp::LAnd, a, b)) { Some(c) => body.push(st(SK::If(c, inner, vec![]), s.pos)),
                // The names of a stage end with it.
                None => body.push(st(SK::If(e(EK::Bool(true), pos), inner, vec![]), s.pos)) }
            let last: Vec<Stmt> = rings.iter().filter(|r| r.last && r.first == k).map(|r| self.clear(r, &t, pos)).collect();
            if !last.is_empty() { body.push(st(SK::If(bin(BinOp::Ge, var(&t, pos), z), last, vec![]), s.pos)); }
        }
        st(SK::For { var: t, lo, hi, inv: vec![], body }, pos)
    }
}
/// The length of a row: what the turn is multiplied with in the index of an access.
fn row_in(x: &Stage, a: &Access, env: &Env) -> Option<Row> {
    let s = sum(&a.idx, env, &locals(&a.path, env, &x.own), &x.own)?;
    let mut by = s.iter().filter(|(m, _)| m.contains(&x.var));
    let (Some((m, k)), None) = (by.next(), by.next()) else { return None };
    let pos = a.idx.pos;
    match &m[..] {
        [_] if *k > 1 => Some(Row { by: int(*k, pos), name: None, num: *k }),
        [a, b] if *k == 1 && a != b => { let w = if *a == x.var { b } else { a }; (env.contains_key(w) && !matches!(env[w], Known::Changes)).then(|| Row { by: var(w, pos), name: Some(w.clone()), num: 0 }) }
        _ => None,
    }
}
/// The statements of a row without the definitions that were moved in front.
fn plain<'b>(b: &'b [Stmt], early: &'b [Stmt]) -> impl Iterator<Item = Stmt> + 'b {
    let moved = |s: &Stmt| if let SK::Let { name, .. } | SK::Alloc { name, .. } = &s.k { early.iter().any(|x| matches!(&x.k, SK::Let { name: n, .. } | SK::Alloc { name: n, .. } if n == name)) } else { false };
    b.iter().filter(move |s| !moved(s)).cloned()
}
fn nest(path: &[Ctx], mut inner: Vec<Stmt>, pos: Pos) -> Vec<Stmt> {
    for c in path.iter().rev() { inner = match c {
        // A statement proved for every turn holds for every value in the range.
        Ctx::For(n, l, h) | Ctx::Any(n, l, h) => vec![st(SK::For { var: n.clone(), lo: l.clone(), hi: h.clone(), inv: vec![], body: inner }, pos)],
        Ctx::Let(n, t, i) => { inner.insert(0, st(SK::Let { name: n.clone(), mutable: false, ty: t.clone(), init: i.clone() }, pos)); inner }
        Ctx::If(x, true) => vec![st(SK::If(x.clone(), inner, vec![]), pos)],
        Ctx::If(x, false) => vec![st(SK::If(e(EK::Not(Box::new(x.clone())), pos), inner, vec![]), pos)],
    }; }
    inner
}
/// What keeps two stages in their order.
fn meets(x: &Stage, y: &Stage) -> Option<String> {
    for (a, b) in [(x, y), (y, x)] { if let Some(v) = a.sets.iter().find(|v| b.names.contains(*v)) { return Some(v.clone()); } }
    x.acc.iter().find(|a| y.acc.iter().any(|b| a.arr == b.arr && (a.write || b.write))).map(|a| a.arr.clone())
}
fn allocs(b: &[Stmt], early: &[Stmt]) -> Vec<(String, STy, Expr)> {
    let mut r: Vec<(String, STy, Expr)> = vec![];
    for s in b.iter().chain(early) { if let SK::Alloc { name, elem, len } = &s.k { if !r.iter().any(|x| x.0 == *name) { r.push((name.clone(), elem.clone(), len.clone())); } } }
    r
}
/// An expression as a sum of products of names. `loc` holds the definitions inside the stage.
fn sum(x: &Expr, env: &Env, loc: &HashMap<String, Sum>, dirty: &HashSet<String>) -> Option<Sum> {
    Some(match &x.k {
        EK::Int(c) => number(*c),
        EK::Var(n) => if let Some(s) = loc.get(n) { s.clone() } else if let Some(Known::Let(Expr { k, .. })) = env.get(n) {
            // Another name for a number or for a name that never changes.
            match k { EK::Int(c) => number(*c), EK::Var(m) if matches!(env.get(m), Some(Known::Fixed | Known::Let(_))) => sum(&e(k.clone(), x.pos), env, loc, dirty)?, _ => name(n) }
        } else { name(n) },
        EK::Neg(a) => add(&Sum::new(), &sum(a, env, loc, dirty)?, -1)?,
        EK::Cast(p, false, a) if p.int() => sum(a, env, loc, dirty)?,
        EK::Bin(BinOp::Add, a, b) => add(&sum(a, env, loc, dirty)?, &sum(b, env, loc, dirty)?, 1)?,
        EK::Bin(BinOp::Sub, a, b) => add(&sum(a, env, loc, dirty)?, &sum(b, env, loc, dirty)?, -1)?,
        EK::Bin(BinOp::Mul, a, b) => times(&sum(a, env, loc, dirty)?, &sum(b, env, loc, dirty)?)?,
        EK::Call(n, v) if n == "min" || n == "max" => name(&format!("{n}({})", v.iter().map(show::expr).collect::<Vec<_>>().join(", "))),
        _ => return None,
    })
}
fn learn(n: &str, init: &Expr, env: &Env, loc: &mut HashMap<String, Sum>, dirty: &HashSet<String>) {
    // Through a variable that changes, the definition and its later use would see two values.
    let s = if mentions(init, dirty) || loads(init) { None } else { sum(init, env, loc, dirty) };
    loc.insert(n.into(), s.unwrap_or_else(|| name(n)));
}
fn locals(path: &[Ctx], env: &Env, dirty: &HashSet<String>) -> HashMap<String, Sum> {
    let mut loc = HashMap::new();
    for c in path { match c { Ctx::Let(n, _, i) => learn(n, i, env, &mut loc, dirty), Ctx::For(n, ..) => { loc.insert(n.clone(), name(n)); } _ => {} } }
    loc
}
/// Where the element at `c` of a row is kept.
fn place(r: &Ring, row: Expr, c: Expr) -> Expr {
    if r.rows == 1 { return c; }
    let p = c.pos;
    let row = bin(BinOp::Mul, bin(BinOp::And, row, int(r.rows - 1, p)), r.row.by.clone());
    if matches!(c.k, EK::Int(0)) { row } else { bin(BinOp::Add, row, c) }
}
/// Sends every access to the array of `r` to the row kept for it.
fn cut(b: &mut [Stmt], r: &Ring, env: &Env, loc: &HashMap<String, Sum>, dirty: &HashSet<String>) {
    let mut loc = loc.clone();
    let to = |i: &mut Expr, loc: &HashMap<String, Sum>| { let (q, c) = split(&sum(i, env, loc, dirty).unwrap(), &r.row); *i = place(r, write_sum(&q, i.pos), write_sum(&c, i.pos)); };
    let fix = |x: &mut Expr, loc: &HashMap<String, Sum>| each_mut(x, &mut |x| if let EK::Index(a, i) = &mut x.k { if *a == r.arr { to(i, loc); } });
    for s in b { match &mut s.k {
        SK::Let { name, mutable, init, .. } => { if !*mutable { learn(name, &init.clone(), env, &mut loc, dirty); } fix(init, &loc); }
        SK::Assign(_, x) | SK::Prove(x) => fix(x, &loc),
        SK::Store(a, i, x) => { fix(i, &loc); fix(x, &loc); if *a == r.arr { to(i, &loc); } }
        SK::If(c, x, y) => { fix(c, &loc); cut(x, r, env, &loc, dirty); cut(y, r, env, &loc, dirty); }
        SK::For { var, lo, hi, body, .. } => { fix(lo, &loc); fix(hi, &loc); let mut l = loc.clone(); l.insert(var.clone(), name(var)); cut(body, r, env, &l, dirty); }
        _ => {}
    } }
}

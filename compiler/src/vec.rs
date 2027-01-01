//! Loop vectoriser (AVX2). It needs no run-time alias or bounds tests: arrays with different
//! roots never overlap (`&mut` is exclusive) and every access is already proved.
//!
//! Handles innermost single-block counted loops that carry the counter and reductions: values such
//! as a sum, for which the order of the turns does not matter (`Reduction`, below).
//! Floating-point results are bit-identical, because each lane does the scalar operations. Only
//! `+~` and `*~`, which give up the order in the source, are regrouped.
//!
//! A lane may be narrower than the type of the value it holds. The rule is that a lane of `bits`
//! bits holds the exact value modulo 2^bits. Addition, multiplication, the bit operations and left
//! shifts keep that by themselves. Right shifts, comparisons and the high half of a product read
//! the whole value, so their operands must be proved to fit the lane (`range`, below). Lanes of 8
//! and 16 bits rely only on ranges rebuilt here. See notes/design/narrow-lanes.md.
use crate::ir::*;
use crate::opt::{loops, preds, root, rpo};
use crate::skip::{self, Place, Skip};
use std::collections::{HashMap, HashSet};

/// Returns the loops that are left with what the vector loops do not do. `all`: jump over work wherever that
/// can be done, also where it is slower.
pub fn run(f: &mut Func, all: bool) -> Vec<B> {
    let mut rest = vec![];
    for (h, body) in loops(f) {
        if body.len() != 1 { continue; }
        let Some((lane, guard)) = try_loop(f, h, 1, all) else { continue };
        rest.push(h);
        // Narrow lanes leave up to 31 iterations over, so what is left is vectorised again.
        if lane < 4 { if let Some((again, _)) = try_loop(f, h, 4, all) { shortcut(f, guard, h, 32 / again); } }
    }
    rest
}

/// Loops too short for both vector loops go straight to the scalar loop `h` after one test, in front
/// of `guard`, instead of failing one test for each.
fn shortcut(f: &mut Func, guard: B, h: B, least: i64) {
    let mut first = f.blocks[guard].clone();
    let n = f.blocks.len();
    for (b, o) in f.blocks.iter_mut().enumerate() { if b != guard { match &mut o.term { Term::Jmp(t, _) => if *t == guard { *t = n }, Term::Br(_, t, _, e, _) => { if *t == guard { *t = n } if *e == guard { *e = n } } _ => {} } } }
    // The same test as the guard's, whose first instruction is the number of iterations it asks for.
    let mut new: HashMap<V, V> = HashMap::new();
    let count = first.params.len();
    for v in first.params.iter_mut().chain(&mut first.ins) {
        let (mut o, t) = (f.ops[*v as usize].clone(), f.ty[*v as usize]);
        o.map(&mut |x| *new.get(&x).unwrap_or(&x));
        if new.len() == count { o = Op::CI(least); }
        let w = f.val(o, t); new.insert(*v, w); *v = w;
    }
    let Term::Br(c, ..) = first.term else { unreachable!() };
    first.term = Term::Br(new[&c], guard, first.params.clone(), h, first.params.clone());
    f.blocks.push(first);
}

/// Copies of a small vector body between two tests of the counter, and the largest body, in
/// instructions without constants, that is copied. Measured (notes/design/unrolling.md): bodies of
/// up to 13 gain, one of 22 loses, and 8 copies add little to what 4 give.
const TURNS: i64 = 4;
const SMALL: usize = 12;

enum Plan { Scalar, Vector }

type Range = (i128, i128);
/// Every value a 64-bit register can hold, read as signed. Also means "nothing known".
const ANY: Range = (i64::MIN as i128, i64::MAX as i128);
fn within(a: Range, b: Range) -> bool { a.0 >= b.0 && a.1 <= b.1 }
fn unsigned(bits: u32) -> Range { (0, (1i128 << bits) - 1) }
fn signed(bits: u32) -> Range { (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1) }
/// A result computed exactly, or nothing known if the 64-bit operation would wrap.
fn exact64(r: Range) -> Range { if within(r, ANY) { r } else { ANY } }
/// A result of which only the low 32 bits are kept.
fn exact32(r: Range) -> Range { if within(r, unsigned(32)) { r } else { unsigned(32) } }
fn corners(a: Range, b: Range) -> Range { let c = [a.0 * b.0, a.0 * b.1, a.1 * b.0, a.1 * b.1]; (*c.iter().min().unwrap(), *c.iter().max().unwrap()) }
/// The range of `a o b`, as the machine computes it on 64-bit registers. `b` of a shift must be
/// a single value.
fn bin_range(o: BO, a: Range, b: Range) -> Range {
    // The smallest k with both operands in [-2^k, 2^k): bit operations stay in there.
    let span = || { let m = [a.0, a.1, b.0, b.1].iter().map(|&x| if x < 0 { -(x + 1) } else { x }).max().unwrap(); (m as u128 + 1).next_power_of_two() as i128 };
    let count = (b.0 == b.1 && (0..64).contains(&b.0)).then_some(b.0 as u32);
    match o {
        BO::Add => exact64((a.0 + b.0, a.1 + b.1)),
        BO::Sub => exact64((a.0 - b.1, a.1 - b.0)),
        BO::Mul => exact64(corners(a, b)),
        BO::Add32 => exact32((a.0 + b.0, a.1 + b.1)),
        BO::Sub32 => exact32((a.0 - b.1, a.1 - b.0)),
        BO::Mul32 => exact32(corners(a, b)),
        BO::And if a.0 >= 0 || b.0 >= 0 => (0, match (a.0 >= 0, b.0 >= 0) { (true, true) => a.1.min(b.1), (true, _) => a.1, _ => b.1 }),
        BO::Or | BO::Xor if a.0 >= 0 && b.0 >= 0 => (0, span() - 1),
        BO::And | BO::Or | BO::Xor => (-span(), span() - 1),
        BO::Shl => count.map_or(ANY, |k| exact64((a.0 << k, a.1 << k))),
        BO::Shl32 => count.map_or(unsigned(32), |k| if within(a, unsigned(32)) && k < 32 { exact32((a.0 << k, a.1 << k)) } else { unsigned(32) }),
        BO::Shr => count.map_or(ANY, |k| if a.0 >= 0 { (a.0 >> k, a.1 >> k) } else if k > 0 { (0, (u64::MAX >> k) as i128) } else { a }),
        BO::Sar => count.map_or(ANY, |k| (a.0 >> k, a.1 >> k)),
        _ => ANY,
    }
}
/// The range of a value, from what the machine does: loads and truncations extend from their type,
/// constants are themselves, and operations follow from their operands. A parameter is in the range
/// of its type. Anything else, such as a call result or an operation whose overflow was ruled out
/// only by a proof, is followed through its operands or not known.
fn range(f: &Func, v: V, memo: &mut HashMap<V, Range>) -> Range { range_at(f, v, memo, 0) }
fn range_at(f: &Func, v: V, memo: &mut HashMap<V, Range>, depth: u32) -> Range {
    if let Some(&r) = memo.get(&v) { return r; }
    let t = f.ty[v as usize];
    let of_type = if (t.int() || t == P::Bool) && t.size() < 8 { t.range() } else { ANY };
    // A long chain is not followed to its end: not knowing is always safe.
    let mut of = |x: V| if depth < 64 { range_at(f, x, memo, depth + 1) } else { ANY };
    let r = match f.ops[v as usize] {
        Op::CI(c) => (c as i128, c as i128),
        Op::Load(..) | Op::Param => of_type,
        Op::Cmp(..) | Op::FCmp(..) => (0, 1),
        Op::Un(UO::Wrap, a) => { let r = of(a); if within(r, of_type) { r } else { of_type } }
        Op::Sel(_, a, b) => { let (x, y) = (of(a), of(b)); (x.0.min(y.0), x.1.max(y.1)) }
        Op::Bin(o, a, b) => { let (x, y) = (of(a), of(b)); bin_range(o, x, y) }
        _ => ANY,
    };
    memo.insert(v, r);
    r
}

/// How a right shift is computed in lanes.
enum Shift {
    /// The same shift, logical or arithmetic, of every lane.
    Lane(BO),
    /// `(x * y) >> s` with 16 <= s < 32 and 16-bit operands: the high half of the 16x16 product,
    /// then a shift by s - 16. The operation, the two operands and that remaining shift.
    High(BO, V, V, u8),
}

/// The one place that decides how `v = x o k` (`o` a right shift) is computed with lanes of
/// `lane` bytes; `None` if it cannot be done exactly. A lane shift reads the lane as a whole value.
fn right_shift(f: &Func, inside: &HashSet<V>, v: V, o: BO, x: V, k: V, lane: i64, memo: &mut HashMap<V, Range>) -> Option<Shift> {
    let Op::CI(s) = f.ops[k as usize] else { return None };
    // There is no arithmetic shift of 64-bit lanes, but a value that is never negative needs none.
    if lane == 8 { return (o == BO::Shr || range(f, x, memo).0 >= 0).then_some(Shift::Lane(BO::Shr)); }
    let bits = 8 * lane as u32;
    // In 32-bit lanes the types can say enough: `sema` chose the shift by the type of its operand.
    let (t, tx) = (f.ty[v as usize], f.ty[x as usize]);
    if lane == 4 && t.size() <= 4 && (tx.size() < 4 || tx == t) { return Some(Shift::Lane(o)); }
    let r = range(f, x, memo);
    // A value that is never negative shifts in zeros, whichever shift the source used.
    if within(r, unsigned(bits)) { return Some(Shift::Lane(BO::Shr)); }
    if o == BO::Sar && within(r, signed(bits)) { return Some(Shift::Lane(BO::Sar)); }
    if lane != 2 || !(16..32).contains(&s) { return None; }
    // Look through truncations that change nothing, from a conversion in the source.
    let mut x = x;
    while let Op::Un(UO::Wrap, a) = f.ops[x as usize] { if !within(range(f, a, memo), f.ty[x as usize].range()) { break; } x = a; }
    let Op::Bin(m @ (BO::Mul | BO::Mul32), a, b) = f.ops[x as usize] else { return None };
    if !inside.contains(&x) { return None; }
    let (ra, rb) = (range(f, a, memo), range(f, b, memo));
    if within(ra, unsigned(16)) && within(rb, unsigned(16)) { return Some(Shift::High(BO::HiU, a, b, (s - 16) as u8)); }
    // Mul32 zero-extends, so a negative product would not shift like a signed one.
    if m == BO::Mul && within(ra, signed(16)) && within(rb, signed(16)) { return Some(Shift::High(BO::HiS, a, b, (s - 16) as u8)); }
    None
}

/// The one place that decides how 64-bit lanes multiply: only numbers that fit 32 bits can.
fn multiply64(f: &Func, a: V, b: V, memo: &mut HashMap<V, Range>) -> Option<BO> {
    let (ra, rb) = (range(f, a, memo), range(f, b, memo));
    if within(ra, signed(32)) && within(rb, signed(32)) { return Some(BO::MulLoS); }
    (within(ra, unsigned(32)) && within(rb, unsigned(32))).then_some(BO::MulLoU)
}

/// A parameter of the loop that every turn combines with new values by one operation that gives the
/// same result in any order and grouping: `s = s +% x`, `m = max(m, x)`, `f = f +~ x`. Nothing else
/// in the loop reads it, or any value between it and `next`, so partial results are never seen.
pub struct Reduction {
    pub param: V, pub op: Join,
    /// What is combined in, and whether it is subtracted.
    pub terms: Vec<(bool, V)>,
    /// The instructions that do it. The vector loop does not repeat them.
    pub path: Vec<V>,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Join {
    Op(BO),
    /// The smaller (`Lt`, `B`) or larger (`Gt`, `A`) value, by this comparison.
    Best(CC),
}

/// How a carried value `at` of type `t` follows from an earlier one.
pub enum Link {
    /// It is the same value modulo 2^bits.
    Same(V),
    /// `a op b`, or `a - b` if `minus`. `cond` is the comparison of a smaller or larger value.
    Join { op: Join, minus: bool, a: V, b: V, cond: Option<V> },
}
pub fn link(f: &Func, at: V, t: P) -> Option<Link> {
    // An operation as wide as the parameter keeps its value modulo 2^bits, whatever the sign.
    let same = f.ty[at as usize].int() && f.ty[at as usize].size() == t.size();
    let join = |o: BO, minus: bool, a: V, b: V| Some(Link::Join { op: Join::Op(o), minus, a, b, cond: None });
    match f.ops[at as usize] {
        Op::Un(UO::Wrap, a) if same => Some(Link::Same(a)),
        Op::Bin(o, a, b) => match o {
            BO::Add | BO::Mul | BO::And | BO::Or | BO::Xor if same => join(o, false, a, b),
            BO::Sub if same => join(BO::Add, true, a, b),
            BO::Add32 if t.size() == 4 => join(BO::Add, false, a, b),
            BO::Sub32 if t.size() == 4 => join(BO::Add, true, a, b),
            BO::Mul32 if t.size() == 4 => join(BO::Mul, false, a, b),
            BO::FAddR | BO::FMulR => join(o, false, a, b),
            _ => None,
        },
        Op::Sel(k, x, y) if f.ty[at as usize] == t => {
            let Op::Cmp(cc, p, q) = f.ops[k as usize] else { return None };
            let cc = match cc { CC::Lt | CC::Le => CC::Lt, CC::Gt | CC::Ge => CC::Gt, CC::B | CC::Be => CC::B, CC::A | CC::Ae => CC::A, _ => return None };
            let cc = if (p, q) == (x, y) { cc } else if (p, q) == (y, x) { cc.swap() } else { return None };
            Some(Link::Join { op: Join::Best(cc), minus: false, a: x, b: y, cond: Some(k) })
        }
        _ => None,
    }
}
/// The constant of type `t` that changes nothing when it is combined: -0.0 + x and 1.0 * x are x, for
/// every x.
pub fn nothing(op: Join, t: P) -> Option<Op> {
    Some(match op {
        Join::Op(BO::FAddR) => Op::CF(if t == P::F32 { 1 << 31 } else { 1 << 63 }),
        Join::Op(BO::FMulR) => Op::CF(if t == P::F32 { 1f32.to_bits() as u64 } else { 1f64.to_bits() }),
        Join::Op(BO::Add | BO::Or | BO::Xor) => Op::CI(0),
        Join::Op(BO::Mul) => Op::CI(1),
        Join::Op(BO::And) => Op::CI(crate::opt::wrap_to(-1, t)),
        Join::Best(cc) => Op::CI(if matches!(cc, CC::Gt | CC::A) { t.range().0 } else { t.range().1 } as i64),
        _ => return None,
    })
}

/// Recognises the loop parameter `param`, which the next turn receives as `next`.
fn reduction(f: &Func, bl: &Block, inside: &HashSet<V>, param: V, next: V) -> Option<Reduction> {
    let t = f.ty[param as usize];
    if f.ty[next as usize] != t || !(t.int() || t.float()) { return None; }
    let Term::Br(c, _, ta, ..) = &bl.term else { return None };
    let count = |v: V| bl.ins.iter().flat_map(|&i| f.ops[i as usize].uses()).chain([*c]).chain(ta.iter().copied()).filter(|&u| u == v).count();
    // Whether a value comes from the parameter. Instructions are in order, so one pass is enough.
    let mut from: HashSet<V> = HashSet::from([param]);
    for &v in &bl.ins { if f.ops[v as usize].uses().iter().any(|u| from.contains(u)) { from.insert(v); } }
    let (mut op, mut terms, mut path) = (None, vec![], vec![]);
    // `readers`: how many operands read `at` on the way to `next`. Any other reader would see it.
    let (mut at, mut readers) = (next, 1);
    while at != param {
        if !inside.contains(&at) || count(at) != readers { return None; }
        path.push(at); readers = 1;
        let (join, minus, a, b) = match link(f, at, t)? {
            Link::Same(a) => { at = a; continue }
            Link::Join { op, minus, a, b, cond } => {
                if let Some(k) = cond { if count(k) != 1 || !inside.contains(&k) { return None; } path.push(k); readers = 2; }
                (op, minus, a, b)
            }
        };
        if op.is_some_and(|o| o != join) { return None; }
        op = Some(join);
        let (carried, term) = match (from.contains(&a), from.contains(&b)) { (true, false) => (a, b), (false, true) if !minus => (b, a), _ => return None };
        terms.push((minus, term)); at = carried;
    }
    if count(param) != readers { return None; }
    Some(Reduction { param, op: op?, terms, path })
}

/// Whether a lane holds all of `x`, read as signed or as unsigned. In 32-bit lanes the type of a value
/// is trusted, except for constants.
fn whole(f: &Func, x: V, lane: i64, sign: bool, memo: &mut HashMap<V, Range>) -> bool {
    let (t, bits) = (f.ty[x as usize], 8 * lane as u32);
    let typed = lane == 4 && !matches!(f.ops[x as usize], Op::CI(_)) && t.int() && t.size() <= 4 && if sign { t != P::U32 } else { !t.signed() };
    typed || within(range(f, x, memo), if sign { signed(bits) } else { unsigned(bits) })
}

/// How a value of the body enters a partial result whose lanes may be wider.
enum Entry {
    /// As it is: the lanes are as wide, and the operation only needs the value modulo 2^bits.
    Same(V),
    /// Neighbouring lanes, read as whole numbers, signed or not, are added into each wider lane.
    Add(V, bool),
    /// The same for a product: the instruction multiplies and widens at once.
    Product(BO, V, V),
}
/// A reduction with lanes of `lane` bytes for the body: the operation on partial results, their
/// lanes, the type in which the joined result is read, and how each term enters.
struct Partial { op: BO, wide: i64, ty: P, neutral: Op, entries: Vec<(bool, Entry)> }

fn partial(f: &Func, r: &Reduction, lane: i64, plan: &HashMap<V, Plan>, inside: &HashSet<V>, memo: &mut HashMap<V, Range>) -> Option<Partial> {
    let t = f.ty[r.param as usize];
    let bits = 8 * lane as u32;
    let konst = |v: V| matches!(f.ops[v as usize], Op::CI(_) | Op::CF(_));
    let usable = |v: V| !inside.contains(&v) || konst(v) || matches!(plan.get(&v), Some(Plan::Vector)) && !matches!(f.ops[v as usize], Op::Cmp(..) | Op::FCmp(..));
    if !r.terms.iter().all(|&(_, x)| usable(x)) || !r.terms.iter().any(|(_, x)| matches!(plan.get(x), Some(Plan::Vector))) { return None; }
    let all = |sign: bool| -> P { match (lane, sign) { (1, true) => P::I8, (2, true) => P::I16, (4, true) => P::I32, (1, _) => P::U8, (2, _) => P::U16, (4, _) => P::U32, _ => P::I64 } };
    let same = || r.terms.iter().map(|&(m, x)| (m, Entry::Same(x))).collect();
    if t.float() {
        let Join::Op(op) = r.op else { return None };
        let neutral = nothing(r.op, t)?;
        return (t.size() == lane).then(|| Partial { op, wide: lane, ty: t, neutral, entries: same() });
    }
    let every = |sign: bool, memo: &mut HashMap<V, Range>| r.terms.iter().all(|&(_, x)| whole(f, x, lane, sign, memo));
    match r.op {
        Join::Best(cc) => {
            let most = matches!(cc, CC::Gt | CC::A);
            // Numbers below 2^63 have one order, signed or not. `s` itself may be anything: it is only
            // compared once, after the loop, as the source does.
            if matches!(cc, CC::A | CC::B) && r.terms.iter().any(|&(_, x)| range(f, x, memo).0 < 0) { return None; }
            let sign = lane == 8 || every(true, memo);
            if !sign && !every(false, memo) { return None; }
            let (low, high) = if sign { signed(bits) } else { unsigned(bits) };
            Some(Partial { op: match (most, sign) { (true, true) => BO::MaxS, (true, _) => BO::MaxU, (_, true) => BO::MinS, _ => BO::MinU }, wide: lane, ty: all(sign), neutral: Op::CI(if most { low } else { high } as i64), entries: same() })
        }
        Join::Op(op @ (BO::And | BO::Or | BO::Xor)) => {
            // A wider result is read from the lanes by extending them, so their top bit must say how.
            let sign = t.size() <= lane || every(true, memo);
            if !sign && !every(false, memo) { return None; }
            Some(Partial { op, wide: lane, ty: all(sign), neutral: Op::CI(if op == BO::And { -1 } else { 0 }), entries: same() })
        }
        Join::Op(BO::Mul) => (t.size() <= lane && (lane == 2 || lane == 4)).then(|| Partial { op: BO::Mul, wide: lane, ty: all(true), neutral: Op::CI(1), entries: same() }),
        Join::Op(BO::Add) => {
            if t.size() <= lane { return Some(Partial { op: BO::Add, wide: lane, ty: all(true), neutral: Op::CI(0), entries: same() }); }
            // Bytes are added eight at a time, other lanes in pairs.
            let wide = if lane == 2 && t.size() == 4 { 4 } else { 8 };
            let mut entries = vec![];
            for &(minus, x) in &r.terms {
                let e = match product(f, x, lane, wide, plan, inside, memo) {
                    Some(e) => e,
                    None => {
                        if whole(f, x, lane, false, memo) { Entry::Add(x, false) } else if whole(f, x, lane, true, memo) { Entry::Add(x, true) } else { return None }
                    }
                };
                entries.push((minus, e));
            }
            Some(Partial { op: BO::Add, wide, ty: if wide == 8 { P::I64 } else { P::I32 }, neutral: Op::CI(0), entries })
        }
        _ => None,
    }
}
/// `x` as a product that one instruction adds in pairs into lanes twice as wide, or wider.
fn product(f: &Func, mut x: V, lane: i64, wide: i64, plan: &HashMap<V, Plan>, inside: &HashSet<V>, memo: &mut HashMap<V, Range>) -> Option<Entry> {
    while let Op::Un(UO::Wrap, a) = f.ops[x as usize] { if !within(range(f, a, memo), f.ty[x as usize].range()) { return None; } x = a; }
    let Op::Bin(m @ (BO::Mul | BO::Mul32), a, b) = f.ops[x as usize] else { return None };
    if !inside.contains(&x) || ![a, b].iter().all(|v| !inside.contains(v) || matches!(f.ops[*v as usize], Op::CI(_)) || matches!(plan.get(v), Some(Plan::Vector))) { return None; }
    let (ra, rb) = (range(f, a, memo), range(f, b, memo));
    let whole = corners(ra, rb);
    // Mul32 keeps 32 bits and zero-extends.
    if m == BO::Mul32 && !within(whole, unsigned(32)) { return None; }
    if lane == 4 { return multiply64(f, a, b, memo).map(|o| Entry::Product(o, a, b)); }
    // Two products can reach 2^31, which only matters if the sum is widened again.
    let ok = lane == 2 && within(ra, signed(16)) && within(rb, signed(16)) && (wide == 4 || within((2 * whole.0, 2 * whole.1), signed(32)));
    ok.then_some(Entry::Product(BO::Madd, a, b))
}

/// Whether `v < bound` is known on the edge from `b` to `to`, because a branch on the way tests it.
fn below(f: &Func, preds: &[Vec<B>], b: B, to: B, v: V, bound: V, depth: u32) -> bool {
    if let Term::Br(c, t, _, e, _) = &f.blocks[b].term { if *t == to && *e != to {
        // Value numbering puts a constant second.
        if matches!(f.ops[*c as usize], Op::Cmp(CC::Lt, x, y) if (x, y) == (v, bound)) || matches!(f.ops[*c as usize], Op::Cmp(CC::Gt, y, x) if (x, y) == (v, bound)) { return true; }
    } }
    // Otherwise every way into `b` must establish it, for what each passes if `v` is a parameter.
    let at = f.blocks[b].params.iter().position(|&p| p == v);
    let born = |x: V| f.blocks[b].ins.contains(&x);
    depth > 0 && !preds[b].is_empty() && !born(v) && !born(bound) && !f.blocks[b].params.contains(&bound) && preds[b].iter().all(|&q| f.blocks[q].term.succ().iter().filter(|(s, _)| *s == b).all(|(_, a)| below(f, preds, q, b, at.map_or(v, |k| a[k]), bound, depth - 1)))
}

/// Combines two vectors of partial results.
fn join(o: BO, a: V, b: V, lanes: i64, put: &mut dyn FnMut(Op) -> V) -> V {
    // No instruction takes the larger or smaller of two 64-bit lanes.
    match o { BO::MaxS | BO::MinS if lanes == 4 => { let k = put(Op::VCmp(CC::Gt, a, b)); put(if o == BO::MaxS { Op::VSel(k, a, b) } else { Op::VSel(k, b, a) }) } _ => put(Op::VBin(o, a, b)) }
}

/// A comparison as the lanes compute it: `cc` on `a` and `b`, which may be the operands the other way
/// round, with the top bit of every lane inverted if `flip`; the mask means the opposite if `not`.
struct Test { cc: CC, a: V, b: V, flip: bool, not: bool }
/// The instruction that does a whole selection: `a > b ? a : b` and its relatives are the larger or the
/// smaller value. There is none for 64-bit lanes, and floats with a NaN or two zeros differ.
fn extreme(f: &Func, tests: &HashMap<V, Test>, sel: V, lane: i64) -> Option<(BO, V, V)> {
    let Op::Sel(c, x, y) = f.ops[sel as usize] else { return None };
    let &Test { cc, a, b, flip, not } = tests.get(&c)?;
    if cc != CC::Gt || lane == 8 || f.ty[a as usize].float() { return None; }
    let (x, y) = if not { (y, x) } else { (x, y) };
    let larger = if (x, y) == (a, b) { true } else if (x, y) == (b, a) { false } else { return None };
    Some((match (larger, flip) { (true, false) => BO::MaxS, (false, false) => BO::MinS, (true, true) => BO::MaxU, _ => BO::MinU }, a, b))
}
/// The one place that decides how `v`, a comparison, is computed with lanes of `lane` bytes.
/// Lanes compare as signed integers, so both sides must be exact there, or be exact as unsigned ones
/// and have their top bit inverted, which keeps the order. Each side is judged by itself: widening
/// conversions are gone by now, and `i64(a[i]) < n` compares an i32 with an i64.
fn test(f: &Func, v: V, lane: i64, memo: &mut HashMap<V, Range>) -> Option<Test> {
    let (cc, a, b) = match f.ops[v as usize] {
        Op::FCmp(cc, a, b) => return (f.ty[a as usize].size() == lane).then_some(Test { cc, a, b, flip: false, not: false }),
        Op::Cmp(cc, a, b) => (cc, a, b),
        _ => return None,
    };
    let unsigned = matches!(cc, CC::B | CC::Be | CC::A | CC::Ae);
    let mut all = |sign: bool| whole(f, a, lane, sign, memo) && whole(f, b, lane, sign, memo);
    let signed = all(true);
    let flip = if unsigned && lane == 8 { true } else if signed && !unsigned { false } else if all(false) { true } else { return None };
    let (cc, a, b, not) = match cc {
        CC::Gt | CC::A => (CC::Gt, a, b, false), CC::Lt | CC::B => (CC::Gt, b, a, false),
        CC::Le | CC::Be => (CC::Gt, a, b, true), CC::Ge | CC::Ae => (CC::Gt, b, a, true),
        // Equal lanes are equal however they are read.
        CC::Eq | CC::Ne => return Some(Test { cc: CC::Eq, a, b, flip: false, not: cc == CC::Ne }),
    };
    Some(Test { cc, a, b, flip, not })
}

/// A loop that can be computed in lanes of `lane` bytes: its counter and that parameter's position, the
/// limit, every value of the body, what it carries, and the plan.
struct Ready { iv: V, at: usize, bound: V, inside: HashSet<V>, reds: Vec<Reduction>, lane: i64, planned: Planned, skip: Option<Skip> }
/// Whether the loop of block `h` alone will be vectorised: the bytes of its lanes, the number of turns
/// of which the vector loops leave no multiple undone, and what a vector can jump over.
pub fn fits(f: &Func, h: B) -> Option<(i64, i64, Option<Skip>)> {
    let Ready { lane, skip, .. } = examine(f, h, 1)?;
    let last = if lane < 4 { examine(f, h, 4).map_or(lane, |r| r.lane) } else { lane };
    Some((lane, 32 / last, skip))
}
/// Everything that decides whether a loop is vectorised, with the narrowest exact lane of at least
/// `min` bytes. Changes nothing.
fn examine(f: &Func, h: B, min: i64) -> Option<Ready> {
    let bl = f.blocks[h].clone();
    let Term::Br(c, t, ta, exit, ea) = &bl.term else { return None };
    if *t != h || *exit == h { return None; }
    let Op::Cmp(CC::Lt, nx, bound) = f.ops[*c as usize] else { return None };
    let inside: HashSet<V> = bl.ins.iter().chain(&bl.params).copied().collect();
    let Op::Bin(BO::Add, iv, one) = f.ops[nx as usize] else { return None };
    let at = bl.params.iter().position(|&p| p == iv)?;
    if !matches!(f.ops[one as usize], Op::CI(1)) || ta[at] != nx || inside.contains(&bound) { return None; }
    // Everything else that the loop carries must be a reduction.
    let others = || (0..bl.params.len()).filter(|&k| k != at);
    let reds: Vec<Reduction> = others().map(|k| reduction(f, &bl, &inside, bl.params[k], ta[k])).collect::<Option<_>>()?;
    // The new exit can skip the old loop entirely, so no other block may read a value the old
    // loop defines. What the loop carries is the exception: the new exit hands it over.
    let escapes = |u: &V| inside.contains(u) && !ta.contains(u);
    if ea.iter().any(escapes) { return None; }
    if f.blocks.iter().enumerate().any(|(b, o)| b != h && (o.term.uses().iter().any(escapes) || o.ins.iter().any(|&v| f.ops[v as usize].uses().iter().any(escapes)))) { return None; }
    // `known` holds the ranges the plan was made with: emitting must decide from the very same ones.
    let (lane, planned) = [1i64, 2, 4, 8].into_iter().filter(|&w| w >= min).find_map(|w| plan_at(f, &bl, &inside, iv, &reds, w).map(|p| (w, p)))?;
    // Dependences: a stored array may only be read at the very same position.
    for (r, b, o) in &planned.stores { for (r2, b2, o2) in planned.loads.iter().chain(&planned.stores) { if r == r2 && (b != b2 || o != o2) { return None; } } }
    let scalar = planned.plan.iter().filter(|(_, p)| matches!(p, Plan::Scalar)).map(|(v, _)| *v).collect();
    let skip = skip::find(&skip::Body { f, bl: &bl, reds: &reds, scalar: &scalar, lane });
    Some(Ready { iv, at, bound, inside, reds, lane, planned, skip })
}

/// Vectorises the loop with the narrowest lane of at least `min` bytes that is exact. Returns that
/// lane and the block that decides whether the loop is long enough.
fn try_loop(f: &mut Func, h: B, min: i64, all: bool) -> Option<(i64, B)> {
    let Ready { iv, at, bound, inside, reds, lane, planned: Planned { plan, tests, stores, mut known, partials, .. }, skip } = examine(f, h, min)?;
    // Work that costs as much as a wrong guess of the jump is never slower to jump over, however often the
    // condition holds. For less, `flatten` decides, because it knows what the alternative is.
    let skip = skip.filter(|s| all || s.work >= skip::MISS || f.rare.contains(&h));
    let bl = f.blocks[h].clone();
    let Term::Br(c, _, ta, exit, ea) = &bl.term else { unreachable!() };
    let others = || (0..bl.params.len()).filter(|&k| k != at);
    let vf = 32 / lane;

    // A loop that tests at the bottom may be entered with the counter at or past the limit.
    let order = rpo(f);
    let ps = preds(f, &order);
    let tested = ps[h].iter().filter(|&&b| b != h).all(|&b| f.blocks[b].term.succ().iter().filter(|(s, _)| *s == h).all(|(_, a)| below(f, &ps, b, h, a[at], bound, 4)));

    // Build: guard -> preheader -> (unrolled loop ->) vector loop -> exit test -> scalar remainder
    // (the old loop).
    let d = bl.depth;
    let base = f.blocks.len();
    let (guard, pre, vh, ve, out_edge) = (base, base + 1, base + 2, base + 3, base + 4);
    let ty = f.ty[iv as usize];
    for b in 0..base { if b != h { match &mut f.blocks[b].term { Term::Jmp(t, _) => if *t == h { *t = guard }, Term::Br(_, t, _, e, _) => { if *t == h { *t = guard } if *e == h { *e = guard } } _ => {} } } }
    let mk = |f: &mut Func, o: Op, t: P, l: i64| -> V { let v = f.val(o, t); f.lanes[v as usize] = l as u8; v };
    // A parameter for each one of the old loop, in its order.
    let like = |f: &mut Func| -> Vec<V> { bl.params.iter().map(|&p| { let t = f.ty[p as usize]; f.val(Op::Param, t) }).collect() };
    let entry = like(f);
    let g0 = entry[at];
    let k = mk(f, Op::CI(vf), ty, 1);
    let rem = mk(f, Op::Bin(BO::Sub, bound, g0), ty, 1);
    let under = mk(f, Op::Cmp(CC::Lt, g0, bound), P::Bool, 1);
    let long = mk(f, Op::Cmp(CC::Ae, rem, k), P::Bool, 1); // unsigned, exact when `under`
    let gc = if tested { long } else { mk(f, Op::Bin(BO::And, under, long), P::Bool, 1) };
    f.blocks.push(Block { params: entry.clone(), ins: if tested { vec![k, rem, long] } else { vec![k, rem, under, long, gc] }, term: Term::Br(gc, pre, vec![], h, entry.clone()), depth: d - 1 });
    let lim = mk(f, Op::Bin(BO::Sub, bound, k), ty, 1); // bound - vf >= g0, so it cannot wrap
    let mut pins = vec![lim];
    let i = mk(f, Op::Param, ty, 1);
    let mut m: HashMap<V, V> = HashMap::from([(iv, i)]);
    let mut splat: HashMap<V, V> = HashMap::new();
    let mut out = vec![];
    let path: HashSet<V> = reds.iter().flat_map(|r| &r.path).copied().collect();
    let mut vec_of = |f: &mut Func, x: V, m: &HashMap<V, V>, pins: &mut Vec<V>| -> V {
        if inside.contains(&x) && matches!(plan[&x], Plan::Vector) { return m[&x]; }
        *splat.entry(x).or_insert_with(|| {
            let src = if inside.contains(&x) { let o = f.ops[x as usize].clone(); let t = f.ty[x as usize]; let n = mk(f, o, t, 1); pins.push(n); n } else { x };
            let t = f.ty[x as usize]; let s = mk(f, Op::VSplat(src), t, vf); pins.push(s); s
        })
    };
    let mut constant = HashMap::new();
    // A vector of one integer in every lane, made once, before the loop.
    let mut fill = |f: &mut Func, c: i64, width: i64, pins: &mut Vec<V>| -> V {
        *constant.entry((c, width)).or_insert_with(|| { let k = mk(f, Op::CI(c), P::I64, 1); let s = mk(f, Op::VSplat(k), P::I64, 32 / width); pins.extend([k, s]); s })
    };
    // Values with the top bit of their lanes inverted, for comparisons of unsigned lanes.
    let mut inverted: HashMap<V, V> = HashMap::new();
    // Masks for conditions that the loop does not change.
    let mut fixed: HashMap<V, V> = HashMap::new();
    // Comparisons that some selection reads as a mask.
    let masks: HashSet<V> = bl.ins.iter().filter_map(|&v| match f.ops[v as usize] { Op::Sel(c, ..) if extreme(f, &tests, v, lane).is_none() => Some(c), _ => None }).chain(skip.iter().flat_map(|s| s.when.iter().flatten().map(|l| l.0))).collect();
    // Where each instruction of `out` goes, as `skip` decided, and what those of `Work` are equal to without it.
    let mut own: Vec<Place> = vec![];
    let mut instead: HashMap<V, V> = HashMap::new();
    let mut now = Place::Head;
    for &v in bl.ins.iter().filter(|v| !path.contains(v)) {
        own.resize(out.len(), now);
        now = skip.as_ref().map_or(Place::Head, |s| s.place.get(&v).copied().unwrap_or(Place::Head));
        let mut o = f.ops[v as usize].clone();
        let t = f.ty[v as usize];
        if matches!(plan[&v], Plan::Scalar) { if v == *c { continue; } o.map(&mut |x| *m.get(&x).unwrap_or(&x)); let n = mk(f, o, t, 1); m.insert(v, n); out.push(n); continue; }
        let sc = |x: V, m: &HashMap<V, V>| *m.get(&x).unwrap_or(&x);
        let n = match o {
            Op::Load(b, x) => { let x = sc(x, &m); mk(f, Op::VLoad(b, x), t, vf) }
            Op::Store(p, b, x, y) => {
                let fits = p.float() || p.size() == lane || within(range(f, y, &mut known), unsigned(8 * p.size() as u32));
                let mut y = vec_of(f, y, &m, &mut pins); let x = sc(x, &m);
                // Packing to a narrower element saturates, so cut the value first.
                if !fits { let u = match p.size() { 1 => P::U8, 2 => P::U16, _ => P::U32 }; y = mk(f, Op::VUn(UO::Wrap, y), u, vf); out.push(y); }
                mk(f, Op::VStore(p, b, x, y), P::Bool, vf)
            }
            Op::Bin(o @ (BO::Shl | BO::Shl32), a, b) => {
                let Op::CI(c) = f.ops[b as usize] else { unreachable!() };
                let a = vec_of(f, a, &m, &mut pins); mk(f, Op::VShift(if o == BO::Shl32 { BO::Shl } else { o }, a, c as u8), t, vf)
            }
            Op::Bin(o @ (BO::Shr | BO::Sar), a, b) => match right_shift(f, &inside, v, o, a, b, lane, &mut known).expect("planned") {
                Shift::Lane(o) => { let Op::CI(c) = f.ops[b as usize] else { unreachable!() }; let a = vec_of(f, a, &m, &mut pins); mk(f, Op::VShift(o, a, c as u8), t, vf) }
                Shift::High(hi, p, q, rest) => {
                    let (p, q) = (vec_of(f, p, &m, &mut pins), vec_of(f, q, &m, &mut pins));
                    let n = mk(f, Op::VBin(hi, p, q), t, vf);
                    if rest == 0 { n } else { out.push(n); mk(f, Op::VShift(if hi == BO::HiU { BO::Shr } else { BO::Sar }, n, rest), t, vf) }
                }
            },
            Op::Bin(BO::Mul, a, b) if lane == 8 => { let o = multiply64(f, a, b, &mut known).expect("planned"); let (a, b) = (vec_of(f, a, &m, &mut pins), vec_of(f, b, &m, &mut pins)); mk(f, Op::VBin(o, a, b), t, vf) }
            Op::Bin(o, a, b) => { let (a, b) = (vec_of(f, a, &m, &mut pins), vec_of(f, b, &m, &mut pins)); let o = match o { BO::Add32 => BO::Add, BO::Sub32 => BO::Sub, BO::Mul32 => BO::Mul, o => o }; mk(f, Op::VBin(o, a, b), t, vf) }
            // Nothing to do if the type is at least as wide as the lane, or the value already fits it.
            Op::Un(UO::Wrap, a) if t.size() >= lane || within(range(f, a, &mut known), t.range()) => { let a = vec_of(f, a, &m, &mut pins); m.insert(v, a); continue }
            Op::Un(o, a) => { let a = vec_of(f, a, &m, &mut pins); mk(f, Op::VUn(o, a), t, vf) }
            // A mask. What uses it knows from `tests` whether it means the opposite.
            Op::Cmp(..) | Op::FCmp(..) => {
                if !masks.contains(&v) { continue; }
                let Test { cc, a, b, flip, .. } = tests[&v];
                let [a, b] = [a, b].map(|x| {
                    if !flip { return vec_of(f, x, &m, &mut pins); }
                    if let Some(&w) = inverted.get(&x) { return w; }
                    let top = i64::MIN >> (64 - 8 * lane);
                    let w = if let Op::CI(c) = f.ops[x as usize] { fill(f, c ^ top, lane, &mut pins) } else {
                        let (y, k) = (vec_of(f, x, &m, &mut pins), fill(f, top, lane, &mut pins));
                        let w = mk(f, Op::VBin(BO::Xor, y, k), P::I64, vf);
                        if inside.contains(&x) { out.push(w) } else { pins.push(w) }
                        w
                    };
                    inverted.insert(x, w); w
                });
                mk(f, Op::VCmp(cc, a, b), P::I64, vf)
            }
            Op::Sel(c, x, y) => if let Some((o, a, b)) = extreme(f, &tests, v, lane) { let (a, b) = (vec_of(f, a, &m, &mut pins), vec_of(f, b, &m, &mut pins)); mk(f, Op::VBin(o, a, b), t, vf) } else {
                let (mask, not) = match tests.get(&c) {
                    Some(test) => (m[&c], test.not),
                    // Decided before the loop: the same answer in every lane.
                    None => (*fixed.entry(c).or_insert_with(|| { let z = mk(f, Op::CI(0), P::I64, 1); let n = mk(f, Op::Bin(BO::Sub, z, c), P::I64, 1); let s = mk(f, Op::VSplat(n), P::I64, vf); pins.extend([z, n, s]); s }), false),
                };
                let (x, y) = if not { (y, x) } else { (x, y) };
                let zero = |f: &Func, x: V| matches!(f.ops[x as usize], Op::CI(0) | Op::CF(0));
                // Every bit set is what the mask holds already.
                if zero(f, y) && matches!(f.ops[x as usize], Op::CI(k) if k << (64 - 8 * lane) >> (64 - 8 * lane) == -1) { m.insert(v, mask); continue; }
                let o = if zero(f, y) { Op::VBin(BO::And, mask, vec_of(f, x, &m, &mut pins)) } else if zero(f, x) { Op::VBin(BO::AndN, mask, vec_of(f, y, &m, &mut pins)) }
                    else { let (x, y) = (vec_of(f, x, &m, &mut pins), vec_of(f, y, &m, &mut pins)); Op::VSel(mask, x, y) };
                mk(f, o, t, vf)
            }
            _ => unreachable!(),
        };
        m.insert(v, n); out.push(n);
    }
    own.resize(out.len(), now);
    if let Some(s) = &skip {
        // An inverted value belongs to the value, not to the first comparison that reads it.
        for (x, w) in &inverted { if let Some(k) = out.iter().position(|o| o == w) { own[k] = s.place[x]; } }
        for (&v, &x) in &s.instead { let x = vec_of(f, x, &m, &mut pins); instead.insert(m[&v], x); }
    }
    // The partial results: one vector for each reduction, which starts with the value that changes
    // nothing. What the reduction held before the loop joins them after it.
    let (mut acc, mut acc_next, mut start) = (vec![], vec![], vec![]);
    for (n, (r, p)) in reds.iter().zip(&partials).enumerate() {
        let (t, lanes) = (if p.ty.float() { p.ty } else { P::I64 }, 32 / p.wide);
        // If every vector jumps over the terms, what a partial result starts with is what it ends with. The
        // lowest number of a lane may then not be the lowest of the type, so start with that, which fits
        // the lanes because the terms contain it.
        let over = skip.as_ref().is_some_and(|s| s.terms[n].contains(&Place::Work));
        let neutral = if over { nothing(r.op, f.ty[r.param as usize]).expect("a term that can be left out") } else { p.neutral.clone() };
        let first = match neutral { Op::CI(c) => fill(f, c, p.wide, &mut pins), ref o => { let k = mk(f, o.clone(), t, 1); let s = mk(f, Op::VSplat(k), t, lanes); pins.extend([k, s]); s } };
        let a = mk(f, Op::Param, t, lanes);
        let mut sum = a;
        for (k, (minus, e)) in p.entries.iter().enumerate() {
            let before = sum;
            let of = |width: i64| (t, 32 / width);
            let mut put = |f: &mut Func, o: Op, (t, lanes): (P, i64)| -> V { let v = mk(f, o, t, lanes); out.push(v); v };
            // A vector of whole numbers, the width of its lanes, and whether they are signed.
            let (mut x, mut width, mut sign) = match *e {
                Entry::Same(x) => (vec_of(f, x, &m, &mut pins), p.wide, true),
                Entry::Add(x, sign) => (vec_of(f, x, &m, &mut pins), lane, sign),
                Entry::Product(BO::Madd, x, y) => { let (x, y) = (vec_of(f, x, &m, &mut pins), vec_of(f, y, &m, &mut pins)); (put(f, Op::VBin(BO::Madd, x, y), of(4)), 4, true) }
                Entry::Product(o, x, y) => {
                    let (x, y) = (vec_of(f, x, &m, &mut pins), vec_of(f, y, &m, &mut pins));
                    let even = put(f, Op::VBin(o, x, y), of(8));
                    let (x, y) = (put(f, Op::VShift(BO::Shr, x, 32), of(8)), put(f, Op::VShift(BO::Shr, y, 32), of(8)));
                    let odd = put(f, Op::VBin(o, x, y), of(8));
                    (put(f, Op::VBin(BO::Add, even, odd), of(8)), 8, true)
                }
            };
            while width < p.wide {
                (x, width, sign) = match (width, sign) {
                    (1, _) => {
                        // Signed bytes are moved up by 128, and eight times 128 is taken off the sum.
                        let y = if sign { let k = fill(f, -128, 1, &mut pins); put(f, Op::VBin(BO::Xor, x, k), of(1)) } else { x };
                        let z = fill(f, 0, 8, &mut pins);
                        let y = put(f, Op::VBin(BO::Sad, y, z), of(8));
                        (if sign { let k = fill(f, 8 * 128, 8, &mut pins); put(f, Op::VBin(BO::Sub, y, k), of(8)) } else { y }, 8, true)
                    }
                    (2, true) => { let k = fill(f, 1, 2, &mut pins); (put(f, Op::VBin(BO::Madd, x, k), of(4)), 4, true) }
                    // An element loaded only to be widened is loaded in halves, if no store of this turn
                    // can come in between.
                    (_, true) if stores.is_empty() && matches!(f.ops[x as usize], Op::VLoad(..)) => {
                        let Op::VLoad(b, at) = f.ops[x as usize] else { unreachable!() };
                        // The sign is that of the value, not of the array: a conversion may have changed it.
                        let (e, l) = (if f.ty[x as usize].size() == 4 { P::I32 } else { f.ty[x as usize] }, f.lanes[x as usize] as i64 / 2);
                        let k = put(f, Op::CI(l), (ty, 1)); let next = put(f, Op::Bin(BO::Add, at, k), (ty, 1));
                        let (low, high) = (put(f, Op::VLoad(b, at), (e, l)), put(f, Op::VLoad(b, next), (e, l)));
                        (put(f, Op::VBin(BO::Add, low, high), of(8)), 8, true)
                    }
                    (_, true) => { let (low, high) = (put(f, Op::VWide(false, true, x), of(8)), put(f, Op::VWide(true, true, x), of(8))); (put(f, Op::VBin(BO::Add, low, high), of(8)), 8, true) }
                    (w, false) => {
                        let (k, b) = (fill(f, (1 << (8 * w)) - 1, 2 * w, &mut pins), 8 * w as u8);
                        let (low, high) = (put(f, Op::VBin(BO::And, x, k), of(2 * w)), put(f, Op::VShift(BO::Shr, x, b), of(2 * w)));
                        (put(f, Op::VBin(BO::Add, low, high), of(2 * w)), 2 * w, true)
                    }
                };
            }
            sum = if *minus { put(f, Op::VBin(BO::Sub, sum, x), of(p.wide)) } else { join(p.op, sum, x, lanes, &mut |o| put(f, o, of(p.wide))) };
            let place = skip.as_ref().map_or(Place::Head, |s| s.terms[n][k]);
            own.resize(out.len(), place);
            if place == Place::Work { let b = *instead.get(&before).unwrap_or(&before); instead.insert(sum, b); }
        }
        acc.push(a); acc_next.push(sum); start.push(first);
        debug_assert!(f.ty[r.param as usize].size() <= p.wide || !matches!(p.op, BO::Add));
    }
    let k2 = mk(f, Op::CI(vf), ty, 1);
    let ni = mk(f, Op::Bin(BO::Add, i, k2), ty, 1);
    let vc = mk(f, Op::Cmp(CC::Le, ni, lim), P::Bool, 1);
    out.extend([k2, ni, vc]);
    // After the vectors: the partial results become numbers, and join what came in.
    let e = mk(f, Op::Param, ty, 1);
    let ec = mk(f, Op::Cmp(CC::Lt, e, bound), P::Bool, 1);
    let ends: Vec<V> = acc.iter().map(|&a| { let (t, l) = (f.ty[a as usize], f.lanes[a as usize]); mk(f, Op::Param, t, l as i64) }).collect();
    let mut gather = vec![];
    let mut done = vec![e; bl.params.len()];
    for (((r, p), &v), k) in reds.iter().zip(&partials).zip(&ends).zip(others()) {
        let (t, before) = (f.ty[r.param as usize], entry[k]);
        let mut put = |f: &mut Func, o: Op, t: P| -> V { let v = mk(f, o, t, 1); gather.push(v); v };
        done[k] = match r.op {
            Join::Best(cc) => {
                let best = |f: &mut Func, put: &mut dyn FnMut(&mut Func, Op, P) -> V, a: V, b: V, t: P| { let c = put(f, Op::Cmp(cc, a, b), P::Bool); put(f, Op::Sel(c, a, b), t) };
                let most = if p.wide == 8 {
                    let n: Vec<V> = (0..4).map(|l| put(f, Op::VLane(l, v), P::I64)).collect();
                    let (a, b) = (best(f, &mut put, n[0], n[1], P::I64), best(f, &mut put, n[2], n[3], P::I64)); best(f, &mut put, a, b, P::I64)
                } else { put(f, Op::VFold(p.op, v), p.ty) };
                best(f, &mut put, before, most, t)
            }
            Join::Op(o) => {
                let all = put(f, Op::VFold(p.op, v), p.ty);
                let n = put(f, Op::Bin(o, before, all), t);
                if t.float() || t.size() == 8 { n } else { put(f, Op::Un(UO::Wrap, n), t) }
            }
        };
    }
    gather.push(ec);
    let with = |first: V, rest: &[V]| -> Vec<V> { let mut v = vec![first]; v.extend(rest); v };
    // A small body gets a loop of TURNS copies in front of the vector loop, if that loop is not
    // itself a remainder. The loop control and the test are then paid once for all the copies.
    let body = out[..out.len() - 3].to_vec();
    let small = body.iter().filter(|&&v| !matches!(f.ops[v as usize], Op::CI(_))).count() <= SMALL;
    let unrolled = if min == 1 && small && skip.is_none() {
        // The guard has established `g0 <= lim`, so the difference is exact read as unsigned, and
        // `last` cannot wrap where it is used.
        let left = mk(f, Op::Bin(BO::Sub, lim, g0), ty, 1);
        let more = mk(f, Op::CI((TURNS - 1) * vf), ty, 1);
        let last = mk(f, Op::Bin(BO::Sub, lim, more), ty, 1);
        let enough = mk(f, Op::Cmp(CC::Ae, left, more), P::Bool, 1);
        pins.extend([left, more, last, enough]);
        Some((base + 5, last, enough))
    } else { None };
    f.blocks.push(Block { params: vec![], ins: pins, term: match unrolled { Some((main, _, enough)) => Term::Br(enough, main, with(g0, &start.iter().flat_map(|&s| vec![s; TURNS as usize]).collect::<Vec<_>>()), vh, with(g0, &start)), None => Term::Jmp(vh, with(g0, &start)) }, depth: d - 1 });
    let mut round = Block { params: with(i, &acc), ins: out, term: Term::Br(vc, vh, with(ni, &acc_next), ve, with(ni, &acc_next)), depth: if unrolled.is_some() { d - 1 } else { d } };
    let mut apart = vec![];
    if let Some(s) = &skip {
        own.resize(round.ins.len(), Place::Tail);
        let part = |p: Place| -> Vec<V> { round.ins.iter().zip(&own).filter(|(_, q)| **q == p).map(|(v, _)| *v).collect() };
        let (mut head, work, tail) = (part(Place::Head), part(Place::Work), part(Place::Tail));
        // The lanes in which the work matters: any of the cases, each of which is all of its comparisons.
        let mut ones = None;
        let mut put = |f: &mut Func, o: Op, t: P, l: i64| -> V { let v = mk(f, o, t, l); head.push(v); v };
        let mut some = None;
        for case in &s.when {
            let mut all: Option<V> = None;
            // The comparisons that are used as they are go first: the others can be taken away from them.
            let mut each: Vec<(V, bool)> = case.iter().map(|&(c, t)| match tests.get(&c) { Some(test) => (m[&c], t != test.not), None => (fixed[&c], t) }).collect();
            each.sort_by_key(|e| !e.1);
            for (k, t) in each {
                let a = match all { Some(a) => a, None if t => { all = Some(k); continue } None => *ones.get_or_insert_with(|| { let (c, s) = (mk(f, Op::CI(-1), P::I64, 1), mk(f, Op::VSplat(0), P::I64, vf)); f.ops[s as usize] = Op::VSplat(c); f.blocks[pre].ins.extend([c, s]); s }) };
                all = Some(put(f, if t { Op::VBin(BO::And, a, k) } else { Op::VBin(BO::AndN, k, a) }, P::I64, vf));
            }
            let all = all.expect("a case compares something");
            some = Some(some.map_or(all, |s| put(f, Op::VBin(BO::Or, s, all), P::I64, vf)));
        }
        let any = put(f, Op::VAny(some.expect("a condition")), P::Bool, 1);
        // What the rest reads of the work arrives as a parameter. Without the work it is what it is then known
        // to be, or, if nothing will read it, whatever is at hand.
        let read: HashSet<V> = tail.iter().flat_map(|&v| f.ops[v as usize].uses()).chain(round.term.uses()).collect();
        let over: Vec<V> = work.iter().copied().filter(|v| read.contains(v)).collect();
        let without: Vec<V> = over.iter().map(|v| *instead.get(v).unwrap_or(&some.unwrap())).collect();
        let ps: Vec<V> = over.iter().map(|&v| { let (t, l) = (f.ty[v as usize], f.lanes[v as usize]); mk(f, Op::Param, t, l as i64) }).collect();
        let mut of = |v: V| over.iter().position(|&o| o == v).map_or(v, |k| ps[k]);
        for &v in &tail { f.ops[v as usize].map(&mut of); }
        round.term.map(&mut of);
        let (at, end) = (base + 5, base + 6);
        apart = vec![Block { params: vec![], ins: work, term: Term::Jmp(end, over.clone()), depth: d }, Block { params: ps, ins: tail, term: round.term, depth: d }];
        round = Block { params: round.params, ins: head, term: Term::Br(any, at, vec![], end, without), depth: d };
    }
    f.blocks.push(round);
    f.blocks.push(Block { params: with(e, &ends), ins: gather, term: Term::Br(ec, h, done.clone(), out_edge, done), depth: d - 1 });
    // Both ways out meet here, with the final values as parameters.
    let last = like(f);
    let to_last = |x: V| ta.iter().position(|&n| n == x).map_or(x, |k| last[k]);
    for b in 0..base { if b != h {
        for v in f.blocks[b].ins.clone() { f.ops[v as usize].map(&mut |x| to_last(x)); }
        f.blocks[b].term.map(&mut |x| to_last(x));
    } }
    let ea = ea.iter().map(|a| to_last(*a)).collect();
    f.blocks.push(Block { params: last, ins: vec![], term: Term::Jmp(*exit, ea), depth: d - 1 });
    f.blocks.extend(apart);
    if let Some((main, last, _)) = unrolled {
        let j = mk(f, Op::Param, ty, 1);
        let mut ins = vec![];
        let mut at = j;
        // Every copy has partial results of its own, so that no copy waits for another.
        let own: Vec<Vec<V>> = acc.iter().map(|&a| (0..TURNS).map(|_| { let (t, l) = (f.ty[a as usize], f.lanes[a as usize]); mk(f, Op::Param, t, l as i64) }).collect()).collect();
        let mut own_next = vec![vec![]; acc.len()];
        for turn in 1..=TURNS {
            let mut new: HashMap<V, V> = HashMap::from([(i, at)]);
            for (a, o) in acc.iter().zip(&own) { new.insert(*a, o[turn as usize - 1]); }
            for &v in &body {
                let (mut o, t, l) = (f.ops[v as usize].clone(), f.ty[v as usize], f.lanes[v as usize]);
                o.map(&mut |x| *new.get(&x).unwrap_or(&x));
                let n = mk(f, o, t, l as i64); new.insert(v, n); ins.push(n);
            }
            for (n, o) in acc_next.iter().zip(&mut own_next) { o.push(new[n]); }
            let k = mk(f, Op::CI(turn * vf), ty, 1);
            at = mk(f, Op::Bin(BO::Add, j, k), ty, 1); ins.extend([k, at]);
        }
        let again = mk(f, Op::Cmp(CC::Le, at, last), P::Bool, 1); ins.push(again);
        // Fewer than TURNS are left: the vector loop does them one by one, if there is any.
        let one = mk(f, Op::Cmp(CC::Le, at, lim), P::Bool, 1);
        let mut merge = vec![];
        let merged: Vec<V> = own_next.iter().zip(&partials).map(|(o, p)| {
            let mut left = o.clone();
            while left.len() > 1 { left = left.chunks(2).map(|c| { let (t, l) = (f.ty[c[0] as usize], f.lanes[c[0] as usize] as i64); join(p.op, c[0], c[1], l, &mut |o| { let v = mk(f, o, t, l); merge.push(v); v }) }).collect(); }
            left[0]
        }).collect();
        merge.push(one);
        f.blocks.push(Block { params: with(j, &own.concat()), ins, term: Term::Br(again, main, with(at, &own_next.concat()), main + 1, vec![]), depth: d });
        f.blocks.push(Block { params: vec![], ins: merge, term: Term::Br(one, vh, with(at, &merged), ve, with(at, &merged)), depth: d - 1 });
    }
    let Term::Br(_, _, _, e_old, ea_old) = &mut f.blocks[h].term else { unreachable!() };
    (*e_old, *ea_old) = (out_edge, ta.clone());
    Some((lane, guard))
}

type Access = Vec<(V, V, i64)>;
/// What each instruction becomes, how each comparison is made, the stores and loads as (root, base, offset), the ranges this
/// rests on, and how each reduction is computed.
struct Planned { plan: HashMap<V, Plan>, tests: HashMap<V, Test>, stores: Access, loads: Access, known: HashMap<V, Range>, partials: Vec<Partial> }
/// Decides what each instruction of the loop body becomes with lanes of `lane` bytes, or that the
/// body cannot be computed exactly in them.
fn plan_at(f: &Func, bl: &Block, inside: &HashSet<V>, iv: V, reds: &[Reduction], lane: i64) -> Option<Planned> {
    let Term::Br(c, ..) = bl.term else { return None };
    // iv, or iv + constant
    let affine = |v: V| -> Option<i64> { if v == iv { return Some(0); } match f.ops[v as usize] { Op::Bin(BO::Add, a, k) if a == iv => if let Op::CI(c) = f.ops[k as usize] { Some(c) } else { None }, _ => None } };
    let mut memo = HashMap::new();
    // Values that depend on loaded data become vectors; the rest is address arithmetic.
    let mut plan: HashMap<V, Plan> = HashMap::new();
    let mut tests = HashMap::new();
    let (mut stores, mut loads): (Access, Access) = (vec![], vec![]);
    // Floating-point lanes are exactly the element.
    let element = |t: P| if t.float() { t.size() == lane } else { t.size() <= lane };
    let skip: HashSet<V> = reds.iter().flat_map(|r| &r.path).copied().collect();
    // In order, so that each range is found from ranges already known, however long the body.
    for &v in &bl.ins { range(f, v, &mut memo); }
    for &v in bl.ins.iter().filter(|v| !skip.contains(v)) {
        let is_v = |u: &V| matches!(plan.get(u), Some(Plan::Vector));
        let t = f.ty[v as usize];
        let p = match &f.ops[v as usize] {
            Op::Load(b, i) => { if inside.contains(b) || t == P::Ptr || !element(t) { return None; } loads.push((root(f, *b), *b, affine(*i)?)); Plan::Vector }
            Op::Store(p, b, i, x) => {
                // A narrower element is packed from 16-bit lanes (to 8) or from 32-bit lanes, not from 64.
                if inside.contains(b) || (inside.contains(x) && !is_v(x) && !matches!(f.ops[*x as usize], Op::CI(_) | Op::CF(_))) || *p == P::Ptr || !element(*p) || (lane == 8 && p.size() < 8) { return None; }
                stores.push((root(f, *b), *b, affine(*i)?)); Plan::Vector
            }
            Op::CI(_) | Op::CF(_) => Plan::Scalar,
            Op::Bin(o, a, b) if is_v(a) || is_v(b) => {
                let ok = match o {
                    BO::FAdd | BO::FSub | BO::FMul | BO::FDiv | BO::FMin | BO::FMax | BO::FAddR | BO::FMulR => t.size() == lane,
                    BO::Add | BO::Sub | BO::And | BO::Or | BO::Xor => true,
                    BO::Add32 | BO::Sub32 => lane <= 4,
                    // There is no multiply of 8-bit lanes, and in 64-bit lanes only of small numbers.
                    BO::Mul if lane == 8 => multiply64(f, *a, *b, &mut memo).is_some(),
                    BO::Mul | BO::Mul32 => lane == 2 || lane == 4,
                    // There are no shifts of 8-bit lanes. Only a constant amount is supported.
                    BO::Shl | BO::Shl32 | BO::Shr | BO::Sar => {
                        is_v(a) && lane > 1 && matches!(f.ops[*b as usize], Op::CI(_)) && match o {
                            BO::Shl => true,
                            BO::Shl32 => lane <= 4,
                            _ => right_shift(f, inside, v, *o, *a, *b, lane, &mut memo).is_some(),
                        }
                    }
                    _ => false,
                };
                if !ok { return None; }
                Plan::Vector
            }
            Op::Un(UO::Wrap, a) if is_v(a) => {
                // 64-bit lanes cannot extend a sign.
                if t.float() || (lane == 8 && t.size() < 8 && t.signed() && !within(range(f, *a, &mut memo), t.range())) { return None; }
                Plan::Vector
            }
            Op::Un(UO::Sqrt, a) if is_v(a) => { if t.size() != lane { return None; } Plan::Vector }
            // A comparison is only allowed as the condition of a selection.
            Op::Cmp(_, a, b) | Op::FCmp(_, a, b) if is_v(a) || is_v(b) => { tests.insert(v, test(f, v, lane, &mut memo)?); Plan::Vector }
            Op::Sel(x, a, b) if is_v(x) || (!inside.contains(x) && (is_v(a) || is_v(b))) => {
                if (is_v(x) && !tests.contains_key(x)) || (t.float() && t.size() != lane) { return None; }
                Plan::Vector
            }
            Op::Bin(..) | Op::Cmp(..) | Op::Un(UO::Wrap, _) => Plan::Scalar,
            _ => return None,
        };
        plan.insert(v, p);
    }
    if stores.is_empty() && reds.is_empty() { return None; }
    // Scalar in-loop values may only feed addresses, constants and the counter. A comparison may
    // only be the condition of a selection.
    for &v in bl.ins.iter().filter(|v| !skip.contains(v)) { if v != c && matches!(plan[&v], Plan::Vector) { let us = match &f.ops[v as usize] { Op::Load(..) => vec![], Op::Store(_, _, _, x) => vec![*x], o => o.uses() };
        let cond = if let Op::Sel(c, ..) = &f.ops[v as usize] { Some(*c) } else { None };
        if us.iter().any(|u| Some(*u) != cond && tests.contains_key(u)) || us[1.min(us.len())..].iter().any(|u| Some(*u) == cond && cond.is_some()) { return None; }
        for u in us { if inside.contains(&u) && !matches!(plan.get(&u), Some(Plan::Vector)) && !matches!(f.ops[u as usize], Op::CI(_) | Op::CF(_)) { return None; } } } }
    let partials = reds.iter().map(|r| partial(f, r, lane, &plan, inside, &mut memo)).collect::<Option<_>>()?;
    Some(Planned { plan, tests, stores, loads, known: memo, partials })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opt::fold_bin;

    /// Every operation, on every pair of small intervals around the edges that matter: the result
    /// of each pair of members must be in the computed range.
    #[test]
    fn ranges_hold_every_result() {
        let edges: [i64; 14] = [i64::MIN, -(1 << 32), -65536, -32768, -129, -1, 0, 1, 7, 255, 32767, 65535, 1 << 31, i64::MAX];
        let mut spans = vec![];
        for &e in &edges { for w in [0, 1, 5] { if let Some(hi) = e.checked_add(w) { spans.push((e, hi)); } } }
        let ops = [BO::Add, BO::Sub, BO::Mul, BO::Add32, BO::Sub32, BO::Mul32, BO::And, BO::Or, BO::Xor, BO::Shl, BO::Shl32, BO::Shr, BO::Sar];
        for o in ops {
            let shift = matches!(o, BO::Shl | BO::Shl32 | BO::Shr | BO::Sar);
            let counts: Vec<(i64, i64)> = [0, 1, 7, 15, 16, 31, 32, 63].iter().map(|&c| (c, c)).collect();
            for &a in &spans { for &b in if shift { &counts } else { &spans } {
                let r = bin_range(o, (a.0 as i128, a.1 as i128), (b.0 as i128, b.1 as i128));
                for x in a.0..=a.1 { for y in b.0..=b.1 {
                    if o == BO::Shl32 && y > 31 { continue; }
                    let got = fold_bin(o, x, y).unwrap() as i128;
                    assert!(r.0 <= got && got <= r.1, "{o:?} {a:?} {b:?}: {x}, {y} gives {got}, outside {r:?}");
                } }
            } }
        }
    }
}

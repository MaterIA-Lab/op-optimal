//! Loop vectoriser (AVX2). It needs no run-time alias or bounds tests: arrays with different
//! roots never overlap (`&mut` is exclusive) and every access is already proved.
//!
//! Handles innermost single-block counted loops whose only loop-carried value is the counter.
//! Floating-point results are bit-identical, because each lane does the scalar operations.
//!
//! A lane may be narrower than the type of the value it holds. The rule is that a lane of `bits`
//! bits holds the exact value modulo 2^bits. Addition, multiplication, the bit operations and left
//! shifts keep that by themselves. Right shifts, comparisons and the high half of a product read
//! the whole value, so their operands must be proved to fit the lane (`range`, below). Lanes of 8
//! and 16 bits rely only on ranges rebuilt here. See notes/design/narrow-lanes.md.
use crate::ir::*;
use crate::opt::{loops, root};
use std::collections::{HashMap, HashSet};

/// Returns the loops that are left with what the vector loops do not do.
pub fn run(f: &mut Func) -> Vec<B> {
    let mut rest = vec![];
    for (h, body) in loops(f) {
        if body.len() != 1 { continue; }
        let Some(lane) = try_loop(f, h, 1) else { continue };
        rest.push(h);
        // Narrow lanes leave up to 31 iterations over, so what is left is vectorised again.
        if lane < 4 { try_loop(f, h, 4); }
    }
    rest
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
    // There is no arithmetic shift of 64-bit lanes.
    if lane == 8 { return (o == BO::Shr).then_some(Shift::Lane(o)); }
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

/// Vectorises the loop with the narrowest lane of at least `min` bytes that is exact, and returns it.
fn try_loop(f: &mut Func, h: B, min: i64) -> Option<i64> {
    let bl = f.blocks[h].clone();
    let [iv] = bl.params[..] else { return None };
    let Term::Br(c, t, ta, exit, ea) = &bl.term else { return None };
    if *t != h || *exit == h { return None; }
    let Op::Cmp(CC::Lt, nx, bound) = f.ops[*c as usize] else { return None };
    let inside: HashSet<V> = bl.ins.iter().copied().chain([iv]).collect();
    let Op::Bin(BO::Add, x, one) = f.ops[nx as usize] else { return None };
    if x != iv || !matches!(f.ops[one as usize], Op::CI(1)) || ta[..] != [nx] || inside.contains(&bound) { return None; }
    if ea.iter().any(|a| inside.contains(a) && *a != nx) { return None; }
    // The new exit can skip the old loop entirely, so no other block may read a value the old
    // loop defines. The counter is the exception: the new exit hands it over.
    let escapes = |u: &V| inside.contains(u) && *u != nx;
    if f.blocks.iter().enumerate().any(|(b, o)| b != h && (o.term.uses().iter().any(escapes) || o.ins.iter().any(|&v| f.ops[v as usize].uses().iter().any(escapes)))) { return None; }
    // `known` holds the ranges the plan was made with: emitting must decide from the very same ones.
    let (lane, Planned { plan, stores, loads, mut known }) = [1i64, 2, 4, 8].into_iter().filter(|&w| w >= min).find_map(|w| plan_at(f, &bl, &inside, iv, w).map(|p| (w, p)))?;
    let vf = 32 / lane;
    // Dependences: a stored array may only be read at the very same position.
    for (r, b, o) in &stores { for (r2, b2, o2) in loads.iter().chain(&stores) { if r == r2 && (b != b2 || o != o2) { return None; } } }

    // Build: guard -> preheader -> (unrolled loop ->) vector loop -> exit test -> scalar remainder
    // (the old loop).
    let d = bl.depth;
    let base = f.blocks.len();
    let (guard, pre, vh, ve, out_edge) = (base, base + 1, base + 2, base + 3, base + 4);
    let ty = f.ty[iv as usize];
    for b in 0..base { if b != h { match &mut f.blocks[b].term { Term::Jmp(t, _) => if *t == h { *t = guard }, Term::Br(_, t, _, e, _) => { if *t == h { *t = guard } if *e == h { *e = guard } } _ => {} } } }
    let mk = |f: &mut Func, o: Op, t: P, l: i64| -> V { let v = f.val(o, t); f.lanes[v as usize] = l as u8; v };
    let g0 = mk(f, Op::Param, ty, 1);
    let k = mk(f, Op::CI(vf), ty, 1);
    let rem = mk(f, Op::Bin(BO::Sub, bound, g0), ty, 1);
    // Nothing guarantees `g0 < bound` here: a loop that tests at the bottom runs once anyway.
    let below = mk(f, Op::Cmp(CC::Lt, g0, bound), P::Bool, 1);
    let long = mk(f, Op::Cmp(CC::Ae, rem, k), P::Bool, 1); // unsigned, exact when `below`
    let gc = mk(f, Op::Bin(BO::And, below, long), P::Bool, 1);
    f.blocks.push(Block { params: vec![g0], ins: vec![k, rem, below, long, gc], term: Term::Br(gc, pre, vec![], h, vec![g0]), depth: d - 1 });
    let lim = mk(f, Op::Bin(BO::Sub, bound, k), ty, 1); // bound - vf >= g0, so it cannot wrap
    let mut pins = vec![lim];
    let i = mk(f, Op::Param, ty, 1);
    let mut m: HashMap<V, V> = HashMap::from([(iv, i)]);
    let mut splat: HashMap<V, V> = HashMap::new();
    let mut out = vec![];
    for &v in &bl.ins {
        let mut o = f.ops[v as usize].clone();
        let t = f.ty[v as usize];
        if matches!(plan[&v], Plan::Scalar) { if v == *c { continue; } o.map(&mut |x| *m.get(&x).unwrap_or(&x)); let n = mk(f, o, t, 1); m.insert(v, n); out.push(n); continue; }
        let mut vec_of = |f: &mut Func, x: V, m: &HashMap<V, V>| -> V {
            if inside.contains(&x) && matches!(plan[&x], Plan::Vector) { return m[&x]; }
            *splat.entry(x).or_insert_with(|| {
                let src = if inside.contains(&x) { let o = f.ops[x as usize].clone(); let t = f.ty[x as usize]; let n = mk(f, o, t, 1); pins.push(n); n } else { x };
                let t = f.ty[x as usize]; let s = mk(f, Op::VSplat(src), t, vf); pins.push(s); s
            })
        };
        let sc = |x: V, m: &HashMap<V, V>| *m.get(&x).unwrap_or(&x);
        let n = match o {
            Op::Load(b, x) => { let x = sc(x, &m); mk(f, Op::VLoad(b, x), t, vf) }
            Op::Store(p, b, x, y) => {
                let fits = p.float() || p.size() == lane || within(range(f, y, &mut known), unsigned(8 * p.size() as u32));
                let mut y = vec_of(f, y, &m); let x = sc(x, &m);
                // Packing to a narrower element saturates, so cut the value first.
                if !fits { let u = match p.size() { 1 => P::U8, 2 => P::U16, _ => P::U32 }; y = mk(f, Op::VUn(UO::Wrap, y), u, vf); out.push(y); }
                mk(f, Op::VStore(p, b, x, y), P::Bool, vf)
            }
            Op::Bin(o @ (BO::Shl | BO::Shl32), a, b) => {
                let Op::CI(c) = f.ops[b as usize] else { unreachable!() };
                let a = vec_of(f, a, &m); mk(f, Op::VShift(if o == BO::Shl32 { BO::Shl } else { o }, a, c as u8), t, vf)
            }
            Op::Bin(o @ (BO::Shr | BO::Sar), a, b) => match right_shift(f, &inside, v, o, a, b, lane, &mut known).expect("planned") {
                Shift::Lane(o) => { let Op::CI(c) = f.ops[b as usize] else { unreachable!() }; let a = vec_of(f, a, &m); mk(f, Op::VShift(o, a, c as u8), t, vf) }
                Shift::High(hi, p, q, rest) => {
                    let (p, q) = (vec_of(f, p, &m), vec_of(f, q, &m));
                    let n = mk(f, Op::VBin(hi, p, q), t, vf);
                    if rest == 0 { n } else { out.push(n); mk(f, Op::VShift(if hi == BO::HiU { BO::Shr } else { BO::Sar }, n, rest), t, vf) }
                }
            },
            Op::Bin(o, a, b) => { let (a, b) = (vec_of(f, a, &m), vec_of(f, b, &m)); let o = match o { BO::Add32 => BO::Add, BO::Sub32 => BO::Sub, BO::Mul32 => BO::Mul, o => o }; mk(f, Op::VBin(o, a, b), t, vf) }
            // Nothing to do if the type is at least as wide as the lane, or the value already fits it.
            Op::Un(UO::Wrap, a) if t.size() >= lane || within(range(f, a, &mut known), t.range()) => { let a = vec_of(f, a, &m); m.insert(v, a); continue }
            Op::Un(o, a) => { let a = vec_of(f, a, &m); mk(f, Op::VUn(o, a), t, vf) }
            Op::Cmp(..) => { m.insert(v, v); continue }
            Op::Sel(c, x, y) => { let Op::Cmp(cc, a, b) = f.ops[c as usize] else { unreachable!() }; let q = [a, b, x, y].map(|z| vec_of(f, z, &m)); mk(f, Op::VSel(cc, q), t, vf) }
            _ => unreachable!(),
        };
        m.insert(v, n); out.push(n);
    }
    let k2 = mk(f, Op::CI(vf), ty, 1);
    let ni = mk(f, Op::Bin(BO::Add, i, k2), ty, 1);
    let vc = mk(f, Op::Cmp(CC::Le, ni, lim), P::Bool, 1);
    out.extend([k2, ni, vc]);
    let e = mk(f, Op::Param, ty, 1);
    let ec = mk(f, Op::Cmp(CC::Lt, e, bound), P::Bool, 1);
    // A small body gets a loop of TURNS copies in front of the vector loop, if that loop is not
    // itself a remainder. The loop control and the test are then paid once for all the copies.
    let body = out[..out.len() - 3].to_vec();
    let small = body.iter().filter(|&&v| !matches!(f.ops[v as usize], Op::CI(_))).count() <= SMALL;
    let unrolled = if min == 1 && small {
        // The guard has established `g0 <= lim`, so the difference is exact read as unsigned, and
        // `last` cannot wrap where it is used.
        let left = mk(f, Op::Bin(BO::Sub, lim, g0), ty, 1);
        let more = mk(f, Op::CI((TURNS - 1) * vf), ty, 1);
        let last = mk(f, Op::Bin(BO::Sub, lim, more), ty, 1);
        let enough = mk(f, Op::Cmp(CC::Ae, left, more), P::Bool, 1);
        pins.extend([left, more, last, enough]);
        Some((base + 5, last, enough))
    } else { None };
    f.blocks.push(Block { params: vec![], ins: pins, term: match unrolled { Some((main, _, enough)) => Term::Br(enough, main, vec![g0], vh, vec![g0]), None => Term::Jmp(vh, vec![g0]) }, depth: d - 1 });
    f.blocks.push(Block { params: vec![i], ins: out, term: Term::Br(vc, vh, vec![ni], ve, vec![ni]), depth: if unrolled.is_some() { d - 1 } else { d } });
    f.blocks.push(Block { params: vec![e], ins: vec![ec], term: Term::Br(ec, h, vec![e], out_edge, vec![e]), depth: d - 1 });
    // Both ways out meet here, with the counter's final value as a parameter.
    let last = mk(f, Op::Param, ty, 1);
    let to_last = |x: V| if x == nx { last } else { x };
    for b in 0..base { if b != h {
        for v in f.blocks[b].ins.clone() { f.ops[v as usize].map(&mut |x| to_last(x)); }
        f.blocks[b].term.map(&mut |x| to_last(x));
    } }
    let ea = ea.iter().map(|a| to_last(*a)).collect();
    f.blocks.push(Block { params: vec![last], ins: vec![], term: Term::Jmp(*exit, ea), depth: d - 1 });
    if let Some((main, last, _)) = unrolled {
        let j = mk(f, Op::Param, ty, 1);
        let mut ins = vec![];
        let mut at = j;
        for turn in 1..=TURNS {
            let mut new: HashMap<V, V> = HashMap::from([(i, at)]);
            for &v in &body {
                let (mut o, t, l) = (f.ops[v as usize].clone(), f.ty[v as usize], f.lanes[v as usize]);
                o.map(&mut |x| *new.get(&x).unwrap_or(&x));
                let n = mk(f, o, t, l as i64); new.insert(v, n); ins.push(n);
            }
            let k = mk(f, Op::CI(turn * vf), ty, 1);
            at = mk(f, Op::Bin(BO::Add, j, k), ty, 1); ins.extend([k, at]);
        }
        let again = mk(f, Op::Cmp(CC::Le, at, last), P::Bool, 1); ins.push(again);
        // Fewer than TURNS are left: the vector loop does them one by one, if there is any.
        let one = mk(f, Op::Cmp(CC::Le, at, lim), P::Bool, 1);
        f.blocks.push(Block { params: vec![j], ins, term: Term::Br(again, main, vec![at], main + 1, vec![]), depth: d });
        f.blocks.push(Block { params: vec![], ins: vec![one], term: Term::Br(one, vh, vec![at], ve, vec![at]), depth: d - 1 });
    }
    let Term::Br(_, _, _, e_old, ea_old) = &mut f.blocks[h].term else { unreachable!() };
    (*e_old, *ea_old) = (out_edge, vec![nx]);
    Some(lane)
}

type Access = Vec<(V, V, i64)>;
/// What each instruction becomes, the stores and loads as (root, base, offset), and the ranges
/// this rests on.
struct Planned { plan: HashMap<V, Plan>, stores: Access, loads: Access, known: HashMap<V, Range> }
/// Decides what each instruction of the loop body becomes with lanes of `lane` bytes, or that the
/// body cannot be computed exactly in them.
fn plan_at(f: &Func, bl: &Block, inside: &HashSet<V>, iv: V, lane: i64) -> Option<Planned> {
    let Term::Br(c, ..) = bl.term else { return None };
    let bits = 8 * lane as u32;
    // iv, or iv + constant
    let affine = |v: V| -> Option<i64> { if v == iv { return Some(0); } match f.ops[v as usize] { Op::Bin(BO::Add, a, k) if a == iv => if let Op::CI(c) = f.ops[k as usize] { Some(c) } else { None }, _ => None } };
    let mut memo = HashMap::new();
    // Values that depend on loaded data become vectors; the rest is address arithmetic.
    let mut plan: HashMap<V, Plan> = HashMap::new();
    let (mut stores, mut loads): (Access, Access) = (vec![], vec![]);
    // 64-bit lanes are only used when everything in them is 64 bits wide.
    let wide = |t: P| lane < 8 || t.size() == 8;
    // Floating-point lanes are exactly the element.
    let element = |t: P| if t.float() { t.size() == lane } else { t.size() <= lane && wide(t) };
    // Whether an operand can be read as a whole signed value.
    let fits_s = |v: V, memo: &mut HashMap<V, Range>| within(range(f, v, memo), signed(bits));
    // In order, so that each range is found from ranges already known, however long the body.
    for &v in &bl.ins { range(f, v, &mut memo); }
    for &v in &bl.ins {
        let is_v = |u: &V| matches!(plan.get(u), Some(Plan::Vector));
        let t = f.ty[v as usize];
        let p = match &f.ops[v as usize] {
            Op::Load(b, i) => { if inside.contains(b) || t == P::Ptr || !element(t) { return None; } loads.push((root(f, *b), *b, affine(*i)?)); Plan::Vector }
            Op::Store(p, b, i, x) => {
                // A narrower element is packed from 16-bit lanes (to 8) or from 32-bit lanes.
                if inside.contains(b) || (inside.contains(x) && !is_v(x) && !matches!(f.ops[*x as usize], Op::CI(_) | Op::CF(_))) || *p == P::Ptr || !element(*p) { return None; }
                stores.push((root(f, *b), *b, affine(*i)?)); Plan::Vector
            }
            Op::CI(_) | Op::CF(_) => Plan::Scalar,
            Op::Bin(o, a, b) if is_v(a) || is_v(b) => {
                let ok = match o {
                    BO::FAdd | BO::FSub | BO::FMul | BO::FDiv | BO::FMin | BO::FMax => t.size() == lane,
                    BO::Add | BO::Sub | BO::And | BO::Or | BO::Xor => wide(t),
                    BO::Add32 | BO::Sub32 => lane <= 4,
                    // There is no multiply of 8-bit or 64-bit lanes.
                    BO::Mul | BO::Mul32 => lane == 2 || lane == 4,
                    // There are no shifts of 8-bit lanes. Only a constant amount is supported.
                    BO::Shl | BO::Shl32 | BO::Shr | BO::Sar => {
                        is_v(a) && lane > 1 && matches!(f.ops[*b as usize], Op::CI(_)) && match o {
                            BO::Shl => wide(t),
                            BO::Shl32 => lane <= 4,
                            _ => wide(t) && right_shift(f, inside, v, *o, *a, *b, lane, &mut memo).is_some(),
                        }
                    }
                    _ => false,
                };
                if !ok { return None; }
                Plan::Vector
            }
            Op::Un(UO::Wrap, a) if is_v(a) => { if !wide(t) || t.float() { return None; } Plan::Vector }
            Op::Un(UO::Sqrt, a) if is_v(a) => { if t.size() != lane { return None; } Plan::Vector }
            // A comparison is only allowed as the condition of a selection. Lanes compare as signed
            // integers, so both sides must be exact there. Each side is judged by itself: widening
            // conversions are gone by now, and `i64(a[i]) < n` compares an i32 with an i64.
            Op::Cmp(cc, a, b) if is_v(a) || is_v(b) => {
                // In 32-bit lanes a value of a type up to i32 is exact.
                let typed = |x: V| lane == 4 && !matches!(f.ops[x as usize], Op::CI(_)) && { let t = f.ty[x as usize]; t.size() <= 4 && t != P::U32 };
                if matches!(cc, CC::B | CC::Be | CC::A | CC::Ae) || lane > 4 || !(typed(*a) || fits_s(*a, &mut memo)) || !(typed(*b) || fits_s(*b, &mut memo)) { return None; }
                Plan::Vector
            }
            Op::Sel(x, _, _) if is_v(x) => { if !matches!(f.ops[*x as usize], Op::Cmp(..)) || !wide(t) || (t.float() && t.size() != lane) { return None; } Plan::Vector }
            Op::Bin(..) | Op::Cmp(..) | Op::Un(UO::Wrap, _) => Plan::Scalar,
            _ => return None,
        };
        plan.insert(v, p);
    }
    if stores.is_empty() { return None; }
    // Scalar in-loop values may only feed addresses, constants and the counter. A comparison may
    // only be the condition of a selection.
    for &v in &bl.ins { if v != c && matches!(plan[&v], Plan::Vector) { let us = match &f.ops[v as usize] { Op::Load(..) => vec![], Op::Store(_, _, _, x) => vec![*x], o => o.uses() };
        let cond = if let Op::Sel(c, ..) = &f.ops[v as usize] { Some(*c) } else { None };
        if us.iter().any(|u| Some(*u) != cond && matches!(f.ops[*u as usize], Op::Cmp(..))) || us[1.min(us.len())..].iter().any(|u| Some(*u) == cond && cond.is_some()) { return None; }
        for u in us { if inside.contains(&u) && !matches!(plan.get(&u), Some(Plan::Vector)) && !matches!(f.ops[u as usize], Op::CI(_) | Op::CF(_)) { return None; } } } }
    Some(Planned { plan, stores, loads, known: memo })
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

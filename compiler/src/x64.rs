//! x86-64-v3 back end: register allocation by colouring, and direct machine-code encoding.
//! rax, rdx, xmm14 and xmm15 are scratch; everything else is allocatable.
use crate::ir::*;
use crate::opt::rpo;
use std::collections::{HashMap, HashSet};

const RAX: u8 = 0; const RDX: u8 = 2; const RSP: u8 = 4;
const X14: u8 = 14; const X15: u8 = 15;
/// Caller-saved first; the last five survive calls.
const GPR: [u8; 13] = [1, 6, 7, 8, 9, 10, 11, 3, 5, 12, 13, 14, 15];
pub const CALLEE: [u8; 6] = [3, 5, 12, 13, 14, 15];
const XMM: [u8; 14] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
const ARG_I: [u8; 6] = [7, 6, 1, 8, 9, 10];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum L { R(u8), X(u8), S(i32), /// 32-byte spill slot of a vector
    VS(i32), G(i32), I(i64), C(u64, bool), None }

#[derive(Clone, Copy, Debug)]
enum M { /// [base + index*scale + disp]
    B(u8, Option<(u8, u8)>, i32), Abs(i32), Pool(usize), Reg(u8) }

#[derive(Default)]
pub struct Asm {
    pub code: Vec<u8>, pool: Vec<u64>, pool_ix: HashMap<u64, usize>,
    pool_fix: Vec<(usize, usize)>, /// Position in `code` and how many gaps come before it.
    labels: Vec<Option<(usize, usize)>>, gaps: Vec<Gap>, fix: Vec<(usize, usize)>,
    str_fix: Vec<(usize, usize)>,
    /// Some instruction reads 16 bytes at an 8-byte constant.
    wide: bool,
}
/// Bytes that are chosen when all the code is known. `code` holds nothing for them.
struct Gap { at: usize, kind: Fill }
enum Fill { /// A jump, with its condition, and whether it needs the long form
    Jump(usize, Option<u8>, bool), /// Padding to a multiple, never executed. Only between functions: aligning loops made programs
    /// 8% bigger and none faster (runs/2026-12-31-code-placement).
    Align(usize) }
impl Asm {
    fn b(&mut self, x: &[u8]) { self.code.extend_from_slice(x); }
    fn i32(&mut self, x: i32) { self.b(&x.to_le_bytes()); }
    fn label(&mut self) -> usize { self.labels.push(None); self.labels.len() - 1 }
    fn bind(&mut self, l: usize) { self.labels[l] = Some((self.code.len(), self.gaps.len())); }
    fn rel(&mut self, l: usize) { self.fix.push((self.code.len(), l)); self.i32(0); }
    fn gap(&mut self, kind: Fill) { self.gaps.push(Gap { at: self.code.len(), kind }); }
    fn jmp(&mut self, l: usize) { self.gap(Fill::Jump(l, None, false)); }
    fn jcc(&mut self, c: u8, l: usize) { self.gap(Fill::Jump(l, Some(c), false)); }
    /// Fills the gaps: every jump starts short and becomes long if its target is too far. A jump
    /// never shrinks again, so this ends. Afterwards `code`, `labels` and the fix-ups agree.
    fn close_gaps(&mut self) {
        let mut sum = vec![0; self.gaps.len() + 1];
        loop {
            for (i, g) in self.gaps.iter().enumerate() {
                sum[i + 1] = sum[i] + match g.kind { Fill::Jump(_, _, false) => 2, Fill::Jump(_, c, true) => 5 + c.is_some() as usize, Fill::Align(n) => (n - (g.at + sum[i]) % n) % n };
            }
            let mut grew = false;
            for i in 0..self.gaps.len() {
                let end = (self.gaps[i].at + sum[i + 1]) as i64;
                if let Fill::Jump(l, _, long @ false) = &mut self.gaps[i].kind { let (p, k) = self.labels[*l].unwrap(); if !(-128..128).contains(&((p + sum[k]) as i64 - end)) { *long = true; grew = true; } }
            }
            if !grew { break; }
        }
        let old = std::mem::take(&mut self.code);
        let gaps = std::mem::take(&mut self.gaps);
        let moved = |at: usize| at + sum[gaps.partition_point(|g| g.at <= at)];
        for (at, _) in self.fix.iter_mut().chain(&mut self.pool_fix).chain(&mut self.str_fix) { *at = moved(*at); }
        for l in self.labels.iter_mut().flatten() { *l = (l.0 + sum[l.1], 0); }
        let mut from = 0;
        for (i, g) in gaps.iter().enumerate() {
            self.b(&old[from..g.at]); from = g.at;
            match g.kind {
                Fill::Jump(l, c, false) => { let d = self.labels[l].unwrap().0 as i64 - (self.code.len() as i64 + 2); self.b(&[c.map_or(0xEB, |c| 0x70 | c), i8::try_from(d).unwrap() as u8]); }
                Fill::Jump(l, c, true) => { match c { Some(c) => self.b(&[0x0F, 0x80 | c]), None => self.b(&[0xE9]) } self.rel(l); }
                Fill::Align(_) => self.b(&vec![0xCC; sum[i + 1] - sum[i]]),
            }
        }
        self.b(&old[from..]);
    }
    fn pool(&mut self, v: u64) -> usize { let p = &mut self.pool; *self.pool_ix.entry(v).or_insert_with(|| { p.push(v); p.len() - 1 }) }
    /// ModRM, SIB and displacement. `tail` = immediate bytes after it (for rip-relative operands).
    fn modrm(&mut self, reg: u8, m: M, tail: i32) {
        let r = (reg & 7) << 3;
        match m {
            M::Reg(x) => self.b(&[0xC0 | r | (x & 7)]),
            M::Abs(a) => { self.b(&[r | 4, 0x25]); self.i32(a); }
            M::Pool(i) => { self.b(&[r | 5]); self.pool_fix.push((self.code.len(), i)); self.i32(-tail); }
            M::B(b, ix, d) => {
                let md = if d == 0 && b & 7 != 5 { 0 } else if (-128..128).contains(&d) { 0x40 } else { 0x80 };
                match ix {
                    Some((x, s)) => { debug_assert!(x != RSP); self.b(&[md | r | 4, (s.trailing_zeros() as u8) << 6 | (x & 7) << 3 | (b & 7)]) }
                    None if b & 7 == 4 => self.b(&[md | r | 4, 0x24]),
                    None => self.b(&[md | r | (b & 7)]),
                }
                if md == 0x40 { self.b(&[d as i8 as u8]) } else if md == 0x80 { self.i32(d) }
            }
        }
    }
    fn xb(m: M) -> (u8, u8) { match m { M::Reg(r) => (0, r >> 3), M::B(b, ix, _) => (ix.map_or(0, |(x, _)| x >> 3), b >> 3), _ => (0, 0) } }
    fn op(&mut self, pre: &[u8], w: bool, opc: &[u8], reg: u8, m: M, byte: bool, tail: i32) {
        self.b(pre);
        let (x, b) = Self::xb(m);
        let rex = 0x40 | (w as u8) << 3 | (reg >> 3) << 2 | x << 1 | b;
        if rex != 0x40 || (byte && (reg >= 4 || matches!(m, M::Reg(r) if r >= 4))) { self.b(&[rex]); }
        self.b(opc); self.modrm(reg, m, tail);
    }
    fn rm(&mut self, opc: &[u8], reg: u8, m: M) { self.op(&[], true, opc, reg, m, false, 0); }
    /// VEX-encoded: pp = 0:none 1:66 2:F3 3:F2, mm = 1:0F 2:0F38 3:0F3A
    fn vex(&mut self, pp: u8, mm: u8, w: bool, l: bool, opc: u8, reg: u8, v: u8, m: M) {
        let (x, b) = Self::xb(m);
        if mm == 1 && !w && x == 0 && b == 0 { self.b(&[0xC5, (!reg >> 3 & 1) << 7 | (!v & 15) << 3 | (l as u8) << 2 | pp, opc]); return self.modrm(reg, m, 0); }
        self.b(&[0xC4, (!reg >> 3 & 1) << 7 | (!x & 1) << 6 | (!b & 1) << 5 | mm, (w as u8) << 7 | (!v & 15) << 3 | (l as u8) << 2 | pp, opc]);
        self.modrm(reg, m, 0);
    }
    fn mov_imm(&mut self, r: u8, v: i64) {
        if v == 0 { self.op(&[], false, &[0x31], r, M::Reg(r), false, 0); }
        else if v > 0 && v <= u32::MAX as i64 { if r > 7 { self.b(&[0x41]); } self.b(&[0xB8 | r & 7]); self.i32(v as u32 as i32); }
        else if i32::try_from(v).is_ok() { self.rm(&[0xC7], 0, M::Reg(r)); self.i32(v as i32); }
        else { self.b(&[0x48 | r >> 3, 0xB8 | r & 7]); self.b(&v.to_le_bytes()); }
    }
    /// Like mov_imm but leaves the flags alone.
    fn mov_imm_keep(&mut self, r: u8, v: i64) { if v == 0 { if r > 7 { self.b(&[0x41]); } self.b(&[0xB8 | r & 7]); self.i32(0); } else { self.mov_imm(r, v) } }
}

struct Ctx<'a> {
    f: &'a Func, a: &'a mut Asm, loc: Vec<L>, fold: Vec<bool>, frame: i32, saved: Vec<u8>,
    fl: &'a [usize], bl: Vec<usize>, traps: &'a mut Vec<(usize, u32)>, rt: &'a RtL,
}
struct RtL { clock: usize, alloc: usize }
/// Fixed addresses of the runtime state in the zero-initialised segment.
pub const BSS: i32 = 0x20000000;
const ARENA_CUR: i32 = BSS; const ARENA_END: i32 = BSS + 8; const ARENA_HIGH: i32 = BSS + 16; const ARGS: i32 = BSS + 64;
pub const BSS_SIZE: u64 = 4096;
// Every parameter that finds no register gets 8 bytes at ARGS, counted from 1.
const _: () = assert!((ARGS - BSS) as u64 + 8 * (crate::sema::MAX_PARAMS as u64 + 1) <= BSS_SIZE);

fn cc(c: CC) -> u8 { match c { CC::Eq => 4, CC::Ne => 5, CC::Lt => 12, CC::Ge => 13, CC::Le => 14, CC::Gt => 15, CC::B => 2, CC::Ae => 3, CC::Be => 6, CC::A => 7 } }
/// The ordered comparison as vcmpss and its relatives number it: false if either side is a NaN, but for `Ne`.
fn predicate(c: CC) -> u8 { match c { CC::Eq => 0, CC::Lt => 1, CC::Le => 2, CC::Ne => 4, CC::Ge => 13, _ => 14 } }
fn isx(p: P) -> bool { p.float() }
fn isv(f: &Func, v: V) -> bool { f.lanes[v as usize] > 1 }

/// Values that never get a register: they are re-materialised where used.
fn folded(f: &Func, order: &[B]) -> Vec<bool> {
    let mut fold = vec![false; f.ops.len()];
    let mut home = vec![usize::MAX; f.ops.len()];
    for &b in order { for &v in &f.blocks[b].ins { home[v as usize] = b; } }
    let (mut uses, mut good, mut low) = (vec![0u32; f.ops.len()], vec![0u32; f.ops.len()], vec![0u32; f.ops.len()]);
    for &b in order {
        for &v in &f.blocks[b].ins {
            let o = &f.ops[v as usize];
            for u in o.uses() { uses[u as usize] += 1; }
            if let Op::Bin(o, a, k) = o { if a != k && (matches!(o, BO::Add32 | BO::Sub32 | BO::Mul32) || narrow(f, v)) { low[*k as usize] += 1; } }
            match o {
                Op::Check(c, _) | Op::Sel(c, ..) if home[*c as usize] == b => good[*c as usize] += 1,
                Op::Load(_, i) | Op::Store(_, _, i, _) | Op::VLoad(_, i) | Op::VStore(_, _, i, _) => good[*i as usize] += 1,
                _ => {}
            }
        }
        let t = &f.blocks[b].term;
        for u in t.uses() { uses[u as usize] += 1; }
        if let Term::Br(c, ..) = t { if home[*c as usize] == b { good[*c as usize] += 1; } }
    }
    for &b in order { for &v in &f.blocks[b].ins { let i = v as usize; fold[i] = match &f.ops[i] {
        // A 32-bit instruction takes any 32-bit constant.
        Op::CI(c) => i32::try_from(*c).is_ok() || (u32::try_from(*c).is_ok() && uses[i] == low[i]), Op::CF(_) => true,
        Op::Cmp(..) | Op::VAny(_) => uses[i] == good[i],
        Op::FCmp(c, ..) => !matches!(c, CC::Eq | CC::Ne) && uses[i] == good[i],
        // Address offset: x + small constant, used only as an index.
        Op::Bin(BO::Add, _, k) => uses[i] == good[i] && matches!(f.ops[*k as usize], Op::CI(c) if c.unsigned_abs() < 1 << 24),
        _ => false,
    }; } }
    // A load moves into the one instruction that uses it, if nothing in between can write memory.
    for &b in order {
        let ins = &f.blocks[b].ins;
        let mut user: HashMap<V, (usize, V)> = HashMap::new();
        for (k, &v) in ins.iter().enumerate() { for u in f.ops[v as usize].uses() { user.insert(u, (k, v)); } }
        let cond = if let Term::Br(c, ..) = f.blocks[b].term { Some(c) } else { None };
        let mut writes = vec![0u32; ins.len() + 1];
        for (k, &v) in ins.iter().enumerate() { writes[k + 1] = writes[k] + matches!(f.ops[v as usize], Op::Store(..) | Op::VStore(..) | Op::Call(..) | Op::Rt(..)) as u32; }
        let mut taken = HashSet::new();
        for (k, &v) in ins.iter().enumerate() {
            if !matches!(f.ops[v as usize], Op::Load(..) | Op::VLoad(..)) || uses[v as usize] != 1 { continue; }
            // Where the value is really read: a folded comparison is computed where its own user is.
            let at = match user.get(&v) {
                Some(&(_, u)) if fold[u as usize] => if uses[u as usize] == 1 && takes_memory(f, u, v) && taken.insert(u) { if cond == Some(u) { Some(ins.len()) } else { user.get(&u).map(|x| x.0) } } else { None },
                Some(&(n, u)) => if !matches!(f.ops[u as usize], Op::FCmp(..)) && takes_memory(f, u, v) && taken.insert(u) { Some(n) } else { None },
                None => None,
            };
            fold[v as usize] = at.is_some_and(|n| writes[k + 1] == writes[n]);
        }
    }
    fold
}
fn commutes(o: BO) -> bool { matches!(o, BO::Add | BO::Mul | BO::And | BO::Or | BO::Xor | BO::Add32 | BO::Mul32) }
/// A bitwise operation on values below 2^32, for which the 32-bit instruction gives the same result.
fn narrow(f: &Func, v: V) -> bool {
    let u32 = |x: V| match f.ops[x as usize] { Op::CI(c) => u32::try_from(c).is_ok(), _ => f.ty[x as usize] == P::U32 };
    match f.ops[v as usize] { Op::Bin(BO::And | BO::Or | BO::Xor, a, b) => u32(a) && u32(b), Op::Bin(BO::AndN, _, b) => u32(b), _ => false }
}
/// Whether the instruction for `u` can read its operand `x`, a load, straight from memory.
fn takes_memory(f: &Func, u: V, x: V) -> bool {
    let (t, konst) = (f.ty[x as usize], |v: V| if let Op::CI(c) = f.ops[v as usize] { Some(c) } else { None });
    match f.ops[u as usize] {
        // Swapping two floats could change which NaN comes out, so only the second operand moves.
        Op::Bin(_, a, b) if t.float() => a != b && b == x,
        Op::Bin(o, a, b) => {
            let size = match o { BO::Add | BO::Sub | BO::Mul => 8, BO::Add32 | BO::Sub32 | BO::Mul32 => 4, BO::And | BO::Or | BO::Xor | BO::AndN => if narrow(f, u) { 4 } else { 8 }, _ => 0 };
            a != b && t.size() == size && konst(a).is_none() && konst(b).is_none() && (b == x || commutes(o))
        }
        // Not with a constant: such a comparison cannot join the jump after it, and the pair costs more
        // than a load, a test and a jump (sieve: 2.4% slower, at five code placements).
        Op::Cmp(_, a, b) => a != b && {
            let o = if a == x { b } else { a };
            konst(o).is_none() && (t.size() == 8 || (t.size() == 4 && f.ty[o as usize] == t))
        },
        Op::FCmp(c, a, b) => a != b && x == if matches!(c, CC::Lt | CC::Le) { a } else { b },
        Op::VCmp(_, a, b) => a != b && b == x && t.size() == 32 / f.lanes[x as usize] as i64,
        Op::VBin(o, a, b) => a != b && t.size() == 32 / f.lanes[x as usize] as i64 && (b == x || (!t.float() && commutes(o))),
        _ => false,
    }
}
/// Registers read by a value, looking through folded operands.
fn leaves(f: &Func, fold: &[bool], v: V, out: &mut Vec<V>) { if fold[v as usize] { for u in f.ops[v as usize].uses() { leaves(f, fold, u, out); } } else { out.push(v); } }
fn reads(f: &Func, fold: &[bool], us: Vec<V>) -> Vec<V> { let mut o = vec![]; for u in us { leaves(f, fold, u, &mut o); } o }

fn split_critical(f: &mut Func) {
    for b in 0..f.blocks.len() {
        if let Term::Br(c, t, ta, e, ea) = f.blocks[b].term.clone() {
            let mk = |f: &mut Func, s: B, a: Vec<V>| { if a.is_empty() { return s; } let d = f.blocks[s].depth.min(f.blocks[b].depth); f.blocks.push(Block { term: Term::Jmp(s, a), depth: d, ..Default::default() }); f.blocks.len() - 1 };
            let (t, e) = (mk(f, t, ta), mk(f, e, ea));
            f.blocks[b].term = Term::Br(c, t, vec![], e, vec![]);
        }
    }
}

/// Layout: fall through where possible, keep loops contiguous (blocks of a loop stay together).
fn layout(f: &Func) -> Vec<B> {
    let order = rpo(f);
    let ls = crate::opt::loops(f);
    // Sort key: chain of enclosing loop headers in rpo position, then own position.
    let pos: HashMap<B, usize> = order.iter().enumerate().map(|(i, b)| (*b, i)).collect();
    let mut keyed: Vec<(Vec<usize>, B)> = order.iter().map(|&b| {
        let mut enc: Vec<usize> = ls.iter().filter(|(_, s)| s.contains(&b)).map(|(h, _)| pos[h]).collect();
        enc.sort(); enc.push(pos[&b]); (enc, b)
    }).collect();
    keyed.sort();
    // Entry first by construction; a split back edge belongs to its loop already.
    keyed.into_iter().map(|(_, b)| b).collect()
}

struct Bits { w: usize, d: Vec<u64> }
impl Bits {
    fn new(r: usize, c: usize) -> Bits { let w = c.div_ceil(64); Bits { w, d: vec![0; w * r] } }
    fn set(&mut self, r: usize, c: usize) -> bool { let x = &mut self.d[r * self.w + c / 64]; let o = *x; *x |= 1 << (c % 64); o != *x }
    fn clr(&mut self, r: usize, c: usize) { self.d[r * self.w + c / 64] &= !(1 << (c % 64)); }
    fn get(&self, r: usize, c: usize) -> bool { self.d[r * self.w + c / 64] >> (c % 64) & 1 == 1 }
    fn row(&self, r: usize) -> &[u64] { &self.d[r * self.w..(r + 1) * self.w] }
    fn iter(&self, r: usize) -> impl Iterator<Item = usize> + '_ { self.row(r).iter().enumerate().flat_map(|(i, &w)| (0..64).filter(move |b| w >> b & 1 == 1).map(move |b| i * 64 + b)) }
}

fn is_call(o: &Op) -> bool { matches!(o, Op::Call(..) | Op::Rt(Rt::Write | Rt::Read | Rt::Clock | Rt::Alloc, ..)) }

/// `stress` other than 0 picks registers at random from a random subset, spills more and joins
/// fewer copies. The program must still behave the same; the fuzzer uses it to reach the operand
/// placements that ordinary allocation rarely produces.
fn alloc(f: &Func, order: &[B], fold: &[bool], stress: u64) -> (Vec<L>, i32, Vec<u8>) {
    let mut seed = stress.wrapping_mul(0x9E3779B97F4A7C15);
    let mut rnd = |n: u64| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed % n };
    let (keep_r, keep_x) = if stress == 0 { (!0, !0) } else if rnd(2) == 0 { (rnd(1 << 16), rnd(1 << 16)) } else { (rnd(1 << 16) & rnd(1 << 16), rnd(1 << 16) & rnd(1 << 16)) };
    // Dense numbering of the values that need a home.
    let mut num = vec![usize::MAX; f.ops.len()];
    let mut vals: Vec<V> = vec![];
    let mut add = |v: V| { if !fold[v as usize] && !matches!(f.ops[v as usize], Op::Store(..) | Op::VStore(..) | Op::Check(..) | Op::Rt(Rt::Reset, ..)) && num[v as usize] == usize::MAX { num[v as usize] = vals.len(); vals.push(v); } };
    for &p in &f.params { add(p); }
    for &b in order { for &v in f.blocks[b].params.iter().chain(&f.blocks[b].ins) { add(v); } }
    let n = vals.len();
    let nb = f.blocks.len();
    let id = |v: V| num[v as usize];
    let (mut gen, mut kill, mut li, mut lo) = (Bits::new(nb, n), Bits::new(nb, n), Bits::new(nb, n), Bits::new(nb, n));
    for &b in order {
        for &p in &f.blocks[b].params { kill.set(b, id(p)); }
        for &v in &f.blocks[b].ins { if fold[v as usize] { continue; } for u in reads(f, fold, f.ops[v as usize].uses()) { if !kill.get(b, id(u)) { gen.set(b, id(u)); } } if num[v as usize] != usize::MAX { kill.set(b, id(v)); } }
        for u in reads(f, fold, f.blocks[b].term.uses()) { if !kill.get(b, id(u)) { gen.set(b, id(u)); } }
    }
    loop {
        let mut ch = false;
        for &b in order.iter().rev() {
            for (s, _) in f.blocks[b].term.succ() { for w in 0..lo.w { let x = li.d[s * li.w + w]; let y = &mut lo.d[b * lo.w + w]; if *y | x != *y { *y |= x; ch = true; } } }
            for w in 0..li.w { let x = gen.d[b * li.w + w] | (lo.d[b * li.w + w] & !kill.d[b * li.w + w]); let y = &mut li.d[b * li.w + w]; if *y != x { *y = x; ch = true; } }
        }
        if !ch { break; }
    }
    let class = |i: usize| isx(f.ty[vals[i] as usize]) || isv(f, vals[i]);
    let mut g = Bits::new(n, n);
    let mut across = vec![false; n];
    let mut cost = vec![0f64; n];
    let mut live = Bits::new(1, n);
    for &b in order {
        let w = 10f64.powi(f.blocks[b].depth.min(8) as i32);
        live.d.copy_from_slice(lo.row(b));
        for u in reads(f, fold, f.blocks[b].term.uses()) { live.set(0, id(u)); cost[id(u)] += w; }
        for &v in f.blocks[b].ins.iter().rev() {
            if fold[v as usize] { continue; }
            let o = &f.ops[v as usize];
            let me = id(v);
            if me != usize::MAX { live.clr(0, me); }
            for x in live.iter(0).collect::<Vec<_>>() { if me != usize::MAX && class(x) == class(me) { g.set(me, x); g.set(x, me); } if is_call(o) { across[x] = true; } }
            if me != usize::MAX { cost[me] += w; }
            for u in reads(f, fold, o.uses()) { live.set(0, id(u)); cost[id(u)] += w; }
        }
        let ps: Vec<usize> = if b == order[0] { f.params.iter().map(|p| id(*p)).collect() } else { f.blocks[b].params.iter().map(|p| id(*p)).collect() };
        for &p in &ps { live.set(0, p); cost[p] += w; }
        for &p in &ps { for x in live.iter(0).collect::<Vec<_>>() { if x != p && class(x) == class(p) { g.set(p, x); g.set(x, p); } } }
    }
    // Aggressive coalescing of block parameters with their arguments, hottest edges first.
    let mut rep: Vec<usize> = (0..n).collect();
    fn find(r: &mut [usize], mut x: usize) -> usize { while r[x] != x { r[x] = r[r[x]]; x = r[x]; } x }
    let mut mv: Vec<(u32, usize, usize)> = vec![];
    let mut hint: Vec<(usize, usize)> = vec![];
    for &b in order {
        for (s, a) in f.blocks[b].term.succ() { for (p, v) in f.blocks[s].params.iter().zip(a) { if !fold[*v as usize] { mv.push((f.blocks[b].depth.max(f.blocks[s].depth), id(*p), id(*v))); } } }
        for &v in &f.blocks[b].ins { if fold[v as usize] { continue; } match &f.ops[v as usize] {
            Op::Bin(o, x, y) if !isx(f.ty[v as usize]) => { for u in [x, y].into_iter().take(if matches!(o, BO::Sub | BO::Shl | BO::Shr | BO::Sar | BO::Sub32 | BO::Shl32 | BO::Ror32) { 1 } else { 2 }) { if !fold[*u as usize] { hint.push((id(v), id(*u))); } } }
            Op::Un(UO::Wrap, x) | Op::Sel(_, x, _) if !fold[*x as usize] => hint.push((id(v), id(*x))), _ => {} } }
    }
    mv.sort_by_key(|m| std::cmp::Reverse(m.0));
    for &(_, p, v) in &mv {
        let (a, b) = (find(&mut rep, p), find(&mut rep, v));
        if a == b || g.get(a, b) || class(a) != class(b) || (stress != 0 && rnd(2) == 0) { continue; }
        rep[b] = a; cost[a] += cost[b]; across[a] |= across[b];
        for x in g.iter(b).collect::<Vec<_>>() { g.set(a, x); g.set(x, a); }
    }
    let nodes: Vec<usize> = (0..n).filter(|&i| find(&mut rep, i) == i).collect();
    // Simplify: remove low-degree nodes; when stuck, remove the cheapest and hope.
    let k = |i: usize| if class(i) { if across[i] { 0 } else { XMM.len() } } else if across[i] { CALLEE.len() } else { GPR.len() };
    let mut adj: Vec<Vec<usize>> = vec![vec![]; n];
    for &i in &nodes { let s: HashSet<usize> = g.iter(i).map(|x| find(&mut rep, x)).filter(|x| *x != i).collect(); adj[i] = s.into_iter().collect(); adj[i].sort(); }
    let mut deg: Vec<usize> = adj.iter().map(|a| a.len()).collect();
    let mut left: Vec<usize> = nodes.clone();
    let mut stack = vec![];
    while !left.is_empty() {
        let at = left.iter().position(|&i| deg[i] < k(i)).unwrap_or_else(|| left.iter().enumerate().min_by(|a, b| (cost[*a.1] / (deg[*a.1] + 1) as f64).total_cmp(&(cost[*b.1] / (deg[*b.1] + 1) as f64))).unwrap().0);
        let i = left.swap_remove(at);
        for &x in &adj[i] { deg[x] = deg[x].saturating_sub(1); }
        stack.push(i);
    }
    let mut hints: Vec<Vec<usize>> = vec![vec![]; n];
    for (a, b) in hint.into_iter().chain(mv.iter().map(|m| (m.1, m.2))) { let (a, b) = (find(&mut rep, a), find(&mut rep, b)); if a != b { hints[a].push(b); hints[b].push(a); } }
    let mut col: Vec<Option<L>> = vec![None; n];
    let mut slots = 0;
    while let Some(i) = stack.pop() {
        let used: Vec<L> = adj[i].iter().filter_map(|&x| col[x]).collect();
        let cand: Vec<L> = if class(i) { if across[i] { vec![] } else { XMM.iter().map(|&r| L::X(r)).collect() } } else { GPR.iter().filter(|r| !across[i] || CALLEE.contains(r)).map(|&r| L::R(r)).collect() };
        let free: Vec<L> = cand.into_iter().filter(|c| !used.contains(c)).collect();
        let free: Vec<L> = if stress == 0 { free } else {
            let mut left: Vec<L> = free.into_iter().filter(|l| match l { L::R(r) => keep_r >> r & 1 == 1, L::X(r) => keep_x >> r & 1 == 1, _ => true }).collect();
            if left.is_empty() || rnd(4) == 0 { vec![] } else { let k = rnd(left.len() as u64) as usize; vec![left.swap_remove(k)] }
        };
        let pref = hints[i].iter().filter_map(|&h| col[h]).find(|c| free.contains(c));
        col[i] = Some(pref.or(free.first().copied()).unwrap_or_else(|| if isv(f, vals[i]) { slots += 4; L::VS((slots - 4) * 8) } else { slots += 1; L::S((slots - 1) * 8) }));
    }
    let mut loc = vec![L::None; f.ops.len()];
    for i in 0..n { loc[vals[i] as usize] = col[find(&mut rep, i)].unwrap(); }
    let saved = CALLEE.iter().copied().filter(|r| loc.contains(&L::R(*r))).collect();
    (loc, slots * 8, saved)
}

impl Ctx<'_> {
    fn l(&self, v: V) -> L { match self.f.ops[v as usize] { Op::CI(c) if self.fold[v as usize] => L::I(c), Op::CF(c) => L::C(c, self.f.ty[v as usize] == P::F32), _ => self.loc[v as usize] } }
    fn imm(&self, v: V) -> Option<i32> { if let L::I(c) = self.l(v) { Some(c as i32) } else { None } }
    /// The value in some register, loading into `tmp` if needed. Keeps flags.
    fn reg(&mut self, v: V, tmp: u8) -> u8 { match self.l(v) { L::R(r) => r, l => { self.mv(L::R(tmp), l); tmp } } }
    fn rmo(&mut self, v: V, tmp: u8) -> M { match self.l(v) { L::R(r) => M::Reg(r), L::S(s) => M::B(RSP, None, s), l => { self.mv(L::R(tmp), l); M::Reg(tmp) } } }
    fn xreg(&mut self, v: V, tmp: u8) -> u8 { match self.l(v) { L::X(r) => r, l => { self.mv(L::X(tmp), l); tmp } } }
    fn xm(&mut self, v: V) -> M { match self.l(v) { L::X(r) => M::Reg(r), L::S(s) => M::B(RSP, None, s), L::C(c, _) => M::Pool(self.a.pool(c)), _ => unreachable!() } }
    fn dst(&self, v: V) -> u8 { match self.loc[v as usize] { L::R(r) => r, _ => RAX } }
    fn xdst(&self, v: V) -> u8 { match self.loc[v as usize] { L::X(r) => r, _ => X15 } }
    fn done(&mut self, v: V, r: u8) { let l = self.loc[v as usize]; if matches!(l, L::S(_)) { self.mv(l, L::R(r)); } }
    fn xdone(&mut self, v: V, r: u8) { let l = self.loc[v as usize]; if matches!(l, L::S(_)) { self.mv(l, L::X(r)); } }
    fn mem(l: L) -> M { match l { L::S(s) => M::B(RSP, None, s), L::G(g) => M::Abs(g), _ => unreachable!() } }
    /// Any-to-any move that preserves flags. Memory-to-memory goes through rax, or xmm14 for vectors.
    fn mv(&mut self, d: L, s: L) {
        if d == s { return; }
        match (d, s) {
            (L::R(d), L::R(s)) => self.a.rm(&[0x8B], d, M::Reg(s)),
            (L::R(d), L::I(c)) => self.a.mov_imm_keep(d, c),
            (L::R(d), L::S(_) | L::G(_)) => self.a.rm(&[0x8B], d, Self::mem(s)),
            (L::S(_) | L::G(_), L::R(s)) => self.a.rm(&[0x89], s, Self::mem(d)),
            (L::S(_) | L::G(_), L::I(c)) if i32::try_from(c).is_ok() => { self.a.rm(&[0xC7], 0, Self::mem(d)); self.a.i32(c as i32); }
            (L::S(_) | L::G(_), L::C(c, _)) => { self.a.mov_imm_keep(RAX, c as i64); self.a.rm(&[0x89], RAX, Self::mem(d)); }
            (L::S(_) | L::G(_), L::I(_) | L::S(_) | L::G(_)) => { self.mv(L::R(RAX), s); self.mv(d, L::R(RAX)); }
            // All 256 bits: the same instruction moves vectors.
            (L::X(d), L::X(s)) => self.a.vex(0, 1, false, true, 0x28, d, 0, M::Reg(s)),
            (L::X(d), L::VS(_)) => self.a.vex(2, 1, false, true, 0x6F, d, 0, Self::vslot(s)),
            (L::VS(_), L::X(s)) => self.a.vex(2, 1, false, true, 0x7F, s, 0, Self::vslot(d)),
            (L::VS(_), L::VS(_)) => { self.mv(L::X(X14), s); self.mv(d, L::X(X14)); }
            (L::X(d), L::S(_) | L::G(_)) => self.a.vex(2, 1, false, false, 0x7E, d, 0, Self::mem(s)),
            (L::S(_) | L::G(_), L::X(s)) => self.a.vex(1, 1, false, false, 0xD6, s, 0, Self::mem(d)),
            (L::X(d), L::R(s)) => self.a.vex(1, 1, true, false, 0x6E, d, 0, M::Reg(s)),
            (L::R(d), L::X(s)) => self.a.vex(1, 1, true, false, 0x7E, s, 0, M::Reg(d)),
            (L::X(d), L::C(0, _)) => self.a.vex(0, 1, false, false, 0x57, d, d, M::Reg(d)),
            (L::X(d), L::C(c, _)) => { let p = self.a.pool(c); self.a.vex(2, 1, false, false, 0x7E, d, 0, M::Pool(p)) }
            _ => unreachable!("move {d:?} <- {s:?}"),
        }
    }
    /// Parallel move: all sources are read before any destination is written.
    fn pmove(&mut self, mut m: Vec<(L, L)>) {
        m.retain(|(d, s)| d != s);
        while !m.is_empty() {
            if let Some(i) = m.iter().position(|(d, _)| !m.iter().any(|(_, s)| s == d)) { let (d, s) = m.swap_remove(i); self.mv(d, s); continue; }
            // Only cycles are left: park one source in a scratch register.
            let s = m[0].1;
            let t = if matches!(s, L::X(_) | L::VS(_)) { L::X(X15) } else { L::R(RDX) };
            self.mv(t, s);
            for x in m.iter_mut() { if x.1 == s { x.1 = t; } }
        }
    }
    /// Address of base[idx]. May use rax and rdx.
    fn addr(&mut self, base: V, idx: V, size: i64) -> M {
        let b = self.reg(base, RAX);
        let (mut i, mut disp) = (idx, 0i64);
        while self.fold[i as usize] { match self.f.ops[i as usize] { Op::Bin(_, x, k) => { let Op::CI(c) = self.f.ops[k as usize] else { unreachable!() }; disp += c; i = x; } _ => break } }
        if let L::I(c) = self.l(i) {
            let d = (c + disp) * size;
            if let Ok(d) = i32::try_from(d) { return M::B(b, None, d); }
            self.a.mov_imm_keep(RDX, c + disp); return M::B(b, Some((RDX, size as u8)), 0);
        }
        let x = self.reg(i, RDX);
        M::B(b, Some((x, size as u8)), (disp * size) as i32)
    }
    /// If the address uses rax or rdx, reduce it to rax alone and free rdx.
    fn settle(&mut self, m: M) -> M { if let M::B(b, i, _) = m { if b == RAX || matches!(i, Some((RAX | RDX, _))) { self.a.rm(&[0x8D], RAX, m); return M::B(RAX, None, 0); } } m }

    /// The address of a load that is done by the instruction that uses it. May use rax and rdx.
    fn folded_load(&mut self, v: V) -> Option<M> {
        if !self.fold[v as usize] { return None; }
        if let Op::Load(b, i) | Op::VLoad(b, i) = self.f.ops[v as usize] { Some(self.addr(b, i, self.f.ty[v as usize].size())) } else { None }
    }
    /// The same for an instruction that writes register `d` before it reads memory. If the address
    /// needs `d`, the value goes to rdx first.
    fn memory_operand(&mut self, v: V, d: Option<u8>) -> Option<M> {
        let m = self.folded_load(v)?;
        let M::B(b, i, _) = m else { unreachable!() };
        if Some(b) == d || i.is_some_and(|(x, _)| Some(x) == d) { self.extend(self.f.ty[v as usize], RDX, m); return Some(M::Reg(RDX)); }
        Some(m)
    }

    /// Emits a comparison and returns the condition code that means "true".
    fn cond(&mut self, v: V) -> u8 {
        if self.fold[v as usize] { match self.f.ops[v as usize] {
            Op::Cmp(c, a, b) if self.is_load(a) || self.is_load(b) => {
                let (x, o) = if self.is_load(a) { (a, b) } else { (b, a) };
                let m = self.folded_load(x).unwrap(); let m = self.settle(m);
                let t = self.f.ty[x as usize];
                let r = self.reg(o, RDX); self.a.op(&[], t.size() == 8, &[if x == a { 0x39 } else { 0x3B }], r, m, false, 0);
                // Unsigned 32-bit values are compared as 64-bit ones; in 32 bits the order is unsigned.
                return cc(if t == P::U32 { match c { CC::Lt => CC::B, CC::Le => CC::Be, CC::Gt => CC::A, CC::Ge => CC::Ae, c => c } } else { c });
            }
            Op::Cmp(c, a, b) => {
                if let Some(k) = self.imm(b) {
                    let m = self.rmo(a, RAX);
                    if let (0, M::Reg(r)) = (k, m) { self.a.rm(&[0x85], r, m); }
                    else if (-128..128).contains(&k) { self.a.op(&[], true, &[0x83], 7, m, false, 1); self.a.b(&[k as u8]); }
                    else { self.a.op(&[], true, &[0x81], 7, m, false, 4); self.a.i32(k); }
                } else { let r = self.reg(a, RAX); let m = self.rmo(b, RDX); self.a.rm(&[0x3B], r, m); }
                return cc(c);
            }
            Op::FCmp(c, a, b) => {
                // Written so that an unordered result (NaN) is false.
                let (a, b, c) = match c { CC::Lt => (b, a, 7), CC::Le => (b, a, 3), CC::Gt => (a, b, 7), _ => (a, b, 3) };
                let s = self.f.ty[a as usize] == P::F32;
                let r = self.xreg(a, X14); let m = match self.folded_load(b) { Some(m) => m, None => self.xm(b) };
                self.a.vex(if s { 0 } else { 1 }, 1, false, false, 0x2E, r, 0, m);
                return c;
            }
            Op::VAny(a) => { let x = self.vreg(a, X14); self.a.vex(1, 2, false, true, 0x17, x, 0, M::Reg(x)); return 5; } // vptest
            _ => {}
        } }
        if let L::I(c) = self.l(v) { self.a.mov_imm(RAX, c); self.a.rm(&[0x85], RAX, M::Reg(RAX)); return 5; }
        let r = self.reg(v, RAX); self.a.op(&[], false, &[0x85], r, M::Reg(r), false, 0); 5
    }
    /// The address of a constant counts from the end of the instruction, here one byte further on.
    fn pool_trail(&mut self, m: M) { if let M::Pool(_) = m { let n = self.a.pool_fix.len() - 1; let at = self.a.pool_fix[n].0; self.a.code[at..at + 4].copy_from_slice(&(-1i32).to_le_bytes()); } }
    /// xmm14: all ones if `a c b`, else zeros.
    fn fmask(&mut self, c: CC, a: V, b: V) {
        let s = self.f.ty[a as usize] == P::F32;
        let r = self.xreg(a, X14); let m = match self.folded_load(b) { Some(m) => m, None => self.xm(b) };
        self.a.vex(if s { 2 } else { 3 }, 1, false, false, 0xC2, X14, r, m);
        self.a.b(&[predicate(c)]);
        self.pool_trail(m);
    }
    fn is_load(&self, v: V) -> bool { self.fold[v as usize] && matches!(self.f.ops[v as usize], Op::Load(..) | Op::VLoad(..)) }
    fn trap(&mut self, c: u8, id: u32) { let l = self.a.label(); self.traps.push((l, id)); self.a.jcc(c, l); }

    fn bin(&mut self, v: V, o: BO, a: V, b: V) {
        // Immediates go second. Value numbering sees to it, but a parameter can become a constant later.
        let (a, b) = if commutes(o) && self.imm(a).is_some() && self.imm(b).is_none() { (b, a) } else { (a, b) };
        if let Some(op) = match o { BO::FAdd | BO::FAddR => Some(0x58), BO::FSub => Some(0x5C), BO::FMul | BO::FMulR => Some(0x59), BO::FDiv => Some(0x5E), BO::FMin => Some(0x5D), BO::FMax => Some(0x5F), _ => None } {
            let pp = if self.f.ty[v as usize] == P::F32 { 2 } else { 3 };
            let x = self.xreg(a, X14); let m = match self.folded_load(b) { Some(m) => m, None => self.xm(b) }; let d = self.xdst(v);
            self.a.vex(pp, 1, false, false, op, d, x, m); return self.xdone(v, d);
        }
        let d = self.dst(v);
        match o {
            BO::Shl | BO::Shr | BO::Sar => {
                if let Some(k) = self.imm(b) {
                    self.mv(L::R(d), self.l(a));
                    self.a.rm(&[0xC1], match o { BO::Shl => 4, BO::Shr => 5, _ => 7 }, M::Reg(d)); self.a.b(&[k as u8 & 63]);
                } else {
                    let m = self.rmo(a, RAX); let c = self.reg(b, RDX);
                    self.a.vex(match o { BO::Shl => 1, BO::Shr => 3, _ => 2 }, 2, true, false, 0xF7, d, c, m);
                }
            }
            BO::DivS | BO::RemS | BO::DivU | BO::RemU | BO::MulHU => {
                let m = match self.l(b) { L::R(r) => M::Reg(r), L::S(s) => M::B(RSP, None, s), L::I(c) => { self.a.rm(&[0xC7], 0, M::B(RSP, None, -8)); self.a.i32(c as i32); M::B(RSP, None, -8) } _ => unreachable!() };
                self.mv(L::R(RAX), self.l(a));
                let s = matches!(o, BO::DivS | BO::RemS);
                if o == BO::MulHU { self.a.rm(&[0xF7], 4, m); self.mv(L::R(d), L::R(RDX)); return self.done(v, d); }
                if s { self.a.b(&[0x48, 0x99]); } else { self.a.mov_imm(RDX, 0); }
                self.a.rm(&[0xF7], if s { 7 } else { 6 }, m);
                self.mv(L::R(d), L::R(if matches!(o, BO::DivS | BO::DivU) { RAX } else { RDX }));
            }
            BO::Ror32 => { let k = self.imm(b).unwrap(); let m = self.rmo(a, RAX); self.a.vex(3, 3, false, false, 0xF0, d, 0, m); self.a.b(&[k as u8]); }
            BO::Shl32 => { let k = self.imm(b).unwrap(); self.mv(L::R(d), self.l(a)); self.a.op(&[], false, &[0xC1], 4, M::Reg(d), false, 1); self.a.b(&[k as u8]); }
            BO::Mul32 if self.imm(b).is_some() => { let k = self.imm(b).unwrap(); let m = self.rmo(a, RAX); self.a.op(&[], false, &[0x69], d, m, false, 4); self.a.i32(k); }
            BO::Mul if self.imm(b).is_some() => { let k = self.imm(b).unwrap(); let m = self.rmo(a, RAX);
                if (-128..128).contains(&k) { self.a.op(&[], true, &[0x6B], d, m, false, 1); self.a.b(&[k as u8]); } else { self.a.op(&[], true, &[0x69], d, m, false, 4); self.a.i32(k); } }
            _ => {
                let (mut a, mut b) = (a, b);
                let com = !matches!(o, BO::Sub | BO::Sub32 | BO::AndN);
                let w = !matches!(o, BO::Add32 | BO::Sub32 | BO::Mul32) && !narrow(self.f, v);
                if self.is_load(a) { std::mem::swap(&mut a, &mut b); }
                if o == BO::AndN {
                    let m = match self.memory_operand(b, if matches!(self.l(a), L::R(_)) { None } else { Some(RAX) }) { Some(m) => m, None => self.rmo(b, RDX) };
                    let x = self.reg(a, RAX); self.a.vex(0, 2, w, false, 0xF2, d, x, m);
                    return self.done(v, d);
                }
                if com && self.l(b) == L::R(d) { std::mem::swap(&mut a, &mut b); }
                if matches!(o, BO::Add | BO::Add32) { if let L::R(ra) = self.l(a) { if ra != d {
                    if let Some(k) = self.imm(b) { self.a.op(&[], w, &[0x8D], d, M::B(ra, None, k), false, 0); return self.done(v, d); }
                    if let L::R(rb) = self.l(b) { self.a.op(&[], w, &[0x8D], d, M::B(ra, Some((rb, 1)), 0), false, 0); return self.done(v, d); }
                } } }
                let t = if !com && self.l(b) == L::R(d) && self.l(a) != L::R(d) { RAX } else { d };
                let clash = if self.l(a) == L::R(t) { None } else { Some(t) };
                let mem = self.memory_operand(b, clash);
                self.mv(L::R(t), self.l(a));
                if let Some(k) = self.imm(b) {
                    let e = match o { BO::Add | BO::Add32 => 0, BO::Or => 1, BO::And => 4, BO::Sub | BO::Sub32 => 5, BO::Xor => 6, _ => unreachable!() };
                    if (-128..128).contains(&k) { self.a.op(&[], w, &[0x83], e, M::Reg(t), false, 1); self.a.b(&[k as u8]); } else { self.a.op(&[], w, &[0x81], e, M::Reg(t), false, 4); self.a.i32(k); }
                } else {
                    let m = match mem { Some(m) => m, None => self.rmo(b, RDX) };
                    let opc: &[u8] = match o { BO::Add | BO::Add32 => &[0x03], BO::Or => &[0x0B], BO::And => &[0x23], BO::Sub | BO::Sub32 => &[0x2B], BO::Xor => &[0x33], BO::Mul | BO::Mul32 => &[0x0F, 0xAF], _ => unreachable!() };
                    self.a.op(&[], w, opc, t, m, false, 0);
                }
                self.mv(L::R(d), L::R(t));
            }
        }
        self.done(v, d);
    }
    fn extend(&mut self, t: P, d: u8, m: M) {
        match t {
            P::I8 => self.a.op(&[], true, &[0x0F, 0xBE], d, m, true, 0), P::I16 => self.a.rm(&[0x0F, 0xBF], d, m), P::I32 => self.a.rm(&[0x63], d, m),
            P::U8 | P::Bool => self.a.op(&[], false, &[0x0F, 0xB6], d, m, true, 0), P::U16 => self.a.op(&[], false, &[0x0F, 0xB7], d, m, false, 0),
            P::U32 => self.a.op(&[], false, &[0x8B], d, m, false, 0), _ => self.a.rm(&[0x8B], d, m),
        }
    }
    fn args(&self, a: &[V]) -> Vec<(L, L)> {
        let (mut i, mut x, mut g) = (0, 0, 0); let mut m = vec![];
        for &v in a {
            let d = if isx(self.f.ty[v as usize]) { x += 1; if x <= 8 { L::X(x as u8 - 1) } else { g += 1; L::G(ARGS + g * 8) } } else { i += 1; if i <= ARG_I.len() { L::R(ARG_I[i - 1]) } else { g += 1; L::G(ARGS + g * 8) } };
            m.push((d, self.l(v)));
        }
        m
    }
    fn ins(&mut self, v: V) {
        if self.fold[v as usize] { return; }
        let t = self.f.ty[v as usize];
        match self.f.ops[v as usize].clone() {
            Op::Param | Op::Nop | Op::Here | Op::CF(_) => {}
            o @ (Op::VLoad(..) | Op::VStore(..) | Op::VBin(..) | Op::VShift(..) | Op::VUn(..) | Op::VSplat(_) | Op::VCmp(..) | Op::VSel(..) | Op::VWide(..)) => self.vins(v, o),
            Op::VFold(o, a) => self.vfold(v, o, a),
            Op::VLane(k, a) => {
                let (x, d) = (self.vreg(a, X14), self.dst(v));
                let x = if k >= 2 { self.a.vex(1, 3, false, true, 0x39, x, 0, M::Reg(X14)); self.a.b(&[1]); X14 } else { x }; // vextracti128
                if k % 2 == 0 { self.a.vex(1, 1, true, false, 0x7E, x, 0, M::Reg(d)); } else { self.a.vex(1, 3, true, false, 0x16, x, 0, M::Reg(d)); self.a.b(&[1]); } // vmovq, vpextrq
                self.done(v, d);
            }
            Op::CI(c) => { let d = self.dst(v); self.a.mov_imm(d, c); self.done(v, d); }
            Op::Str(i) => { let d = self.dst(v); self.a.b(&[0x48 | d >> 3, 0xB8 | d & 7]); self.a.str_fix.push((self.a.code.len(), i)); self.a.b(&[0; 8]); self.done(v, d); }
            Op::Bin(o, a, b) => self.bin(v, o, a, b),
            Op::Un(o, a) => match o {
                UO::Wrap => { let d = self.dst(v); let m = self.rmo(a, RAX); self.extend(t, d, m); self.done(v, d); }
                UO::Sqrt => { let d = self.xdst(v); let m = self.xm(a); let x = if let M::Reg(r) = m { r } else { d }; self.a.vex(if t == P::F32 { 2 } else { 3 }, 1, false, false, 0x51, d, x, m); self.xdone(v, d); }
                UO::FToF => { let d = self.xdst(v); let r = self.xreg(a, X14); self.a.vex(if t == P::F32 { 3 } else { 2 }, 1, false, false, 0x5A, d, r, M::Reg(r)); self.xdone(v, d); }
                UO::IToF => { let d = self.xdst(v); let m = self.rmo(a, RAX); self.a.vex(0, 1, false, false, 0x57, X14, X14, M::Reg(X14)); self.a.vex(if t == P::F32 { 2 } else { 3 }, 1, true, false, 0x2A, d, X14, m); self.xdone(v, d); }
                UO::UToF => {
                    // Values >= 2^63: halve keeping the sticky bit, convert, double.
                    let d = self.xdst(v); let pp = if t == P::F32 { 2 } else { 3 };
                    self.mv(L::R(RAX), self.l(a));
                    self.a.vex(0, 1, false, false, 0x57, X14, X14, M::Reg(X14));
                    let (big, end) = (self.a.label(), self.a.label());
                    self.a.rm(&[0x85], RAX, M::Reg(RAX)); self.a.jcc(8, big);
                    self.a.vex(pp, 1, true, false, 0x2A, d, X14, M::Reg(RAX)); self.a.jmp(end);
                    self.a.bind(big);
                    self.a.rm(&[0x8B], RDX, M::Reg(RAX)); self.a.rm(&[0xD1], 5, M::Reg(RAX)); self.a.rm(&[0x83], 4, M::Reg(RDX)); self.a.b(&[1]); self.a.rm(&[0x0B], RAX, M::Reg(RDX));
                    self.a.vex(pp, 1, true, false, 0x2A, d, X14, M::Reg(RAX)); self.a.vex(pp, 1, false, false, 0x58, d, d, M::Reg(d));
                    self.a.bind(end); self.xdone(v, d);
                }
                UO::FToI => { let d = self.dst(v); let m = self.xm(a); self.a.vex(3, 1, true, false, 0x2C, d, 0, m); self.done(v, d); }
                UO::FToBits => { let d = self.dst(v); let r = self.xreg(a, X14); self.a.vex(1, 1, true, false, 0x7E, r, 0, M::Reg(d)); self.done(v, d); }
                UO::BitsToF => { let d = self.xdst(v); let r = self.reg(a, RAX); self.a.vex(1, 1, true, false, 0x6E, d, 0, M::Reg(r)); self.xdone(v, d); }
            },
            Op::Cmp(..) | Op::VAny(_) => {
                self.fold[v as usize] = true; let k = self.cond(v); self.fold[v as usize] = false;
                let d = self.dst(v); self.a.op(&[], false, &[0x0F, 0x90 | k], 0, M::Reg(RAX), true, 0); self.extend(P::U8, d, M::Reg(RAX)); self.done(v, d);
            }
            Op::FCmp(c, a, b) => {
                let d = self.dst(v);
                self.fmask(c, a, b);
                self.a.vex(1, 1, false, false, 0x7E, X14, 0, M::Reg(d)); self.a.op(&[], false, &[0x83], 4, M::Reg(d), false, 1); self.a.b(&[1]);
                self.done(v, d);
            }
            Op::Sel(c, a, b) if isx(t) => {
                // A mask in xmm14, then vblendvps or vblendvpd, which read the top bit.
                match self.f.ops[c as usize] {
                    // Folded, its operands are read here. The one that may be in memory goes second.
                    Op::FCmp(o, p, q) if self.fold[c as usize] => { let (p, q, o) = if matches!(o, CC::Lt | CC::Le) { (q, p, o.swap()) } else { (p, q, o) }; self.fmask(o, p, q); }
                    _ => {
                        let k = self.cond(c);
                        self.a.op(&[], false, &[0x0F, 0x90 | k], 0, M::Reg(RAX), true, 0); self.extend(P::U8, RAX, M::Reg(RAX));
                        self.a.op(&[], true, &[0xF7], 3, M::Reg(RAX), false, 0); // neg
                        self.a.vex(1, 1, true, false, 0x6E, X14, 0, M::Reg(RAX));
                    }
                }
                let d = self.xdst(v); let y = self.xreg(b, X15);
                // A constant is 8 bytes and this reads 16: put it in a register if one is free, or make room.
                let m = match self.l(a) { L::C(..) if y != X15 || d != X15 => { let r = if y != X15 { X15 } else { d }; self.mv(L::X(r), self.l(a)); M::Reg(r) } L::C(..) => { self.a.wide = true; self.xm(a) } _ => self.xm(a) };
                self.a.vex(1, 3, false, false, if t == P::F32 { 0x4A } else { 0x4B }, d, y, m); self.a.b(&[X14 << 4]);
                self.pool_trail(m);
                self.xdone(v, d);
            }
            Op::Sel(c, a, b) => {
                let k = self.cond(c); let d = self.dst(v);
                // Moves below keep the flags.
                if self.l(a) == L::R(d) { let m = self.rmo(b, RDX); self.a.rm(&[0x0F, 0x40 | (k ^ 1)], d, m); }
                else { self.mv(L::R(d), self.l(b)); let m = self.rmo(a, RDX); self.a.rm(&[0x0F, 0x40 | k], d, m); }
                self.done(v, d);
            }
            Op::Load(b, i) => {
                let m = self.addr(b, i, t.size());
                if isx(t) { let d = self.xdst(v); self.a.vex(if t == P::F32 { 2 } else { 3 }, 1, false, false, 0x10, d, 0, m); self.xdone(v, d); }
                else { let d = self.dst(v); self.extend(t, d, m); self.done(v, d); }
            }
            Op::Store(p, b, i, x) => {
                let mut m = self.addr(b, i, p.size());
                if isx(p) { let r = self.xreg_mem(x, &mut m); self.a.vex(if p == P::F32 { 2 } else { 3 }, 1, false, false, 0x11, r, 0, m); return; }
                let pre: &[u8] = if p.size() == 2 { &[0x66] } else { &[] };
                if let Some(k) = self.imm(x) {
                    let n = p.size().min(4);
                    self.a.op(pre, p.size() == 8, &[if n == 1 { 0xC6 } else { 0xC7 }], 0, m, false, n as i32); self.a.b(&k.to_le_bytes()[..n as usize]); return;
                }
                let r = match self.l(x) { L::R(r) => r, l => { m = self.settle(m); self.mv(L::R(RDX), l); RDX } };
                self.a.op(pre, p.size() == 8, &[if p.size() == 1 { 0x88 } else { 0x89 }], r, m, p.size() == 1, 0);
            }
            Op::PtrAdd(b, i, s) => { let m = self.addr_plain(b, i, s); let d = self.dst(v); self.a.rm(&[0x8D], d, m); self.done(v, d); }
            Op::Check(c, id) => { let k = self.cond(c); self.trap(k ^ 1, id); }
            Op::OvBin(o, a, b, id) => {
                let d = RAX;
                self.mv(L::R(d), self.l(a));
                let m = self.rmo(b, RDX);
                let k = match o { Ov::AddS => { self.a.rm(&[0x03], d, m); 0 } Ov::SubS => { self.a.rm(&[0x2B], d, m); 0 } Ov::MulS => { self.a.rm(&[0x0F, 0xAF], d, m); 0 }
                    Ov::AddU => { self.a.rm(&[0x03], d, m); 2 } Ov::SubU => { self.a.rm(&[0x2B], d, m); 2 } Ov::MulU => { self.a.rm(&[0xF7], 4, m); 0 } };
                self.trap(k, id);
                let l = self.loc[v as usize]; self.mv(l, L::R(RAX));
            }
            Op::Call(c, a) => {
                let m = self.args(&a); self.pmove(m);
                self.a.b(&[0xE8]); self.a.rel(self.fl[c]);
                if self.f.ty[v as usize] != P::Bool || self.loc[v as usize] != L::None { let l = self.loc[v as usize]; self.mv(l, if isx(t) { L::X(X15) } else { L::R(RAX) }); }
            }
            Op::Rt(r, a, id) => {
                let l = self.loc[v as usize];
                match r {
                    Rt::Write | Rt::Read => {
                        let m = vec![(L::R(7), self.l(a[0])), (L::R(6), self.l(a[1])), (L::R(10), self.l(a[2]))]; self.pmove(m);
                        self.mv(L::R(RDX), L::R(10)); self.a.mov_imm(RAX, (r == Rt::Write) as i64); self.a.b(&[0x0F, 0x05]); self.mv(l, L::R(RAX));
                    }
                    Rt::Clock => { self.a.b(&[0xE8]); self.a.rel(self.rt.clock); self.mv(l, L::R(RAX)); }
                    Rt::Alloc => { self.mv(L::R(7), self.l(a[0])); self.a.b(&[0xE8]); self.a.rel(self.rt.alloc); self.a.rm(&[0x85], RAX, M::Reg(RAX)); self.trap(4, id); self.mv(l, L::R(RAX)); }
                    Rt::Mark => self.mv(l, L::G(ARENA_CUR)),
                    Rt::Reset => { let r = self.reg(a[0], RAX); self.mv(L::G(ARENA_CUR), L::R(r)); }
                }
            }
        }
    }
    fn vslot(l: L) -> M { if let L::VS(s) = l { M::B(RSP, None, s) } else { unreachable!() } }
    fn vreg(&mut self, v: V, tmp: u8) -> u8 { match self.loc[v as usize] { L::X(r) => r, l => { self.a.vex(2, 1, false, true, 0x6F, tmp, 0, Self::vslot(l)); tmp } } }
    fn vrm(&self, v: V) -> M { match self.loc[v as usize] { L::X(r) => M::Reg(r), l => Self::vslot(l) } }
    /// Vector instructions. `w` = lane bytes.
    fn vins(&mut self, v: V, o: Op) {
        let t = self.f.ty[v as usize];
        let w = 32 / self.f.lanes[v as usize] as i64;
        if let Op::VStore(p, b, i, x) = o {
            let m = self.addr(b, i, p.size());
            let r = self.vreg(x, X15);
            if p.size() == w { self.a.vex(2, 1, false, true, 0x7F, r, 0, m); return; }
            // The lanes already hold values that fit the element, so packing cannot saturate.
            // Halve the lanes: the high half goes to xmm14, then both are packed into xmm14.
            let half = |a: &mut Asm, from: u8| { a.vex(1, 3, false, true, 0x39, from, 0, M::Reg(X14)); a.b(&[1]); }; // vextracti128
            let pack = |a: &mut Asm, w: i64, low: u8, high: u8| match w {
                4 => a.vex(1, 2, false, false, 0x2B, X14, low, M::Reg(high)), // vpackusdw
                _ => a.vex(1, 1, false, false, 0x67, X14, low, M::Reg(high)), // vpackuswb
            };
            half(self.a, r);
            pack(self.a, w, r, X14);
            match (w, p.size()) {
                (4, 2) | (2, 1) => self.a.vex(2, 1, false, false, 0x7F, X14, 0, m), // vmovdqu, 16 bytes
                (4, 1) => { pack(self.a, 2, X14, X14); self.a.vex(1, 1, false, false, 0xD6, X14, 0, m) } // vmovq, 8 bytes
                _ => unreachable!("store of {} bytes from lanes of {w}", p.size()),
            }
            return;
        }
        let home = self.loc[v as usize];
        let d = if let L::X(r) = home { r } else { X15 };
        match o {
            Op::VLoad(b, i) => {
                let m = self.addr(b, i, t.size());
                if t.size() == w { self.a.vex(2, 1, false, true, 0x6F, d, 0, m); return self.vdone(home, d); }
                // vpmovsx / vpmovzx, from and to.
                let op = match (t.size(), w) { (1, 2) => 0x20, (1, 4) => 0x21, (1, 8) => 0x22, (2, 4) => 0x23, (2, 8) => 0x24, (4, 8) => 0x25, _ => unreachable!() };
                self.a.vex(1, 2, false, true, if t.signed() { op } else { op + 0x10 }, d, 0, m);
            }
            Op::VSplat(x) => {
                // vpxor makes a zero sooner, but the sieve, which stores it, is 1% slower with it, for a
                // reason we did not find (runs/2027-01-01-reductions). So only for zeros that stay in registers.
                let stored = || self.f.ops.iter().any(|o| matches!(o, Op::VStore(_, _, _, y) if *y == v));
                if self.l(x) == L::I(0) && !stored() { self.a.vex(1, 1, false, true, 0xEF, d, d, M::Reg(d)); }
                else if t.float() { let m = self.xm(x); self.a.vex(1, 2, false, true, if w == 8 { 0x19 } else { 0x18 }, d, 0, m); }
                else { let r = self.reg(x, RAX); self.a.vex(1, 1, true, false, 0x6E, X14, 0, M::Reg(r)); self.a.vex(1, 2, false, true, match w { 1 => 0x78, 2 => 0x79, 4 => 0x58, _ => 0x59 }, d, 0, M::Reg(X14)); }
            }
            Op::VBin(o, a, b) => {
                let (a, b) = if self.is_load(a) { (b, a) } else { (a, b) };
                let x = self.vreg(a, X14); let m = match self.folded_load(b) { Some(m) => m, None => self.vrm(b) };
                let (pp, mm, op) = Self::lanewise(o, w);
                self.a.vex(pp, mm, false, true, op, d, x, m);
            }
            Op::VWide(high, signed, a) => {
                let m = if high { let x = self.vreg(a, X14); self.a.vex(1, 3, false, true, 0x39, x, 0, M::Reg(X14)); self.a.b(&[1]); M::Reg(X14) } else { self.vrm(a) };
                let op = match w { 2 => 0x20, 4 => 0x23, 8 => 0x25, _ => unreachable!() };
                self.a.vex(1, 2, false, true, if signed { op } else { op + 0x10 }, d, 0, m);
            }
            Op::VShift(o, a, k) => { let x = self.vreg(a, X14); self.vshift(o, w, d, x, k); }
            Op::VUn(UO::Sqrt, a) => { let m = self.vrm(a); self.a.vex((w == 8) as u8, 1, false, true, 0x51, d, 0, m); }
            Op::VUn(_, a) => {
                // Truncate to the element type inside a wider lane.
                let x = self.vreg(a, X14); let k = ((w - t.size()) * 8) as u8;
                if k == 0 { if d != x { self.a.vex(2, 1, false, true, 0x6F, d, 0, M::Reg(x)); } }
                else { self.vshift(BO::Shl, w, d, x, k); self.vshift(if t.signed() { BO::Sar } else { BO::Shr }, w, d, d, k); }
            }
            Op::VCmp(c, a, b) => {
                let x = self.vreg(a, X14); let m = match self.folded_load(b) { Some(m) => m, None => self.vrm(b) };
                if self.f.ty[a as usize].float() { self.a.vex((w == 8) as u8, 1, false, true, 0xC2, d, x, m); self.a.b(&[predicate(c)]); } // vcmpps, vcmppd
                else {
                    // vpcmpgt and vpcmpeq.
                    let (mm, gt, eq) = match w { 1 => (1, 0x64, 0x74), 2 => (1, 0x65, 0x75), 4 => (1, 0x66, 0x76), _ => (2, 0x37, 0x29) };
                    self.a.vex(1, mm, false, true, match c { CC::Gt => gt, CC::Eq => eq, _ => unreachable!("vector comparison {c:?}") }, d, x, m);
                }
            }
            Op::VSel(k, x, y) => {
                let k = self.vreg(k, X14); let y = self.vreg(y, X15); let m = self.vrm(x);
                self.a.vex(1, 3, false, true, 0x4C, d, y, m); self.a.b(&[k << 4]); // vpblendvb
            }
            _ => unreachable!(),
        }
        self.vdone(home, d);
    }
    /// Opcode of an operation on lanes of `w` bytes: prefix, map, byte.
    fn lanewise(o: BO, w: i64) -> (u8, u8, u8) {
        let pd = (w == 8) as u8;
        match o {
            BO::FAdd | BO::FAddR => (pd, 1, 0x58), BO::FSub => (pd, 1, 0x5C), BO::FMul | BO::FMulR => (pd, 1, 0x59), BO::FDiv => (pd, 1, 0x5E), BO::FMin => (pd, 1, 0x5D), BO::FMax => (pd, 1, 0x5F),
            BO::And => (1, 1, 0xDB), BO::AndN => (1, 1, 0xDF), BO::Or => (1, 1, 0xEB), BO::Xor => (1, 1, 0xEF),
            BO::Add => (1, 1, match w { 1 => 0xFC, 2 => 0xFD, 4 => 0xFE, _ => 0xD4 }), BO::Sub => (1, 1, match w { 1 => 0xF8, 2 => 0xF9, 4 => 0xFA, _ => 0xFB }),
            BO::Mul if w == 2 => (1, 1, 0xD5), BO::Mul if w == 4 => (1, 2, 0x40), BO::HiU if w == 2 => (1, 1, 0xE4), BO::HiS if w == 2 => (1, 1, 0xE5),
            BO::MinS => match w { 1 => (1, 2, 0x38), 2 => (1, 1, 0xEA), 4 => (1, 2, 0x39), _ => unreachable!() },
            BO::MaxS => match w { 1 => (1, 2, 0x3C), 2 => (1, 1, 0xEE), 4 => (1, 2, 0x3D), _ => unreachable!() },
            BO::MinU => match w { 1 => (1, 1, 0xDA), 2 => (1, 2, 0x3A), 4 => (1, 2, 0x3B), _ => unreachable!() },
            BO::MaxU => match w { 1 => (1, 1, 0xDE), 2 => (1, 2, 0x3E), 4 => (1, 2, 0x3F), _ => unreachable!() },
            BO::Madd if w == 4 => (1, 1, 0xF5), BO::Sad if w == 8 => (1, 1, 0xF6), BO::MulLoS if w == 8 => (1, 2, 0x28), BO::MulLoU if w == 8 => (1, 1, 0xF4),
            _ => unreachable!("{o:?} on lanes of {w}"),
        }
    }
    /// Joins all lanes of `a`: the upper half onto the lower, until one lane is left. Uses xmm14 and xmm15.
    fn vfold(&mut self, v: V, o: BO, a: V) {
        let (t, w) = (self.f.ty[v as usize], 32 / self.f.lanes[a as usize] as i64);
        let (pp, mm, op) = Self::lanewise(o, w);
        let mut x = self.vreg(a, X14);
        let mut half = 16;
        while half >= w {
            if half == 16 { self.a.vex(1, 3, false, true, 0x39, x, 0, M::Reg(X15)); self.a.b(&[1]); } // vextracti128
            else { self.a.vex(1, 1, false, false, 0x73, 3, X15, M::Reg(x)); self.a.b(&[half as u8]); } // vpsrldq
            self.a.vex(pp, mm, false, false, op, X14, x, M::Reg(X15));
            x = X14; half /= 2;
        }
        if t.float() {
            let d = self.xdst(v);
            self.mv(L::X(d), L::X(X14));
            return self.xdone(v, d);
        }
        let d = self.dst(v);
        self.a.vex(1, 1, w == 8, false, 0x7E, X14, 0, M::Reg(d)); // vmovd, vmovq
        self.extend(t, d, M::Reg(d)); self.done(v, d);
    }
    fn vdone(&mut self, home: L, d: u8) { if let L::VS(_) = home { self.a.vex(2, 1, false, true, 0x7F, d, 0, Self::vslot(home)); } }
    fn vshift(&mut self, o: BO, w: i64, d: u8, x: u8, k: u8) {
        let op = match w { 2 => 0x71, 4 => 0x72, 8 => 0x73, _ => unreachable!() };
        let e = match o { BO::Shl => 6, BO::Shr => 2, BO::Sar if w < 8 => 4, _ => unreachable!() };
        self.a.vex(1, 1, false, true, op, e, d, M::Reg(x)); self.a.b(&[k]);
    }
    fn addr_plain(&mut self, b: V, i: V, s: i64) -> M { let r = self.reg(b, RAX); match self.l(i) { L::I(c) if i32::try_from(c * s).is_ok() => M::B(r, None, (c * s) as i32), _ => { let x = self.reg(i, RDX); M::B(r, Some((x, s as u8)), 0) } } }
    fn xreg_mem(&mut self, x: V, _m: &mut M) -> u8 { match self.l(x) { L::X(r) => r, L::C(c, _) if c != 0 => { let p = self.a.pool(c); self.a.vex(2, 1, false, false, 0x7E, X14, 0, M::Pool(p)); X14 } l => { self.mv(L::X(X14), l); X14 } } }
    fn epilogue(&mut self) {
        if self.frame > 0 { self.a.rm(&[0x81], 0, M::Reg(RSP)); self.a.i32(self.frame); }
        for &r in self.saved.clone().iter().rev() { if r > 7 { self.a.b(&[0x41]); } self.a.b(&[0x58 | r & 7]); }
        self.a.b(&[0xC3]);
    }
}

fn func(f: &Func, me: usize, fl: &[usize], a: &mut Asm, traps: &mut Vec<(usize, u32)>, rt: &RtL, stress: u64) -> Result<(), String> {
    let mut f = f.clone();
    split_critical(&mut f);
    let order = layout(&f);
    let fold = folded(&f, &order);
    let (loc, frame, saved) = alloc(&f, &order, &fold, stress);
    crate::regcheck::check(&f, &order, &crate::regcheck::Allocation { loc: &loc, fold: &fold, frame, saved: &saved }).map_err(|e| format!("register allocation of `{}` is wrong: {e}", f.name))?;
    a.gap(Fill::Align(16));
    a.bind(fl[me]);
    for &r in &saved { if r > 7 { a.b(&[0x41]); } a.b(&[0x50 | r & 7]); }
    if frame > 0 { a.rm(&[0x81], 5, M::Reg(RSP)); a.i32(frame); }
    let bl: Vec<usize> = f.blocks.iter().map(|_| a.label()).collect();
    let mut c = Ctx { f: &f, a, loc, fold, frame, saved, fl, bl, traps, rt };
    // Incoming arguments use the caller's view of the convention.
    let inc: Vec<(L, L)> = { let (mut i, mut x, mut g) = (0, 0, 0); f.params.iter().map(|&p| { let s = if isx(f.ty[p as usize]) { x += 1; if x <= 8 { L::X(x as u8 - 1) } else { g += 1; L::G(ARGS + g * 8) } } else { i += 1; if i <= ARG_I.len() { L::R(ARG_I[i - 1]) } else { g += 1; L::G(ARGS + g * 8) } }; (c.loc[p as usize], s) }).collect() };
    c.pmove(inc);
    // A block that would emit nothing is skipped by jumping straight to its successor.
    let empty: Vec<Option<B>> = f.blocks.iter().map(|b| match &b.term { Term::Jmp(t, a) if b.ins.iter().all(|v| c.fold[*v as usize]) && f.blocks[*t].params.iter().zip(a).all(|(p, v)| c.loc[*p as usize] == c.l(*v)) => Some(*t), _ => None }).collect();
    let target = |mut b: B| { let mut n = 0; while let Some(t) = empty[b] { b = t; n += 1; if n > 100 { break; } } b };
    let real: Vec<B> = order.iter().copied().filter(|b| empty[*b].is_none() || target(*b) == *b || *b == order[0]).collect();
    for (k, &b) in real.iter().enumerate() {
        let next = real.get(k + 1).copied();
        c.a.bind(c.bl[b]);
        for &v in &f.blocks[b].ins { c.ins(v); }
        match &f.blocks[b].term {
            Term::Jmp(t, a) => {
                let m = f.blocks[*t].params.iter().zip(a).map(|(p, v)| (c.loc[*p as usize], c.l(*v))).collect(); c.pmove(m);
                let t = target(*t); if next != Some(t) { c.a.jmp(c.bl[t]); }
            }
            Term::Br(x, t, _, e, _) => {
                let k = c.cond(*x); let (t, e) = (target(*t), target(*e));
                if next == Some(t) { c.a.jcc(k ^ 1, c.bl[e]); } else { c.a.jcc(k, c.bl[t]); if next != Some(e) { c.a.jmp(c.bl[e]); } }
            }
            Term::Ret(v) => { if let Some(v) = v { let s = c.l(*v); let x = isx(f.ty[*v as usize]); c.mv(if x { L::X(X15) } else { L::R(RAX) }, s); } c.epilogue(); }
            _ => c.a.b(&[0x0F, 0x0B]),
        }
    }
    Ok(())
}

/// Compiles the module into an executable image. `msgs` holds the text for each trap id.
pub fn module(fns: &[Func], main: usize, msgs: &[String], strs: &[Vec<u8>], stress: u64) -> Result<Vec<u8>, String> {
    let mut a = Asm::default();
    let fl: Vec<usize> = fns.iter().map(|_| a.label()).collect();
    let rt = RtL { clock: a.label(), alloc: a.label() };
    let (trap_common, arena_ok) = (a.label(), a.label());
    let uses_alloc = fns.iter().any(|f| f.blocks.iter().flat_map(|b| &b.ins).any(|v| matches!(f.ops[*v as usize], Op::Rt(Rt::Alloc, ..))));
    let mut traps = vec![];
    // _start
    if uses_alloc {
        // mmap(0, 64 GiB, RW, PRIVATE|ANON|NORESERVE): address space only, pages appear on first use.
        a.mov_imm(7, 0); a.mov_imm(6, 1 << 36); a.mov_imm(RDX, 3); a.mov_imm(10, 0x4022); a.mov_imm(8, -1); a.mov_imm(9, 0); a.mov_imm(RAX, 9); a.b(&[0x0F, 0x05]);
        a.rm(&[0x85], RAX, M::Reg(RAX)); a.jcc(9, arena_ok);
        a.mov_imm(RAX, 0); a.mov_imm(6, 0);
        a.bind(arena_ok);
        a.rm(&[0x89], RAX, M::Abs(ARENA_CUR)); a.rm(&[0x89], RAX, M::Abs(ARENA_HIGH)); a.rm(&[0x03], RAX, M::Reg(6)); a.rm(&[0x89], RAX, M::Abs(ARENA_END));
    }
    a.b(&[0xE8]); a.rel(fl[main]);
    a.rm(&[0x8B], 7, M::Reg(RAX)); a.mov_imm(RAX, 60); a.b(&[0x0F, 0x05]);
    // clock() -> rax: CLOCK_MONOTONIC in ns
    a.bind(rt.clock);
    a.mov_imm(7, 1); a.rm(&[0x8D], 6, M::B(RSP, None, -24)); a.mov_imm(RAX, 228); a.b(&[0x0F, 0x05]);
    a.op(&[], true, &[0x69], RAX, M::B(RSP, None, -24), false, 4); a.i32(1_000_000_000); a.rm(&[0x03], RAX, M::B(RSP, None, -16)); a.b(&[0xC3]);
    // alloc(rdi = bytes) -> rax: 32-byte aligned, zeroed; 0 when exhausted
    let (oom, zero, fin) = (a.label(), a.label(), a.label());
    a.bind(rt.alloc);
    a.rm(&[0x8B], RAX, M::Abs(ARENA_CUR)); a.rm(&[0x83], 0, M::Reg(RAX)); a.b(&[31]); a.rm(&[0x83], 4, M::Reg(RAX)); a.b(&[0xE0]);
    a.rm(&[0x8D], RDX, M::B(RAX, Some((7, 1)), 0)); a.rm(&[0x3B], RDX, M::Abs(ARENA_END)); a.jcc(7, oom);
    a.rm(&[0x89], RDX, M::Abs(ARENA_CUR));
    // Only memory below the high-water mark can be dirty.
    a.rm(&[0x8B], 8, M::Abs(ARENA_HIGH)); a.rm(&[0x3B], RDX, M::Reg(8)); a.jcc(6, zero); a.rm(&[0x89], RDX, M::Abs(ARENA_HIGH)); a.rm(&[0x8B], RDX, M::Reg(8));
    a.bind(zero);
    a.rm(&[0x8B], 1, M::Reg(RDX)); a.rm(&[0x2B], 1, M::Reg(RAX)); a.jcc(6, fin);
    a.rm(&[0x8B], 7, M::Reg(RAX)); a.rm(&[0x8B], 8, M::Reg(RAX)); a.mov_imm(RAX, 0); a.b(&[0xF3, 0xAA]); a.rm(&[0x8B], RAX, M::Reg(8));
    a.bind(fin); a.b(&[0xC3]);
    a.bind(oom); a.mov_imm(RAX, 0); a.b(&[0xC3]);

    for (i, f) in fns.iter().enumerate() { if !matches!(f.blocks[0].term, Term::Dead) { func(f, i, &fl, &mut a, &mut traps, &rt, if stress == 0 { 0 } else { stress.wrapping_mul(1009).wrapping_add(i as u64).max(1) })?; } }

    // Traps: write the message to stderr, exit with status 101.
    let mut all = strs.to_vec();
    for (l, id) in &traps { a.bind(*l); let m = &msgs[*id as usize]; a.mov_imm(RDX, m.len() as i64); a.b(&[0x48, 0xBE]); a.str_fix.push((a.code.len(), all.len())); a.b(&[0; 8]); all.push(m.clone().into_bytes()); a.jmp(trap_common); }
    a.bind(trap_common); a.mov_imm(7, 2); a.mov_imm(RAX, 1); a.b(&[0x0F, 0x05]); a.mov_imm(7, 101); a.mov_imm(RAX, 60); a.b(&[0x0F, 0x05]);

    a.close_gaps();
    for (at, l) in &a.fix { let r = a.labels[*l].unwrap().0 as i64 - (*at as i64 + 4); a.code[*at..*at + 4].copy_from_slice(&(r as i32).to_le_bytes()); }
    while a.code.len() % 16 != 0 { a.code.push(0xCC); }
    let pool = a.code.len();
    for v in a.pool.clone() { a.code.extend(v.to_le_bytes()); }
    if a.wide { a.code.extend([0; 8]); }
    // The stored value is the (negative) number of immediate bytes after the displacement.
    for (at, i) in &a.pool_fix { let t = i32::from_le_bytes(a.code[*at..*at + 4].try_into().unwrap()); let r = (pool + i * 8) as i64 - (*at as i64 + 4) + t as i64; a.code[*at..*at + 4].copy_from_slice(&(r as i32).to_le_bytes()); }
    let mut off = vec![];
    for s in &all { off.push(a.code.len()); a.code.extend(s); }
    for (at, i) in &a.str_fix { let v = crate::elf::BASE + crate::elf::HDR + off[*i] as u64; a.code[*at..*at + 8].copy_from_slice(&v.to_le_bytes()); }
    Ok(a.code)
}

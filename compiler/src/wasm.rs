//! WebAssembly back end: the same optimised SSA as `x64.rs`, written as a module with SIMD.
//!
//! - A value of 32 bytes becomes two of 16, so both targets run the same vector loops in the same order
//!   and a float sum with `+~` gives the same digits.
//! - Control flow is rebuilt from the dominator tree (Ramsey, "Beyond Relooper", 2022). The graph must be
//!   reducible; if it is not, nothing is written.
//! - The module asks its host for four functions of WASI preview 1 at most.
//!
//! The engine validates the types of every module, but not that it computes what the SSA says: that
//! rests on the tests. Design: notes/design/webassembly.md
use crate::ir::*;
use crate::opt::{dominates, idoms, loops, rpo};
use std::collections::HashMap;

/// How 32 bits hold a whole value: extending them with the sign gives it, or with zeros. Both, if it is
/// below 2^31 and not negative. Neither: it needs 64 bits.
const S: u8 = 1;
const Z: u8 = 2;
fn type_bits(p: P) -> u8 { match p { P::I8 | P::I16 | P::I32 => S, P::U8 | P::U16 | P::Bool => S | Z, P::U32 | P::Ptr => Z, _ => 0 } }
fn const_bits(c: i64) -> u8 { (if i32::try_from(c).is_ok() { S } else { 0 }) | (if u32::try_from(c).is_ok() { Z } else { 0 }) }

const I32: u8 = 0x7F; const I64: u8 = 0x7E; const F32: u8 = 0x7D; const F64: u8 = 0x7C; const V128: u8 = 0x7B;
fn type_of(p: P) -> u8 { match p { P::F32 => F32, P::F64 => F64, _ if type_bits(p) != 0 => I32, _ => I64 } }

// Instructions used by name. The rest is in tables where it is used.
const UNREACHABLE: u8 = 0x00; const BLOCK: u8 = 0x02; const LOOP: u8 = 0x03; const IF: u8 = 0x04; const ELSE: u8 = 0x05; const END: u8 = 0x0B;
const BR: u8 = 0x0C; const BR_IF: u8 = 0x0D; const RETURN: u8 = 0x0F; const CALL: u8 = 0x10; const DROP: u8 = 0x1A; const SELECT: u8 = 0x1B;
const GET: u8 = 0x20; const SET: u8 = 0x21; const TEE: u8 = 0x22; const GLOBAL_GET: u8 = 0x23; const GLOBAL_SET: u8 = 0x24;
const WRAP: u8 = 0xA7; const EXTEND_S: u8 = 0xAC; const EXTEND_U: u8 = 0xAD; const VOID: u8 = 0x40;
const AND64: u8 = 0x83; const SHR_U64: u8 = 0x88; const ADD64: u8 = 0x7C; const SUB64: u8 = 0x7D; const MUL64: u8 = 0x7E; const EQZ32: u8 = 0x45; const EQZ64: u8 = 0x50;

#[derive(Default, Clone)]
struct Code(Vec<u8>);
impl Code {
    fn b(&mut self, x: &[u8]) { self.0.extend_from_slice(x); }
    fn u(&mut self, mut x: u64) { loop { let b = (x & 127) as u8; x >>= 7; if x == 0 { self.0.push(b); return; } self.0.push(b | 128); } }
    fn s(&mut self, mut x: i64) { loop { let b = (x & 127) as u8; x >>= 7; if (x == 0 && b & 64 == 0) || (x == -1 && b & 64 != 0) { self.0.push(b); return; } self.0.push(b | 128); } }
    fn op(&mut self, o: u8, x: u64) { self.0.push(o); self.u(x); }
    fn i32(&mut self, c: i32) { self.0.push(0x41); self.s(c as i64); }
    fn i64(&mut self, c: i64) { self.0.push(0x42); self.s(c); }
    fn simd(&mut self, o: u32) { self.0.push(0xFD); self.u(o as u64); }
    fn shuffle(&mut self, lanes: [u8; 16]) { self.simd(13); self.b(&lanes); }
    /// Alignment (as a power of two, a hint) and offset.
    fn mem(&mut self, align: u32, offset: u64) { self.u(align as u64); self.u(offset); }
    fn bytes(&mut self, x: &[u8]) { self.u(x.len() as u64); self.b(x); }
}

/// Memory: two words for system calls at 0 and 4, a result at 8, then from here the texts and the arena.
const TEXTS: usize = 1024;
/// An engine adds a constant to an address for free, but without wrapping: if the rest of the address were
/// negative, the access would fail. An element is inside its array and no array begins before `TEXTS`, so
/// the rest is not negative if the constant is at most this.
const REACH: i64 = TEXTS as i64;
/// Addresses stay below this, so the end of the last array still fits 32 bits.
const LIMIT: i64 = 65535 * 65536;
const CUR: u64 = 0; const HIGH: u64 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Need { Exit, Write, Read, Clock, // from the host
    Trap, WriteCall, ReadCall, ClockCall, Alloc, MulS, MulU }

struct Module<'a> { types: Vec<(Vec<u8>, Vec<u8>)>, index: HashMap<Need, u64>, fns: &'a [Func], fn_index: Vec<u64>, texts: Vec<u8>, strs: &'a [Vec<u8>], msgs: &'a [String], at: HashMap<(bool, usize), usize> }
impl Module<'_> {
    fn ty(&mut self, params: Vec<u8>, results: Vec<u8>) -> u64 {
        let t = (params, results);
        (match self.types.iter().position(|x| *x == t) { Some(i) => i, None => { self.types.push(t); self.types.len() - 1 } }) as u64
    }
    /// Address and length of a text of the program, or of the message of a trap.
    fn text(&mut self, trap: bool, i: usize) -> (i32, i32) {
        let t: &[u8] = if trap { self.msgs[i].as_bytes() } else { &self.strs[i] };
        let at = *self.at.entry((trap, i)).or_insert_with(|| { self.texts.extend(t); TEXTS + self.texts.len() - t.len() });
        (at as i32, t.len() as i32)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Label { Loop(B), Block(B), If }

struct Fn<'a, 'b> {
    f: &'a Func, m: &'a mut Module<'b>, c: Code,
    /// For integers, how 32 bits hold the value.
    bits: Vec<u8>,
    /// Computed where it is used.
    inline: Vec<bool>,
    /// The local of a value, or the two of a vector.
    home: Vec<(u32, u32)>,
    spare: u32,
    labels: Vec<Label>, inside: Vec<Vec<B>>, outside: Vec<Vec<B>>, header: Vec<bool>,
}

fn is_vec(f: &Func, v: V) -> bool { f.lanes[v as usize] > 1 }

/// For every integer, how 32 bits hold it. Starts from the best and takes back what some input denies.
fn bits_of(f: &Func, order: &[B]) -> Vec<u8> {
    let mut m = vec![S | Z; f.ops.len()];
    for &p in &f.params { m[p as usize] = type_bits(f.ty[p as usize]); }
    loop {
        let mut changed = false;
        for &b in order {
            for &v in &f.blocks[b].ins {
                let t = f.ty[v as usize]; let of = |x: V| m[x as usize];
                let r = match &f.ops[v as usize] {
                    Op::CI(c) => const_bits(*c),
                    Op::Load(..) | Op::VFold(..) => type_bits(t),
                    Op::Call(..) => type_bits(t),
                    Op::Un(UO::Wrap, a) => if t.size() == 8 { of(*a) } else { type_bits(t) },
                    Op::Bin(o, a, b) => { let (x, y) = (of(*a), of(*b)); match o {
                        BO::Add32 | BO::Sub32 | BO::Mul32 | BO::Shl32 | BO::Ror32 => Z,
                        // Zeros above bit 31 in one operand are zeros in the result.
                        BO::And => if x == S | Z || y == S | Z { S | Z } else { (x | y) & Z | x & y & S },
                        BO::AndN => if y == S | Z { S | Z } else { y & Z | x & y & S },
                        BO::Or | BO::Xor => x & y,
                        BO::Shr | BO::Sar => match f.ops[*b as usize] {
                            Op::CI(k) if (0..32).contains(&k) => if x & Z != 0 { if k > 0 { S | Z } else { x } } else if *o == BO::Sar { x & S } else { 0 },
                            _ => 0 },
                        // Of numbers below 2^32.
                        BO::DivU | BO::RemU => x & y & Z,
                        _ => 0,
                    } }
                    Op::Sel(_, a, b) => of(*a) & of(*b),
                    Op::Cmp(..) | Op::FCmp(..) | Op::VAny(_) => S | Z,
                    Op::Str(_) | Op::PtrAdd(..) | Op::Rt(Rt::Alloc | Rt::Mark, ..) => Z,
                    _ => 0,
                };
                if m[v as usize] & r != m[v as usize] { m[v as usize] &= r; changed = true; }
            }
            for (s, a) in f.blocks[b].term.succ() { for (&p, &x) in f.blocks[s].params.iter().zip(a) { let r = m[p as usize] & m[x as usize]; if r != m[p as usize] { m[p as usize] = r; changed = true; } } }
        }
        if !changed { return m; }
    }
}

/// `x + c` as an index: x and c, if the constant may become an offset for elements of `size` bytes.
fn offset(f: &Func, i: V, size: i64) -> Option<(V, i64)> {
    let Op::Bin(BO::Add, x, k) = f.ops[i as usize] else { return None };
    if let Op::CI(c) = f.ops[k as usize] { if (1..=REACH / size).contains(&c) && !matches!(f.ops[x as usize], Op::CI(_)) { return Some((x, c)); } }
    None
}

/// Values that are computed where their only use is, and need no local. A load moves only if nothing
/// between can write memory.
fn inlined(f: &Func, order: &[B]) -> Vec<bool> {
    let n = f.ops.len();
    let (mut uses, mut user, mut twice) = (vec![0u32; n], vec![(usize::MAX, 0usize, 0 as V); n], vec![false; n]);
    for &b in order {
        let ins = &f.blocks[b].ins;
        for (k, &v) in ins.iter().enumerate() {
            let o = &f.ops[v as usize];
            for u in o.uses() { uses[u as usize] += 1; user[u as usize] = (b, k, v); }
            // Operands that the code below reads more than once.
            match o {
                Op::Bin(BO::FMin | BO::FMax, a, b) | Op::OvBin(_, a, b, _) | Op::VBin(BO::Sad | BO::HiU | BO::HiS | BO::MulLoS | BO::MulLoU, a, b) | Op::VLoad(a, b) | Op::VStore(_, a, b, _) => { twice[*a as usize] = true; twice[*b as usize] = true; }
                Op::VWide(_, _, a) => twice[*a as usize] = true,
                _ => {}
            }
        }
        for u in f.blocks[b].term.uses() { uses[u as usize] += 1; user[u as usize] = (b, ins.len(), V::MAX); }
    }
    // `x + c` that is only an index needs no code: the constant goes into each access, and x gets a local.
    let mut index = vec![0u32; n];
    for &b in order { for &v in &f.blocks[b].ins {
        let (i, size) = match f.ops[v as usize] { Op::Load(_, i) | Op::VLoad(_, i) => (i, f.ty[v as usize].size()), Op::Store(p, _, i, _) | Op::VStore(p, _, i, _) => (i, p.size()), _ => continue };
        if offset(f, i, size).is_some() { index[i as usize] += 1; }
    } }
    let mut inline = vec![false; n];
    for &b in order { for &v in &f.blocks[b].ins { if index[v as usize] > 0 && index[v as usize] == uses[v as usize] {
        inline[v as usize] = true; if let Some((x, _)) = offset(f, v, 1) { twice[x as usize] = true; }
    } } }
    for &b in order {
        let ins = &f.blocks[b].ins;
        let mut writes = vec![0u32; ins.len() + 1];
        for (k, &v) in ins.iter().enumerate() { writes[k + 1] = writes[k] + matches!(f.ops[v as usize], Op::Store(..) | Op::VStore(..) | Op::Call(..) | Op::Rt(..)) as u32; }
        // Where each instruction is really computed.
        let mut place: Vec<usize> = (0..=ins.len()).collect();
        for (k, &v) in ins.iter().enumerate().rev() {
            let i = v as usize; let o = &f.ops[i];
            if inline[i] || uses[i] != 1 || user[i].0 != b || twice[i] || matches!(o, Op::VSplat(_)) { continue; }
            let at = place[user[i].1];
            if o.pure() || (matches!(o, Op::Load(..) | Op::VLoad(..)) && writes[k + 1] == writes[at]) { inline[i] = true; place[k] = at; }
        }
    }
    // Constants cost nothing to repeat.
    for &b in order { for &v in &f.blocks[b].ins { if matches!(f.ops[v as usize], Op::CI(_) | Op::CF(_)) { inline[v as usize] = true; } } }
    inline
}

impl Fn<'_, '_> {
    fn ty(&self, v: V) -> P { self.f.ty[v as usize] }
    fn lane(&self, v: V) -> i64 { 32 / self.f.lanes[v as usize] as i64 }
    fn konst(&self, v: V) -> Option<i64> { if let Op::CI(c) = self.f.ops[v as usize] { Some(c) } else { None } }
    fn local_type(&self, v: V) -> u8 { let t = self.ty(v); if is_vec(self.f, v) { V128 } else if t.float() { type_of(t) } else if self.bits[v as usize] != 0 { I32 } else { I64 } }

    // ---- reading values -----------------------------------------------------
    /// The value as its local holds it: 32 bits if they are enough.
    fn plain(&mut self, v: V) { if self.inline[v as usize] { self.compute(v) } else { let l = self.home[v as usize].0; self.c.op(GET, l as u64) } }
    /// The low 32 bits.
    fn low(&mut self, v: V) {
        if let Some(c) = self.konst(v) { return self.c.i32(c as i32); }
        if self.bits[v as usize] != 0 { return self.plain(v); }
        // The low half of these needs only the low halves of their operands.
        if self.inline[v as usize] { match self.f.ops[v as usize] {
            Op::Bin(o @ (BO::Add | BO::Sub | BO::Mul | BO::And | BO::Or | BO::Xor), a, b) => { self.low(a); self.low(b); return self.c.b(&[match o { BO::Add => 0x6A, BO::Sub => 0x6B, BO::Mul => 0x6C, BO::And => 0x71, BO::Or => 0x72, _ => 0x73 }]); }
            Op::Bin(BO::Shl, a, k) if self.konst(k).is_some_and(|k| (0..32).contains(&k)) => { self.low(a); self.low(k); return self.c.b(&[0x74]); }
            Op::Un(UO::Wrap, a) => return self.low(a), // to 64 bits, or `bits` would not be 0
            _ => {}
        } }
        self.plain(v); self.c.b(&[WRAP]);
    }
    /// All 64 bits.
    fn full(&mut self, v: V) {
        if let Some(c) = self.konst(v) { return self.c.i64(c); }
        self.plain(v);
        match self.bits[v as usize] { 0 => {} b if b & Z != 0 => self.c.b(&[EXTEND_U]), _ => self.c.b(&[EXTEND_S]) }
    }
    /// As the type `p` is passed to a function.
    fn passed(&mut self, v: V, p: P) { if p.float() { self.plain(v) } else if type_bits(p) != 0 { self.low(v) } else { self.full(v) } }
    /// Half of a vector: false for the low 16 bytes.
    fn half(&mut self, v: V, high: bool) {
        if self.inline[v as usize] { return self.compute_half(v, high); }
        let h = self.home[v as usize]; self.c.op(GET, if high { h.1 } else { h.0 } as u64);
    }

    // ---- computing values ---------------------------------------------------
    /// Pushes a scalar: an integer in 32 bits if `bits` says so, else in 64.
    fn compute(&mut self, v: V) {
        let (t, b) = (self.ty(v), self.bits[v as usize]);
        match self.f.ops[v as usize].clone() {
            Op::CI(c) => if b != 0 { self.c.i32(c as i32) } else { self.c.i64(c) },
            Op::CF(x) => if t == P::F32 { self.c.b(&[0x43]); self.c.b(&(x as u32).to_le_bytes()) } else { self.c.b(&[0x44]); self.c.b(&x.to_le_bytes()) },
            Op::Bin(o, x, y) if t.float() => match o {
                // The second operand if either is a NaN or both are zeros: not what f32.min does.
                BO::FMin | BO::FMax => { self.plain(x); self.plain(y); self.plain(x); self.plain(y); self.c.b(&[match (o, t) { (BO::FMin, P::F32) => 0x5D, (BO::FMin, _) => 0x63, (_, P::F32) => 0x5E, _ => 0x64 }, SELECT]); }
                _ => { self.plain(x); self.plain(y); let k = match o { BO::FAdd | BO::FAddR => 0, BO::FSub => 1, BO::FMul | BO::FMulR => 2, BO::FDiv => 3, _ => unreachable!("{o:?} on floats") }; self.c.b(&[if t == P::F32 { 0x92 } else { 0xA0 } + k]); }
            },
            Op::Bin(o, x, y) if b != 0 => {
                if o == BO::AndN { self.low(y); self.low(x); self.c.i32(-1); return self.c.b(&[0x73, 0x71]); }
                self.low(x); self.low(y);
                self.c.b(&[match o { BO::Add32 => 0x6A, BO::Sub32 => 0x6B, BO::Mul32 => 0x6C, BO::DivU => 0x6E, BO::RemU => 0x70, BO::And => 0x71, BO::Or => 0x72, BO::Xor => 0x73, BO::Shl32 => 0x74,
                    BO::Shr => 0x76, BO::Sar => if self.bits[x as usize] & Z != 0 { 0x76 } else { 0x75 }, BO::Ror32 => 0x78, _ => unreachable!("{o:?} in 32 bits") }]);
            }
            Op::Bin(o, x, y) => {
                if o == BO::AndN { self.full(y); self.full(x); self.c.i64(-1); return self.c.b(&[0x85, AND64]); }
                self.full(x); self.full(y);
                self.c.b(&[match o { BO::Add => ADD64, BO::Sub => SUB64, BO::Mul => MUL64, BO::DivS => 0x7F, BO::DivU => 0x80, BO::RemS => 0x81, BO::RemU => 0x82, BO::And => AND64, BO::Or => 0x84, BO::Xor => 0x85, BO::Shl => 0x86, BO::Sar => 0x87, BO::Shr => SHR_U64, _ => unreachable!("{o:?} in 64 bits") }]);
            }
            Op::Un(o, x) => { let s = self.ty(x); match o {
                UO::Wrap if t.size() == 8 => if b != 0 { self.low(x) } else { self.full(x) },
                UO::Wrap => { self.low(x); self.extend(t); }
                UO::Sqrt => { self.plain(x); self.c.b(&[if t == P::F32 { 0x91 } else { 0x9F }]); }
                UO::FToF => { self.plain(x); if s != t { self.c.b(&[if t == P::F32 { 0xB6 } else { 0xBB }]); } }
                UO::IToF | UO::UToF => {
                    let base = if t == P::F32 { 0xB2 } else { 0xB7 }; let w = self.bits[x as usize];
                    // An unsigned conversion reads a value held with its sign as a number near 2^64.
                    if w & Z != 0 || (w != 0 && o == UO::IToF) { self.low(x); self.c.b(&[base + (w & S == 0) as u8]); } else { self.full(x); self.c.b(&[base + 2 + (o == UO::UToF) as u8]); }
                }
                UO::FToI => { self.plain(x); self.c.b(&[0xFC]); self.c.u(if s == P::F32 { 4 } else { 6 }); }
                UO::FToBits => { self.plain(x); self.c.b(&[0xBD]); }
                UO::BitsToF => { self.full(x); self.c.b(&[0xBF]); }
            } }
            Op::Cmp(c, x, y) => {
                let both = self.bits[x as usize] & self.bits[y as usize];
                if both != 0 { self.low(x); self.low(y); } else { self.full(x); self.full(y); }
                // In 32 bits, values held with their sign compare as 64-bit unsigned ones do, too.
                let signed = match c { CC::Lt | CC::Le | CC::Gt | CC::Ge => both == 0 || both & S != 0, _ => false };
                let k = match c { CC::Eq => 1, CC::Ne => 2, CC::Lt | CC::B => 3, CC::Gt | CC::A => 5, CC::Le | CC::Be => 7, CC::Ge | CC::Ae => 9 };
                self.c.b(&[if both != 0 { 0x45 } else { 0x50 } + k + (k > 2 && !signed) as u8]);
            }
            Op::FCmp(c, x, y) => { self.plain(x); self.plain(y); self.c.b(&[if self.ty(x) == P::F32 { 0x5B } else { 0x61 } + float_cc(c)]); }
            Op::Sel(c, x, y) => { for z in [x, y] { if t.float() { self.plain(z) } else if b != 0 { self.low(z) } else { self.full(z) } } self.low(c); self.c.b(&[SELECT]); }
            Op::Load(base, i) => {
                let at = self.address(base, i, t.size());
                let (o, a) = match t { P::I8 => (0x2C, 0), P::U8 | P::Bool => (0x2D, 0), P::I16 => (0x2E, 1), P::U16 => (0x2F, 1), P::I32 | P::U32 => (0x28, 2), P::F32 => (0x2A, 2), P::F64 => (0x2B, 3), _ => (0x29, 3) };
                self.c.b(&[o]); self.c.mem(a, at);
            }
            Op::PtrAdd(base, i, s) => { self.low(base); match self.konst(i) { Some(c) => self.c.i32(c.wrapping_mul(s) as i32), None => { self.low(i); self.scale(s); } } self.c.b(&[0x6A]); }
            Op::Str(i) => { let a = self.m.text(false, i).0; self.c.i32(a); }
            Op::VAny(x) => { self.half(x, false); self.half(x, true); self.c.simd(80); self.c.simd(83); }
            Op::VLane(k, x) => { self.half(x, k >= 2); self.c.simd(29); self.c.b(&[k % 2]); }
            Op::VFold(o, x) => {
                let w = self.lane(x); let tmp = self.spare as u64;
                self.half(x, false); self.half(x, true); self.lanewise(o, w);
                let mut h = 8;
                while h >= w {
                    // The upper lanes onto the lower, in the order of `x64.rs`.
                    self.c.op(TEE, tmp); self.c.op(GET, tmp); self.c.op(GET, tmp);
                    self.c.shuffle(std::array::from_fn(|i| ((i as i64 + h) % 16) as u8));
                    self.lanewise(o, w); h /= 2;
                }
                let lane = match (t, w) { (P::F32, _) => 31, (P::F64, _) => 33, (_, 8) => 29, (_, 4) => 27, (_, 2) => 25, _ => 22 };
                self.c.simd(lane); self.c.b(&[0]);
                if !t.float() { match (w == 8, b != 0) { (true, true) => { self.c.b(&[WRAP]); self.extend(t); } (false, true) => self.extend(t), (false, false) => self.c.b(&[EXTEND_U]), _ => {} } }
            }
            o => unreachable!("{o:?} as a scalar"),
        }
    }
    /// 32 bits on the stack become a value of type `t`.
    fn extend(&mut self, t: P) { match t { P::I8 => self.c.b(&[0xC0]), P::I16 => self.c.b(&[0xC1]), P::U8 | P::Bool => { self.c.i32(255); self.c.b(&[0x71]) } P::U16 => { self.c.i32(65535); self.c.b(&[0x71]) } _ => {} } }
    fn scale(&mut self, size: i64) { if size > 1 { self.c.i32(size.trailing_zeros() as i32); self.c.b(&[0x74]); } }
    /// Pushes the address of `base[i]` and returns what is left to add, which is never negative.
    fn address(&mut self, base: V, i: V, size: i64) -> u64 {
        self.low(base);
        if let Some(c) = self.konst(i) { let d = c.wrapping_mul(size); if (0..1 << 31).contains(&d) { return d as u64; } }
        // Where the sum was not folded for all its uses, x may have no local.
        let (i, c) = match offset(self.f, i, size) { Some((x, c)) if !self.inline[x as usize] => (x, c), _ => (i, 0) };
        self.low(i); self.scale(size); self.c.b(&[0x6A]);
        (c * size) as u64
    }

    /// Pushes half of a vector.
    fn compute_half(&mut self, v: V, high: bool) {
        let (t, w) = (self.ty(v), self.lane(v));
        match self.f.ops[v as usize].clone() {
            Op::VLoad(base, i) => {
                let at = self.address(base, i, t.size()) + if high { 16 / (w / t.size()) as u64 } else { 0 };
                let sg = t.signed(); let u = !sg as u32;
                match (t.size(), w) {
                    (a, b) if a == b => { self.c.simd(0); self.c.mem(0, at); }
                    (1, 2) => { self.c.simd(1 + u); self.c.mem(0, at); }
                    (2, 4) => { self.c.simd(3 + u); self.c.mem(0, at); }
                    (4, 8) => { self.c.simd(5 + u); self.c.mem(0, at); }
                    // 32 bits, then twice as wide, twice.
                    (1, 4) => { self.c.simd(92); self.c.mem(0, at); self.widen(2, sg); self.widen(4, sg); }
                    (2, 8) => { self.c.simd(92); self.c.mem(0, at); self.widen(4, sg); self.widen(8, sg); }
                    (1, 8) => { self.c.simd(8); self.c.mem(0, at); self.widen(2, sg); self.widen(4, sg); self.widen(8, sg); }
                    x => unreachable!("vector load {x:?}"),
                }
            }
            Op::VSplat(x) => {
                if t.float() { self.plain(x) } else if w == 8 { self.full(x) } else { self.low(x) }
                self.c.simd(if t.float() { if w == 4 { 19 } else { 20 } } else { match w { 1 => 15, 2 => 16, 4 => 17, _ => 18 } });
            }
            Op::VBin(o, a, b) => match o {
                // The high halves of 16-bit products.
                BO::HiU | BO::HiS => {
                    let u = if o == BO::HiU { 2 } else { 0 };
                    for k in [0, 1] { self.half(a, high); self.half(b, high); self.c.simd(188 + u + k); }
                    self.c.shuffle(std::array::from_fn(|i| (i / 2 * 4 + 2 + i % 2) as u8));
                }
                // Each group of eight bytes: the sum of the differences.
                BO::Sad => {
                    let zero = matches!(self.f.ops[b as usize], Op::VSplat(x) if self.konst(x) == Some(0));
                    self.half(a, high);
                    if !zero { self.half(b, high); self.c.simd(115); self.half(b, high); self.half(a, high); self.c.simd(115); self.c.simd(80); }
                    self.c.simd(125); self.c.simd(127);
                    let tmp = self.spare as u64; self.c.op(TEE, tmp); self.c.i32(32); self.c.simd(205); self.c.op(GET, tmp); self.c.simd(174);
                    self.c.i64(0xFFFF_FFFF); self.c.simd(18); self.c.simd(78);
                }
                BO::MulLoS | BO::MulLoU => {
                    for x in [a, b] { self.half(x, high); self.half(x, high); self.c.shuffle([0, 1, 2, 3, 8, 9, 10, 11, 0, 1, 2, 3, 8, 9, 10, 11]); }
                    self.c.simd(if o == BO::MulLoS { 220 } else { 222 });
                }
                // a < b ? a : b, which is `pmin` with its operands the other way round. Also `!a & b`.
                BO::FMin | BO::FMax | BO::AndN => { self.half(b, high); self.half(a, high); self.c.simd(match (o, w) { (BO::AndN, _) => 79, (BO::FMin, 4) => 234, (BO::FMax, 4) => 235, (BO::FMin, _) => 246, _ => 247 }); }
                _ => { self.half(a, high); self.half(b, high); self.lanewise(o, w); }
            },
            Op::VWide(up, signed, a) => { self.half(a, up); self.c.simd(match w { 2 => 135, 4 => 167, _ => 199 } + high as u32 + if signed { 0 } else { 2 }); }
            Op::VShift(o, a, k) => { self.half(a, high); self.shift(o, w, k); }
            Op::VUn(UO::Sqrt, a) => { self.half(a, high); self.c.simd(if w == 4 { 227 } else { 239 }); }
            Op::VUn(_, a) => {
                // Truncate to the element type inside a wider lane.
                self.half(a, high); let k = ((w - t.size()) * 8) as u8;
                if k > 0 { self.shift(BO::Shl, w, k); self.shift(if t.signed() { BO::Sar } else { BO::Shr }, w, k); }
            }
            Op::VCmp(c, a, b) => {
                self.half(a, high); self.half(b, high);
                let w = self.lane(a);
                self.c.simd(if self.ty(a).float() { float_cc(c) as u32 + if w == 4 { 65 } else { 71 } } else { match (c, w) { (CC::Eq, 1) => 35, (CC::Gt, 1) => 39, (CC::Eq, 2) => 45, (CC::Gt, 2) => 49, (CC::Eq, 4) => 55, (CC::Gt, 4) => 59, (CC::Eq, _) => 214, (CC::Gt, _) => 217, _ => unreachable!("vector comparison {c:?}") } });
            }
            Op::VSel(k, x, y) => { self.half(x, high); self.half(y, high); self.half(k, high); self.c.simd(82); }
            o => unreachable!("{o:?} as a vector"),
        }
    }
    /// The low lanes of the vector on the stack, each extended to `w` bytes.
    fn widen(&mut self, w: i64, signed: bool) { self.c.simd(match w { 2 => 135, 4 => 167, _ => 199 } + if signed { 0 } else { 2 }); }
    /// The vectoriser counts on x86: an amount that reaches the width of the lane leaves zeros, or copies of
    /// the sign. Here only the amount modulo the width would count.
    fn shift(&mut self, o: BO, w: i64, k: u8) {
        let wide = k as i64 >= w * 8;
        if wide && o != BO::Sar { self.c.b(&[DROP]); self.c.simd(12); return self.c.b(&[0; 16]); }
        let k = if wide { w as u8 * 8 - 1 } else { k };
        self.c.i32(k as i32); self.c.simd(match w { 2 => 139, 4 => 171, 8 => 203, _ => unreachable!("shift of bytes") } + match o { BO::Shl => 0, BO::Sar => 1, _ => 2 });
    }
    /// An operation between two vectors on the stack, lane by lane.
    fn lanewise(&mut self, o: BO, w: i64) {
        let by = |x: [u32; 4]| x[w.trailing_zeros() as usize];
        let k = match o {
            BO::FAdd | BO::FAddR => by([0, 0, 228, 240]), BO::FSub => by([0, 0, 229, 241]), BO::FMul | BO::FMulR => by([0, 0, 230, 242]), BO::FDiv => by([0, 0, 231, 243]),
            BO::And => 78, BO::Or => 80, BO::Xor => 81,
            BO::Add => by([110, 142, 174, 206]), BO::Sub => by([113, 145, 177, 209]), BO::Mul => by([0, 149, 181, 213]),
            BO::MinS => by([118, 150, 182, 0]), BO::MinU => by([119, 151, 183, 0]), BO::MaxS => by([120, 152, 184, 0]), BO::MaxU => by([121, 153, 185, 0]),
            BO::Madd => 186,
            _ => 0,
        };
        assert!(k != 0, "{o:?} on lanes of {w} bytes");
        self.c.simd(k);
    }

    // ---- statements ---------------------------------------------------------
    fn keep(&mut self, v: V) { let h = self.home[v as usize]; self.c.op(SET, h.0 as u64); }
    fn trap_text(&mut self, id: u32) { let (a, n) = self.m.text(true, id as usize); self.c.i32(a); self.c.i32(n); }
    fn need(&self, n: Need) -> u64 { self.m.index[&n] }
    /// Stops the program if the condition on the stack holds.
    fn trap_if(&mut self, id: u32) { self.c.b(&[IF, VOID]); self.trap_text(id); let t = self.need(Need::Trap); self.c.op(CALL, t); self.c.b(&[UNREACHABLE, END]); }
    fn statement(&mut self, v: V) {
        if self.inline[v as usize] { return; }
        let t = self.ty(v);
        match self.f.ops[v as usize].clone() {
            Op::Param | Op::Nop | Op::Here => {}
            Op::Store(p, base, i, x) => {
                let at = self.address(base, i, p.size());
                if p.float() { self.plain(x) } else if p.size() == 8 { self.full(x) } else { self.low(x) }
                let (o, a) = match p { P::F32 => (0x38, 2), P::F64 => (0x39, 3), _ => match p.size() { 1 => (0x3A, 0), 2 => (0x3B, 1), 4 => (0x36, 2), _ => (0x37, 3) } };
                self.c.b(&[o]); self.c.mem(a, at);
            }
            Op::VStore(p, base, i, x) => {
                let w = self.lane(x);
                let at = self.address(base, i, p.size());
                if p.size() == w {
                    // Both halves are computed before either is stored: the second may read what the first overwrites.
                    self.half(x, false); self.address(base, i, p.size()); self.half(x, true);
                    self.c.simd(11); self.c.mem(0, at + 16); self.c.simd(11); self.c.mem(0, at);
                    return;
                }
                // The lanes already hold values that fit the element, so narrowing cannot saturate.
                self.half(x, false); self.half(x, true);
                match (w, p.size()) {
                    (4, 2) => { self.c.simd(134); self.c.simd(11); self.c.mem(0, at); }
                    (2, 1) => { self.c.simd(102); self.c.simd(11); self.c.mem(0, at); }
                    (4, 1) => { let tmp = self.spare as u64; self.c.simd(134); self.c.op(TEE, tmp); self.c.op(GET, tmp); self.c.simd(102); self.c.simd(91); self.c.mem(0, at); self.c.b(&[0]); }
                    x => unreachable!("vector store {x:?}"),
                }
            }
            Op::Check(c, id) => { self.low(c); self.c.b(&[EQZ32]); self.trap_if(id); }
            Op::OvBin(o, a, b, id) => {
                match o {
                    Ov::MulS | Ov::MulU => { self.full(a); self.full(b); self.trap_text(id); let n = self.need(if o == Ov::MulS { Need::MulS } else { Need::MulU }); self.c.op(CALL, n); return self.keep(v); }
                    _ => { self.full(a); self.full(b); self.c.b(&[if matches!(o, Ov::AddS | Ov::AddU) { ADD64 } else { SUB64 }]); self.keep(v); }
                }
                match o {
                    // The sum left the range if its sign differs from that of both operands; the
                    // difference, if the operands differ in sign and it differs from the first.
                    Ov::AddS => { self.plain(v); self.full(a); self.c.b(&[0x85]); self.plain(v); self.full(b); self.c.b(&[0x85, AND64]); self.c.i64(0); self.c.b(&[0x53]); }
                    Ov::SubS => { self.full(a); self.full(b); self.c.b(&[0x85]); self.full(a); self.plain(v); self.c.b(&[0x85, AND64]); self.c.i64(0); self.c.b(&[0x53]); }
                    Ov::AddU => { self.plain(v); self.full(a); self.c.b(&[0x54]); }
                    _ => { self.full(a); self.full(b); self.c.b(&[0x54]); }
                }
                self.trap_if(id);
            }
            Op::Call(g, a) => {
                let d = &self.m.fns[g]; let (ps, ret, n) = (d.params.iter().map(|p| d.ty[*p as usize]).collect::<Vec<_>>(), d.ret, self.m.fn_index[g]);
                for (&x, p) in a.iter().zip(ps) { self.passed(x, p); }
                self.c.op(CALL, n);
                if ret.is_some() { self.keep(v); }
            }
            Op::Rt(r, a, id) => match r {
                Rt::Write | Rt::Read => { self.full(a[0]); self.low(a[1]); self.full(a[2]); let n = self.need(if r == Rt::Write { Need::WriteCall } else { Need::ReadCall }); self.c.op(CALL, n); self.keep(v); }
                Rt::Clock => { let n = self.need(Need::ClockCall); self.c.op(CALL, n); self.keep(v); }
                Rt::Alloc => { self.full(a[0]); self.trap_text(id); let n = self.need(Need::Alloc); self.c.op(CALL, n); self.keep(v); }
                Rt::Mark => { self.c.op(GLOBAL_GET, CUR); self.keep(v); }
                Rt::Reset => { self.low(a[0]); self.c.op(GLOBAL_SET, CUR); }
            },
            _ if is_vec(self.f, v) => {
                let h = self.home[v as usize];
                self.compute_half(v, false); self.c.op(SET, h.0 as u64);
                if h.1 != h.0 { self.compute_half(v, true); self.c.op(SET, h.1 as u64); }
            }
            _ => { let _ = t; self.compute(v); self.keep(v); }
        }
    }

    // ---- control flow -------------------------------------------------------
    /// The code of `b` and of every block that hangs from it.
    fn tree(&mut self, b: B) {
        let (ins, outs) = (std::mem::take(&mut self.inside[b]), std::mem::take(&mut self.outside[b]));
        self.nest(b, &ins, &outs);
    }
    /// Opens a block for each place that is reached by a jump, the last one outermost; its code follows the
    /// end of the block. Those of `outs` are not part of the loop that `b` begins.
    fn nest(&mut self, b: B, ins: &[B], outs: &[B]) {
        let (last, ins, outs) = match (outs.split_last(), ins.split_last()) {
            (Some((l, rest)), _) => (*l, ins, rest),
            (None, _) if self.header[b] && !self.labels.contains(&Label::Loop(b)) => {
                self.c.b(&[LOOP, VOID]); self.labels.push(Label::Loop(b));
                self.nest(b, ins, &[]);
                self.labels.pop(); return self.c.b(&[END]);
            }
            (None, Some((l, rest))) => (*l, rest, outs),
            (None, None) => return self.body(b),
        };
        self.c.b(&[BLOCK, VOID]); self.labels.push(Label::Block(last));
        self.nest(b, ins, outs);
        self.labels.pop(); self.c.b(&[END]);
        self.tree(last);
    }
    fn depth(&self, t: B) -> Option<u64> { self.labels.iter().rev().position(|l| matches!(l, Label::Loop(x) | Label::Block(x) if *x == t)).map(|d| d as u64) }
    /// Passes the arguments, all read before any is written, and goes on at `t`.
    fn go(&mut self, t: B, args: &[V]) {
        let ps = &self.f.blocks[t].params;
        let mut set = vec![];
        for (&p, &x) in ps.iter().zip(args) {
            if p == x { continue; }
            let h = self.home[p as usize];
            if is_vec(self.f, p) { self.half(x, false); self.half(x, true); set.extend([h.0, h.1]); continue; }
            if self.ty(p).float() { self.plain(x) } else if self.bits[p as usize] != 0 { self.low(x) } else { self.full(x) }
            set.push(h.0);
        }
        for l in set.into_iter().rev() { self.c.op(SET, l as u64); }
        match self.depth(t) { Some(d) => self.c.op(BR, d), None => self.tree(t) }
    }
    fn body(&mut self, b: B) {
        let f = self.f;
        for &v in &f.blocks[b].ins { self.statement(v); }
        match &f.blocks[b].term {
            Term::Jmp(t, a) => self.go(*t, a),
            Term::Ret(v) => { if let (Some(v), Some(p)) = (v, f.ret) { self.passed(*v, p); } self.c.b(&[RETURN]); }
            Term::Br(c, t, ta, e, ea) => {
                self.low(*c);
                // The side that only jumps goes first, so that the other needs no nesting.
                let (near, na, far, fa) = if self.depth(*t).is_none() && self.depth(*e).is_some() { self.c.b(&[EQZ32]); (*e, ea, *t, ta) } else { (*t, ta, *e, ea) };
                if let (Some(d), true) = (self.depth(near), na.is_empty()) { self.c.op(BR_IF, d); return self.go(far, fa); }
                self.c.b(&[IF, VOID]); self.labels.push(Label::If);
                self.go(near, na);
                self.labels.pop(); self.c.b(&[END]);
                self.go(far, fa);
            }
            _ => self.c.b(&[UNREACHABLE]),
        }
    }
}

/// The order of the comparison instructions of floats, scalar and vector.
fn float_cc(c: CC) -> u8 { match c { CC::Eq => 0, CC::Ne => 1, CC::Lt => 2, CC::Gt => 3, CC::Le => 4, CC::Ge => 5, _ => unreachable!("unsigned comparison of floats") } }

/// Most locals a function may have: engines accept 50,000.
const MAX_LOCALS: u32 = 50_000;

fn function(f: &Func, m: &mut Module) -> Result<Code, String> {
    let order = rpo(f);
    let mut number = vec![usize::MAX; f.blocks.len()];
    for (i, &b) in order.iter().enumerate() { number[b] = i; }
    let dom = idoms(f, &order);
    // Where each block hangs, and which ones need a label.
    let all = loops(f);
    let (mut inside, mut outside, mut header, mut ways) = (vec![vec![]; f.blocks.len()], vec![vec![]; f.blocks.len()], vec![false; f.blocks.len()], vec![0; f.blocks.len()]);
    for &b in &order { for (s, _) in f.blocks[b].term.succ() {
        if number[s] > number[b] { ways[s] += 1; continue; }
        if !dominates(&dom, s, b) { return Err(format!("the control flow of `{}` has a loop with two entries", f.name)); }
        header[s] = true;
    } }
    for &b in &order[1..] {
        // What follows a loop is written after it, not inside: the outermost loop that has the block
        // above but not this one.
        match all.iter().rev().find(|(_, s)| s.contains(&dom[b]) && !s.contains(&b)) {
            Some((h, _)) => outside[*h].push(b),
            None => if ways[b] > 1 { inside[dom[b]].push(b); }
        }
    }
    let (bits, inline) = (bits_of(f, &order), inlined(f, &order));
    let mut c = Fn { f, m, c: Code::default(), bits, inline, home: vec![(u32::MAX, u32::MAX); f.ops.len()], spare: 0, labels: vec![], inside, outside, header };
    // Locals: the parameters, then the values of each type together.
    for (i, &p) in f.params.iter().enumerate() { c.home[p as usize] = (i as u32, i as u32); }
    let mut by: Vec<(u8, Vec<V>)> = [I32, I64, F32, F64, V128].map(|t| (t, vec![])).into();
    for &b in &order {
        let ps = if b == order[0] { &[][..] } else { &f.blocks[b].params };
        for &v in ps.iter().chain(&f.blocks[b].ins) {
            if c.inline[v as usize] || matches!(f.ops[v as usize], Op::Store(..) | Op::VStore(..) | Op::Check(..) | Op::Rt(Rt::Reset, ..) | Op::Nop | Op::Here) { continue; }
            if let Op::Call(g, _) = f.ops[v as usize] { if c.m.fns[g].ret.is_none() { continue; } }
            let t = c.local_type(v); by.iter_mut().find(|x| x.0 == t).unwrap().1.push(v);
        }
    }
    let mut next = f.params.len() as u32;
    let mut groups = vec![];
    for (t, vs) in by {
        let first = next;
        if t == V128 { c.spare = next; next += 1; }
        for v in vs {
            // Both halves of a repeated scalar are the same.
            let two = t == V128 && !matches!(f.ops[v as usize], Op::VSplat(_));
            c.home[v as usize] = (next, next + two as u32); next += 1 + two as u32;
        }
        if next > first + (t == V128) as u32 || (t == V128 && f.lanes.iter().any(|l| *l > 1)) { groups.push((t, next - first)); }
    }
    if next > MAX_LOCALS { return Err(format!("`{}` needs {next} local variables and WebAssembly engines accept {MAX_LOCALS}: split it into functions that are called", f.name)); }
    c.tree(0);
    c.c.b(&[UNREACHABLE, END]);
    let mut out = Code::default();
    out.u(groups.len() as u64);
    for (t, n) in groups { out.u(n as u64); out.b(&[t]); }
    out.b(&c.c.0);
    Ok(out)
}

/// The functions that the module brings with it: their type, locals and code.
fn helper(n: Need, ix: &HashMap<Need, u64>) -> (Vec<u8>, Vec<u8>, Code) {
    let mut c = Code::default();
    let get = |c: &mut Code, l: u64| c.op(GET, l);
    match n {
        // trap(text, length): writes it to standard error and ends with 101.
        Need::Trap => {
            c.u(0);
            c.i32(0); get(&mut c, 0); c.b(&[0x36]); c.mem(2, 0);
            c.i32(0); get(&mut c, 1); c.b(&[0x36]); c.mem(2, 4);
            c.i32(2); c.i32(0); c.i32(1); c.i32(8); c.op(CALL, ix[&Need::Write]); c.b(&[DROP]);
            c.i32(101); c.op(CALL, ix[&Need::Exit]); c.b(&[UNREACHABLE, END]);
            (vec![I32, I32], vec![], c)
        }
        // call(fd, address, length) -> bytes, or a negative error number
        Need::WriteCall | Need::ReadCall => {
            c.u(1); c.u(1); c.b(&[I32]);
            c.i32(0); get(&mut c, 1); c.b(&[0x36]); c.mem(2, 0);
            c.i32(0); get(&mut c, 2); c.b(&[WRAP, 0x36]); c.mem(2, 4);
            get(&mut c, 0); c.b(&[WRAP]); c.i32(0); c.i32(1); c.i32(8); c.op(CALL, ix[&if n == Need::WriteCall { Need::Write } else { Need::Read }]); c.op(TEE, 3);
            c.b(&[IF, I64]); c.i64(0); get(&mut c, 3); c.b(&[EXTEND_U, SUB64, ELSE]); c.i32(0); c.b(&[0x35]); c.mem(2, 8); c.b(&[END, END]); // i64.load32_u
            (vec![I64, I32, I64], vec![I64], c)
        }
        Need::ClockCall => {
            c.u(0);
            c.i32(1); c.i64(1); c.i32(8); c.op(CALL, ix[&Need::Clock]); c.b(&[DROP]); c.i32(0); c.b(&[0x29]); c.mem(3, 8); c.b(&[END]);
            (vec![], vec![I64], c)
        }
        // alloc(bytes, text, length) -> address of zeroed memory, aligned to 32; or a trap with that text
        Need::Alloc => {
            let (at, end, high) = (3, 4, 5);
            c.u(1); c.u(3); c.b(&[I64]);
            c.op(GLOBAL_GET, CUR); c.b(&[EXTEND_U]); c.i64(31); c.b(&[ADD64]); c.i64(-32); c.b(&[AND64]); c.op(TEE, at); get(&mut c, 0); c.b(&[ADD64]); c.op(SET, end);
            let fail = |c: &mut Code| { c.b(&[IF, VOID]); c.op(GET, 1); c.op(GET, 2); c.op(CALL, ix[&Need::Trap]); c.b(&[UNREACHABLE, END]); };
            get(&mut c, end); c.i64(LIMIT); c.b(&[0x56]); fail(&mut c);
            // More pages, if the array ends past the last one.
            get(&mut c, end); c.b(&[0x3F, 0, EXTEND_U]); c.i64(16); c.b(&[0x86, 0x56, IF, VOID]);
            get(&mut c, end); c.i64(65535); c.b(&[ADD64]); c.i64(16); c.b(&[SHR_U64, WRAP, 0x3F, 0, 0x6B, 0x40, 0]); c.i32(-1); c.b(&[0x46]); fail(&mut c);
            c.b(&[END]);
            get(&mut c, end); c.b(&[WRAP]); c.op(GLOBAL_SET, CUR);
            // Only memory below the high-water mark can be dirty.
            c.op(GLOBAL_GET, HIGH); c.b(&[EXTEND_U]); c.op(TEE, high); get(&mut c, at); c.b(&[0x56, IF, VOID]);
            get(&mut c, at); c.b(&[WRAP]); c.i32(0); get(&mut c, end); get(&mut c, high); get(&mut c, end); get(&mut c, high); c.b(&[0x54, SELECT]); get(&mut c, at); c.b(&[SUB64, WRAP, 0xFC, 11, 0, END]);
            get(&mut c, end); get(&mut c, high); c.b(&[0x56, IF, VOID]); get(&mut c, end); c.b(&[WRAP]); c.op(GLOBAL_SET, HIGH); c.b(&[END]);
            get(&mut c, at); c.b(&[WRAP, END]);
            (vec![I64, I32, I32], vec![I32], c)
        }
        // The product of two 64-bit numbers, or a trap with that text if it does not fit.
        Need::MulS | Need::MulU => {
            let r = 4; let signed = n == Need::MulS;
            c.u(1); c.u(1); c.b(&[I64]);
            get(&mut c, 0); get(&mut c, 1); c.b(&[MUL64]); c.op(SET, r);
            // Two numbers of 32 bits always fit.
            if signed { for x in [0, 1] { get(&mut c, x); c.b(&[0xC4]); get(&mut c, x); c.b(&[0x52]); } c.b(&[0x72]); } else { get(&mut c, 0); get(&mut c, 1); c.b(&[0x84]); c.i64(32); c.b(&[SHR_U64]); c.i64(0); c.b(&[0x52]); }
            c.b(&[IF, VOID]);
            get(&mut c, 0); c.b(&[EQZ64, EQZ32, IF, VOID]);
            if signed {
                // -1 * MIN is the one overflow that the division below cannot see: it overflows too.
                get(&mut c, 0); c.i64(-1); c.b(&[0x51]); c.b(&[IF, I32]); get(&mut c, 1); c.i64(i64::MIN); c.b(&[0x51, ELSE]); get(&mut c, r); get(&mut c, 0); c.b(&[0x7F]); get(&mut c, 1); c.b(&[0x52, END]);
            } else { get(&mut c, r); get(&mut c, 0); c.b(&[0x80]); get(&mut c, 1); c.b(&[0x52]); }
            c.b(&[IF, VOID]); get(&mut c, 2); get(&mut c, 3); c.op(CALL, ix[&Need::Trap]); c.b(&[UNREACHABLE, END]);
            c.b(&[END, END]);
            get(&mut c, r); c.b(&[END]);
            (vec![I64, I64, I32, I32], vec![I64], c)
        }
        _ => unreachable!("{n:?} comes from the host"),
    }
}

/// Compiles the module. `msgs` holds the text for each trap id.
pub fn module(fns: &[Func], main: usize, msgs: &[String], strs: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    // What the program needs from its host and from the helpers.
    let mut need = vec![Need::Exit];
    let live: Vec<usize> = (0..fns.len()).filter(|&i| !matches!(fns[i].blocks[0].term, Term::Dead)).collect();
    for &i in &live { for &b in &rpo(&fns[i]) { for &v in &fns[i].blocks[b].ins { match &fns[i].ops[v as usize] {
        Op::Check(..) => need.extend([Need::Write, Need::Trap]),
        Op::OvBin(o, ..) => { need.extend([Need::Write, Need::Trap]); match o { Ov::MulS => need.push(Need::MulS), Ov::MulU => need.push(Need::MulU), _ => {} } }
        Op::Rt(Rt::Write, ..) => need.extend([Need::Write, Need::WriteCall]), Op::Rt(Rt::Read, ..) => need.extend([Need::Read, Need::ReadCall]),
        Op::Rt(Rt::Clock, ..) => need.extend([Need::Clock, Need::ClockCall]), Op::Rt(Rt::Alloc, ..) => need.extend([Need::Write, Need::Trap, Need::Alloc]),
        _ => {}
    } } } }
    need.sort(); need.dedup();
    let (hosts, helps): (Vec<Need>, Vec<Need>) = need.into_iter().partition(|n| *n <= Need::Clock);
    let mut index = HashMap::new(); let mut fn_index = vec![u64::MAX; fns.len()];
    let mut next = 0;
    for &n in hosts.iter().chain(&helps) { index.insert(n, next); next += 1; }
    for &i in &live { fn_index[i] = next; next += 1; }
    let start = next;
    let mut m = Module { types: vec![], index, fns, fn_index, texts: vec![], strs, msgs, at: HashMap::new() };
    let (mut imports, mut kinds, mut codes) = (Code::default(), Code::default(), Code::default());
    imports.u(hosts.len() as u64);
    for &n in &hosts {
        let (name, params, results) = match n { Need::Exit => ("proc_exit", vec![I32], vec![]), Need::Clock => ("clock_time_get", vec![I32, I64, I32], vec![I32]), Need::Write => ("fd_write", vec![I32; 4], vec![I32]), _ => ("fd_read", vec![I32; 4], vec![I32]) };
        let t = m.ty(params, results); imports.bytes(b"wasi_snapshot_preview1"); imports.bytes(name.as_bytes()); imports.b(&[0]); imports.u(t);
    }
    let count = (helps.len() + live.len() + 1) as u64;
    kinds.u(count); codes.u(count);
    for &n in &helps { let (p, r, c) = helper(n, &m.index); let t = m.ty(p, r); kinds.u(t); codes.bytes(&c.0); }
    for &i in &live {
        let f = &fns[i];
        let t = m.ty(f.params.iter().map(|p| type_of(f.ty[*p as usize])).collect(), f.ret.iter().map(|p| type_of(*p)).collect());
        kinds.u(t); codes.bytes(&function(f, &mut m)?.0);
    }
    // _start: as on Linux, the low byte of what `main` returns is the exit code.
    let t = m.ty(vec![], vec![]); kinds.u(t);
    let mut c = Code::default(); c.u(0); c.op(CALL, m.fn_index[main]); c.i32(255); c.b(&[0x71]); c.op(CALL, m.index[&Need::Exit]); c.b(&[END]); codes.bytes(&c.0);

    let arena = (TEXTS + m.texts.len()).next_multiple_of(32);
    let mut out = Code(b"\0asm\x01\0\0\0".to_vec());
    let mut section = |id: u8, c: Code| { out.b(&[id]); out.bytes(&c.0); };
    let mut c = Code::default(); c.u(m.types.len() as u64); for (p, r) in &m.types { c.b(&[0x60]); c.bytes(p); c.bytes(r); } section(1, c);
    section(2, imports); section(3, kinds);
    let mut c = Code::default(); c.u(1); c.b(&[0]); c.u((arena.div_ceil(65536)) as u64); section(5, c);
    let mut c = Code::default(); c.u(2); for _ in [CUR, HIGH] { c.b(&[I32, 1]); c.i32(arena as i32); c.b(&[END]); } section(6, c);
    let mut c = Code::default(); c.u(2); c.bytes(b"memory"); c.b(&[2, 0]); c.bytes(b"_start"); c.b(&[0]); c.u(start); section(7, c);
    section(10, codes);
    if !m.texts.is_empty() { let mut c = Code::default(); c.u(1); c.b(&[0]); c.i32(TEXTS as i32); c.b(&[END]); c.bytes(&m.texts); section(11, c); }
    Ok(out.0)
}

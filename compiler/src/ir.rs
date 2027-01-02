//! SSA control-flow graph with block parameters. Integers live sign- or zero-extended in 64 bits.
pub use crate::ast::P;
pub type V = u32;
pub type B = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CC { Eq, Ne, Lt, Le, Gt, Ge, B, Be, A, Ae }
impl CC {
    pub fn swap(self) -> CC { use CC::*; match self { Eq => Eq, Ne => Ne, Lt => Gt, Gt => Lt, Le => Ge, Ge => Le, B => A, A => B, Be => Ae, Ae => Be } }
    pub fn eval(self, a: i64, b: i64) -> bool {
        use CC::*;
        let (x, y) = (a as u64, b as u64);
        match self { Eq => a == b, Ne => a != b, Lt => a < b, Le => a <= b, Gt => a > b, Ge => a >= b, B => x < y, Be => x <= y, A => x > y, Ae => x >= y }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BO { Add, Sub, Mul, MulHU, DivS, RemS, DivU, RemU, And, Or, Xor, Shl, Shr, Sar,
    /// Low 32 bits of the result, zero-extended.
    Add32, Sub32, Mul32, Shl32, Ror32,
    /// `!a & b`
    AndN,
    /// Vector only: the high 16 bits of the product of two 16-bit lanes, unsigned or signed.
    HiU, HiS,
    /// Vector only: the smaller or larger of two integer lanes of up to 32 bits, signed or unsigned.
    MinS, MaxS, MinU, MaxU,
    /// Vector only, with lanes wider than those of the operands. `Madd`: signed 16-bit products,
    /// neighbours added, in 32-bit lanes. `Sad`: eight neighbouring bytes, each the absolute
    /// difference of the operands, added in a 64-bit lane. `MulLoS`, `MulLoU`: the product of the low
    /// halves of two 64-bit lanes, signed or unsigned.
    Madd, Sad, MulLoS, MulLoU,
    FAdd, FSub, FMul, FDiv, FMin, FMax,
    /// `+~` and `*~`: like FAdd and FMul, but the order of a chain is free.
    FAddR, FMulR }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UO { /// truncate to the result type, then extend
    Wrap, IToF, UToF, FToI, FToF, Sqrt, BitsToF, FToBits }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ov { AddS, SubS, MulS, AddU, SubU, MulU }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rt { Write, Read, Clock, Alloc, Mark, Reset }

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Param,
    CI(i64), CF(u64),
    Bin(BO, V, V), Un(UO, V),
    Cmp(CC, V, V), FCmp(CC, V, V), Sel(V, V, V),
    Load(V, V), Store(P, V, V, V), PtrAdd(V, V, i64),
    /// Trap unless the condition holds.
    Check(V, u32),
    /// Checked 64-bit arithmetic: the value, or a trap.
    OvBin(Ov, V, V, u32),
    Call(usize, Vec<V>), Rt(Rt, Vec<V>, u32), Str(usize),
    // Vector forms; the lane count is in Func::lanes and lanes are 32 / count bytes wide.
    VLoad(V, V), VStore(P, V, V, V), VBin(BO, V, V), VShift(BO, V, u8), VUn(UO, V), VSplat(V),
    /// A mask: every bit of a lane is set where `a cc b`. Integer lanes compare as signed numbers, with
    /// `Gt` and `Eq` only. Float lanes have every ordered comparison, and `Ne`.
    VCmp(CC, V, V),
    /// mask ? x : y, lane by lane
    VSel(V, V, V),
    /// The low or (true) high half of the lanes, each extended to twice the width; signed if the second is true.
    VWide(bool, bool, V),
    /// All lanes joined with one operation, in any order: a scalar of the lane's width.
    VFold(BO, V),
    /// One 64-bit lane as a scalar.
    VLane(u8, V),
    /// Whether any bit of a mask is set.
    VAny(V),
    /// No code. Marks a place that loads and stores behind a branch refer to (`Func::free`). Gone before
    /// the vectoriser runs.
    Here,
    Nop,
}
#[derive(Clone, Debug)]
pub enum Term { None, Jmp(B, Vec<V>), Br(V, B, Vec<V>, B, Vec<V>), Ret(Option<V>), Dead }
#[derive(Clone, Debug, Default)]
pub struct Block { pub params: Vec<V>, pub ins: Vec<V>, pub term: Term, pub depth: u32 }
impl Default for Term { fn default() -> Self { Term::None } }
#[derive(Clone, Debug)]
pub struct Func { pub name: String, pub params: Vec<V>, pub blocks: Vec<Block>, pub ops: Vec<Op>, pub ty: Vec<P>, pub lanes: Vec<u8>, pub ret: Option<P>,
    /// Loads and stores whose index is known to be inside the array at the `Here` they are paired with,
    /// whatever the branches after it decide. They may be done anywhere that `Here` dominates.
    pub free: std::collections::HashMap<V, V>,
    /// Loops, by their block, that are only worth a vector loop if it can jump over the work that no element
    /// of a vector needs.
    pub rare: std::collections::HashSet<B>,
    /// An engine compiles the result again while the program runs (WebAssembly). It divides by constants
    /// with the upper half of a product, which WebAssembly cannot express. And it first compiles each function
    /// quickly and badly, then well, but it cannot change a function that is running.
    pub engine: bool }

impl Op {
    pub fn uses(&self) -> Vec<V> {
        match self {
            Op::Bin(_, a, b) | Op::Cmp(_, a, b) | Op::FCmp(_, a, b) | Op::Load(a, b) | Op::VLoad(a, b) | Op::VBin(_, a, b) | Op::VCmp(_, a, b) | Op::PtrAdd(a, b, _) | Op::OvBin(_, a, b, _) => vec![*a, *b],
            Op::Un(_, a) | Op::Check(a, _) | Op::VShift(_, a, _) | Op::VUn(_, a) | Op::VSplat(a) | Op::VWide(_, _, a) | Op::VFold(_, a) | Op::VLane(_, a) | Op::VAny(a) => vec![*a],
            Op::Sel(a, b, c) | Op::Store(_, a, b, c) | Op::VStore(_, a, b, c) | Op::VSel(a, b, c) => vec![*a, *b, *c],
            Op::Call(_, v) | Op::Rt(_, v, _) => v.clone(),
            _ => vec![],
        }
    }
    pub fn map(&mut self, f: &mut impl FnMut(V) -> V) {
        match self {
            Op::Bin(_, a, b) | Op::Cmp(_, a, b) | Op::FCmp(_, a, b) | Op::Load(a, b) | Op::VLoad(a, b) | Op::VBin(_, a, b) | Op::VCmp(_, a, b) | Op::PtrAdd(a, b, _) | Op::OvBin(_, a, b, _) => { *a = f(*a); *b = f(*b) }
            Op::Un(_, a) | Op::Check(a, _) | Op::VShift(_, a, _) | Op::VUn(_, a) | Op::VSplat(a) | Op::VWide(_, _, a) | Op::VFold(_, a) | Op::VLane(_, a) | Op::VAny(a) => *a = f(*a),
            Op::Sel(a, b, c) | Op::Store(_, a, b, c) | Op::VStore(_, a, b, c) | Op::VSel(a, b, c) => { *a = f(*a); *b = f(*b); *c = f(*c) }
            Op::Call(_, v) | Op::Rt(_, v, _) => v.iter_mut().for_each(|x| *x = f(*x)),
            _ => {}
        }
    }
    /// Must stay even if the result is unused.
    pub fn effect(&self) -> bool { matches!(self, Op::Store(..) | Op::VStore(..) | Op::Check(..) | Op::OvBin(..) | Op::Call(..) | Op::Rt(..) | Op::Here) }
    /// Depends only on its operands, so it can be shared and moved.
    pub fn pure(&self) -> bool { !self.effect() && !matches!(self, Op::Param | Op::Load(..) | Op::VLoad(..) | Op::Nop) }
}
impl Term {
    pub fn succ(&self) -> Vec<(B, &Vec<V>)> { match self { Term::Jmp(b, a) => vec![(*b, a)], Term::Br(_, t, ta, e, ea) => vec![(*t, ta), (*e, ea)], _ => vec![] } }
    pub fn uses(&self) -> Vec<V> {
        match self {
            Term::Jmp(_, a) => a.clone(),
            Term::Br(c, _, a, _, b) => { let mut v = vec![*c]; v.extend(a); v.extend(b); v }
            Term::Ret(Some(v)) => vec![*v], _ => vec![],
        }
    }
    pub fn map(&mut self, f: &mut impl FnMut(V) -> V) {
        match self {
            Term::Jmp(_, a) => a.iter_mut().for_each(|x| *x = f(*x)),
            Term::Br(c, _, a, _, b) => { *c = f(*c); a.iter_mut().chain(b).for_each(|x| *x = f(*x)) }
            Term::Ret(Some(v)) => *v = f(*v), _ => {}
        }
    }
}
impl Func {
    pub fn new(name: &str, ret: Option<P>) -> Func { Func { name: name.into(), params: vec![], blocks: vec![Block::default()], ops: vec![], ty: vec![], lanes: vec![], ret, free: Default::default(), rare: Default::default(), engine: false } }
    pub fn val(&mut self, op: Op, ty: P) -> V { self.ops.push(op); self.ty.push(ty); self.lanes.push(1); (self.ops.len() - 1) as V }
    pub fn dump(&self) -> String {
        let mut s = format!("fn {}({:?}) -> {:?}\n", self.name, self.params, self.ret);
        for (i, b) in self.blocks.iter().enumerate() {
            if matches!(b.term, Term::None) { continue; }
            s += &format!(" b{i}{:?} depth={}\n", b.params, b.depth);
            for &v in &b.ins { s += &format!("   v{v}: {}x{} = {:?}\n", self.ty[v as usize].name(), self.lanes[v as usize], self.ops[v as usize]); }
            s += &format!("   {:?}\n", b.term);
        }
        s
    }
}

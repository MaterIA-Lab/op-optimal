//! Checks every register allocation. The allocator is not trusted: if this rejects its answer, no
//! executable is written.
//!
//! It walks the program forwards and keeps, for every register and stack slot, the one value known
//! to be there on *all* paths to this point. Each read must find its value in the place the
//! allocator gave it. It uses no liveness and no interference, so it cannot repeat a mistake made
//! there; even the search for hidden operands is written twice on purpose. It also rejects a value that some path leaves undefined, whichever pass caused it.
//!
//! An instruction may read memory itself instead of a register that was loaded earlier. The load
//! then happens later than written, so the check also requires that no store to the same array,
//! call or runtime operation stands between the two places, and that both are in one block.
//!
//! Not covered: that each instruction is encoded correctly and reads its operands before it
//! overwrites them. `--stress-alloc` and the fuzzer look for that.
use crate::ir::*;
use crate::x64::{CALLEE, L};

const NOTHING: V = V::MAX;
const SLOTS: usize = 32;
/// Reserved for code generation: rax, rdx, rsp, xmm14, xmm15.
const RESERVED: [usize; 5] = [0, 2, 4, 16 + 14, 16 + 15];

pub struct Allocation<'a> { pub loc: &'a [L], pub fold: &'a [bool], pub frame: i32, pub saved: &'a [u8] }

/// The 8-byte cells a location covers: 0..16 integer registers, 16..32 vector registers, then the frame.
fn cells(l: L, frame: i32) -> Option<std::ops::Range<usize>> {
    let slot = |s: i32, n: i32| if s >= 0 && s % 8 == 0 && s + 8 * n <= frame { let a = SLOTS + s as usize / 8; Some(a..a + n as usize) } else { None };
    let r = match l { L::R(r) if r < 16 => r as usize..r as usize + 1, L::X(r) if r < 16 => 16 + r as usize..17 + r as usize, L::S(s) => slot(s, 1)?, L::VS(s) => slot(s, 4)?, _ => return None };
    if RESERVED.iter().any(|x| r.contains(x)) { None } else { Some(r) }
}

/// The values an operand really reads. One computed where it is used has no place of its own; the
/// instruction reads its operands instead.
fn sources(f: &Func, fold: &[bool], v: V) -> Vec<V> {
    let (mut out, mut todo) = (vec![], vec![v]);
    while let Some(x) = todo.pop() { if fold[x as usize] { todo.extend(f.ops[x as usize].uses()); } else { out.push(x); } }
    out
}

/// The array an address belongs to. Two different ones never overlap (SPEC, "Memory").
fn array(f: &Func, mut p: V) -> V { while let Op::PtrAdd(b, ..) = &f.ops[p as usize] { p = *b; } p }

/// Every load that is done where its value is used must still find the memory it was written for.
fn delayed_loads(f: &Func, order: &[B], fold: &[bool]) -> Result<(), String> {
    for &b in order {
        // The delayed loads whose memory is unchanged so far, with their arrays.
        let mut valid: Vec<(V, V)> = vec![];
        let ask = |valid: &[(V, V)], us: Vec<V>, who: &str| -> Result<(), String> {
            let mut todo = us;
            while let Some(x) = todo.pop() { if fold[x as usize] {
                if matches!(f.ops[x as usize], Op::Load(..) | Op::VLoad(..)) && !valid.iter().any(|l| l.0 == x) { return Err(format!("{who} reads v{x} from memory that may have changed")); }
                todo.extend(f.ops[x as usize].uses());
            } }
            Ok(())
        };
        for &v in &f.blocks[b].ins {
            let o = &f.ops[v as usize];
            if fold[v as usize] { if let Op::Load(p, _) | Op::VLoad(p, _) = o { valid.push((v, array(f, *p))); } continue; }
            ask(&valid, o.uses(), &format!("v{v}"))?;
            match o { Op::Store(_, p, ..) | Op::VStore(_, p, ..) => { let r = array(f, *p); valid.retain(|l| l.1 != r); } Op::Call(..) | Op::Rt(..) => valid.clear(), _ => {} }
        }
        ask(&valid, f.blocks[b].term.uses(), &format!("the end of b{b}"))?;
    }
    Ok(())
}

pub fn check(f: &Func, order: &[B], a: &Allocation) -> Result<(), String> {
    let place = |v: V| -> Result<std::ops::Range<usize>, String> {
        let l = a.loc[v as usize];
        let wide = f.lanes[v as usize] > 1;
        let fits = match l { L::R(_) => !wide && !f.ty[v as usize].float(), L::X(_) => wide || f.ty[v as usize].float(), L::S(_) => !wide, L::VS(_) => wide, _ => false };
        if let L::R(r) = l { if CALLEE.contains(&r) && !a.saved.contains(&r) { return Err(format!("v{v} is in callee-saved register {r}, which is not saved")); } }
        cells(l, a.frame).filter(|_| fits).ok_or(format!("v{v} has the impossible location {l:?}"))
    };
    let read = |st: &[V], v: V, who: &str| -> Result<(), String> {
        for u in sources(f, a.fold, v) { if let Some(c) = place(u)?.find(|&c| st[c] != u) {
            let has = if st[c] == NOTHING { "nothing known".into() } else { format!("v{}", st[c]) };
            return Err(format!("{who} reads v{u} from {:?}, which holds {has}", a.loc[u as usize]));
        } }
        Ok(())
    };
    // Block parameters are all written at once, so no two may share a cell.
    let define = |st: &mut [V], ps: &[V]| -> Result<(), String> {
        for (i, &p) in ps.iter().enumerate() {
            let r = place(p)?;
            for &q in &ps[..i] { let s = place(q)?; if r.start < s.end && s.start < r.end { return Err(format!("v{p} and v{q} are written to the same place")); } }
            st[r].fill(p);
        }
        Ok(())
    };
    // One pass over a block. `strict` reports bad reads; before the fixed point they mean nothing.
    let run = |b: B, st: &mut Vec<V>, strict: bool| -> Result<(), String> {
        for &v in &f.blocks[b].ins {
            if a.fold[v as usize] { continue; }
            let o = &f.ops[v as usize];
            if strict { for u in o.uses() { read(st, u, &format!("v{v}"))?; } }
            if matches!(o, Op::Call(..) | Op::Rt(Rt::Write | Rt::Read | Rt::Clock | Rt::Alloc, ..)) {
                for r in 0..SLOTS { if r >= 16 || !CALLEE.contains(&(r as u8)) { st[r] = NOTHING; } }
            }
            if !matches!(o, Op::Store(..) | Op::VStore(..) | Op::Check(..) | Op::Rt(Rt::Reset, ..)) { define(st, &[v])?; }
        }
        if strict { for u in f.blocks[b].term.uses() { read(st, u, &format!("the end of b{b}"))?; } }
        Ok(())
    };
    delayed_loads(f, order, a.fold)?;
    let n = SLOTS + (a.frame.max(0) as usize).div_ceil(8);
    let mut entry: Vec<Option<Vec<V>>> = vec![None; f.blocks.len()];
    let mut start = vec![NOTHING; n];
    define(&mut start, &f.params)?;
    entry[order[0]] = Some(start);
    // Knowledge only shrinks when paths meet, so this ends.
    loop {
        let mut changed = false;
        for &b in order {
            let Some(mut st) = entry[b].clone() else { continue };
            run(b, &mut st, false)?;
            for (s, args) in f.blocks[b].term.succ() {
                if args.len() != f.blocks[s].params.len() { return Err(format!("b{b} passes the wrong number of values to b{s}")); }
                let mut to = st.clone();
                define(&mut to, &f.blocks[s].params)?;
                match &mut entry[s] {
                    None => { entry[s] = Some(to); changed = true; }
                    Some(e) => for (x, y) in e.iter_mut().zip(to) { if *x != y && *x != NOTHING { *x = NOTHING; changed = true; } },
                }
            }
        }
        if !changed { break; }
    }
    for &b in order { if let Some(mut st) = entry[b].clone() { run(b, &mut st, true)?; } }
    Ok(())
}

---
author: agent:claude
date: 2026-12-31
status: in progress
---

# Choosing better instructions for scalar code

SHA-256 runs at 0.91× of gcc and the sparse product at 0.88× of clang. Their inner loops, read
instruction by instruction, show work that the operations do not need:

- `x ^ 0xffffffff` on a `u32` keeps the constant in a register, which is then spilled, because it
  does not fit a signed 32-bit immediate of a 64-bit instruction.
- A load always goes to a register of its own, even when the next instruction could read memory.
- Every turn of a loop that hands values to the next turn takes two jumps: out of the latch to the
  copies, and from the copies to the head.
- `a + b + c + d + e` is added from left to right, so an operand that is ready late waits for
  nothing and then delays four additions.
- Every jump takes 6 bytes; most would fit in 2.

## Hypothesis and kill test (written before the code)

Better selection takes sha256 from 0.91× to at least 0.95× of the fastest reference and slows no
kernel. Each rule is measured alone (switched off, all others on) against the compiler at e19fe4b,
interleaved, on one pinned core. **A rule that gains under 1% on every kernel and does not shrink
the code is removed. The line is dropped if sha256 stays under 0.95× with all of them.**

## Where to fold a load: designs compared

| | A. Before register allocation (chosen) | B. Afterwards, joining neighbours |
|---|---|---|
| Register for the loaded value | never needed | already spent, may have caused a spill |
| Address registers | live until the use, and the allocator knows | may have been reused: the join is then lost |
| When it goes wrong | a store moves between the load and its use | the same, plus registers changed in between |
| Can be checked | yes: `regcheck.rs` follows memory in each block | needs a second liveness analysis |

The decision before allocation can meet an operand that has no safe encoding (the destination is
also the address, or both operands live in the stack). The emitter then loads into a scratch
register, which is what it did before. So a fold can cost nothing but never be wrong.

## Rules

1. **A load is folded** if it has one use, in the same block, in an operand the instruction can read
   from memory with the same width, and nothing between them can write to its array. `regcheck.rs`
   checks the last part again, with its own code.
2. **Widths.** The type of a value does not say that it fits: `sema.rs` computes the exact sum of
   two `i32` as an `I32`, and the check that it fits comes *after*. A comparison may use 32 bits only
   if the other side is a load, a conversion, a parameter or a constant.
3. **Bitwise operations on unsigned types up to 32 bits** use the 32-bit form, so any 32-bit constant
   is an immediate. `~a & b` is `andn`. `(a & b) ^ (a & c)` is `a & (b ^ c)`; the same for `|`.
4. **Chains of one associative integer operation** are rebuilt so that the operands that are ready
   first are combined first (Huffman's rule on estimated arrival times). In a loop the arrival
   times are those of a later turn, so a value made in the previous turn counts as late. Floats are
   never reordered.
5. **The block that jumps back is placed just above the head of its loop**, so a turn takes one jump.
6. **Short jumps** wherever the distance fits: start with all of them short, lengthen those that do
   not reach, repeat. Lengthening only moves code apart, so it ends.

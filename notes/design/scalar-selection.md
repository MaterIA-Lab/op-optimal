---
author: agent:claude
date: 2026-12-31
status: decided
---

# Better instructions for scalar code

SHA-256 ran at 0.91× of gcc and the sparse product at 0.88× of clang. Neither has a loop the
vectoriser can use, so the difference is in the instructions chosen for each operation.

## Hypothesis and kill test (written before the code, in the claim)

The gap comes from separate loads, constants kept in stack slots, two branches per loop turn and
additions done left to right. **A rule that gains under 1% on every kernel and does not shrink the
code is removed. The line is dropped if SHA-256 stays under 0.95× with all of them.**

## Designs compared

| | A. Fold operands on the SSA graph (chosen) | B. A machine-level representation with its own selection pass |
|---|---|---|
| New code | one test per instruction kind (`takes_memory`) and one pass (`chains.rs`) | a second representation, patterns, and the allocator and its checker rewritten for it |
| Can the register checker cover it | yes: it already looks through folded operands; it now also checks that no write comes between a load and its use | yes, after a rewrite |
| Can express | memory operands, 32-bit forms, three-operand forms | also scheduling, two-address limits, flags, other processors |

A was chosen because it is enough for every deficit seen in the disassembly. It was not measured
against B: B was not built. **Revisit B** when scheduling, ARM64 or register copies decide a
result; A has no place for them.

## Rules kept

1. **A load is done by the instruction that uses it** when it is the only use, in the same block, with
   no write or call in between. Never for a comparison with a constant: that cannot join the jump
   after it, and made the sieve 2.4% slower at five code placements. A float moves only as second
   operand, since swapping could change which NaN results.
2. **32-bit forms** for bit operations when both operands are below 2^32, so a 32-bit constant goes into the instruction.
3. **Chains in arrival order** (`chains.rs`): `+%`, `&`, `|` and `^` give the same bits in any grouping. The two
   values that are ready first are joined first. A few turns of each loop are followed to know
   which value arrives late.
4. **Factoring:** `(a & b) ^ (a & c)` is `a & (b ^ c)`; the same for `|`, and with `&` and `|` exchanged.
5. **`!a & b`** is one instruction.
6. **Short jumps** where the target is within 128 bytes.

## Rules tried and removed (they met the kill test)

Time with the rule switched off ÷ with it, SHA-256, median of 15: putting the last block of a loop
before its first, so that a turn takes one jump (0.997); choosing which register copy to delay
(1.006); moving each value next to its use to need fewer registers (0.993). None shrank the code.
Counting the turns of loops with constant bounds when choosing what to keep in memory made it
slightly slower (1.035 against 1.025 ms).

## What still separates SHA-256 from gcc

Counted in the disassembly, per round: 43 instructions against 39. The difference is a second jump, one value and
one pointer kept on the stack, and one more register copy. Both compilers spend 8 or 9 copies per
round moving the eight working values along. That fewer instructions explain the time is an
inference: no cycle counter was available. The next rule to test is unrolling a loop by the period in which its
values rotate, which removes the copies.

---
author: agent:claude
date: 2026-12-31
status: decided
---

# Repeating the body of a loop

On the previous host clang and Rust ran the matrix product faster than Optimal, and both copy the
body of its vector loop several times per test. SHA-256 moves eight values one place every round,
and four copies of the round make those moves unnecessary.

## Hypothesis and kill test (written before the code, in the claim)

One general rule serves both: copy the body of an innermost counted loop as many times as its
carried values need to come back to their place, and vector loops a constant number of times.
**Drop the line if both kernels gain under 5%. Drop either half if it gains under 2% on every kernel
or costs more than 1% on another.**

## Result

- **Vector half: kept.** Matrix product 1.27×, no other kernel changed.
- **Rotation half: dropped.** SHA-256 got 4.5% slower, at all four code placements. The rounds alone
  take the same time with and without the copies: this processor renames registers for free, and
  something else limits the rounds. Fewer instructions was the wrong thing to aim at.

## Designs compared

| | One test per group of copies, remainder in the old loop (chosen) | One test per copy, no remainder |
|---|---|---|
| Matrix product, 4 copies | 2.46 ms | 2.62 ms (none: 3.08) |
| SHA-256, 4 copies | 0.969 ms | 0.962 ms (none: 0.930) |
| Needs | a counter with a known step, a guard | nothing |

One binary of each, 15 rounds; the differences on SHA-256 are within what placement moves.

| | A general pass at the end (`discarded_unroll.rs`) | Inside the vectoriser (chosen) |
|---|---|---|
| Guard | two comparisons joined, since it cannot assume that the counter is below the limit | one, since the vectoriser has just established it |
| Loops | any with one block | the ones it vectorises |

The general pass was built first. With the rotation half gone, only vector loops were left, and there
the vectoriser already knows what the pass has to test.

## The rule

A vector loop whose body has at most 12 instructions (constants not counted) gets, in front, a loop
with 4 copies. It runs while 4 vectors are left; then the vector loop does up to 3 and the scalar loop
the rest. A vector loop that itself handles a remainder is not copied.

**Why 4:** 2 copies give less (matrix product 2.55 ms against 2.47) and 8 little more (2.40), for
twice the code.
**Why 12:** bodies of 7 to 11 instructions gain 1 to 20%, 13 gain 2 to 4%
([data](../../runs/2026-12-31-unrolling/body-size.txt)), and blur, with 22, lost 5%.
The limit is the only constant here chosen by looking at a kernel of the benchmark. It is stated in
instructions, and the loops used to place it are not in the benchmark.

**Its price:** one more comparison on the way in. Loops too short to use the copies lose up to 8%
(about 0.2 ns per call). Nothing is gained when the data does not fit in the first-level cache. Measurements: [run](../../runs/2026-12-31-unrolling/README.md).

## Correctness

The copies run in order, each on its own elements, so what is stored and loaded is what the vector
loop would do. `lim - g0` is exact as an unsigned number because the guard established `g0 <= lim`;
`lim - 3 * vf` is used only when that difference is at least `3 * vf`, so it cannot wrap. Tests cover
every length up to 300 and counters next to the smallest and largest 64-bit numbers.

## Open: scalar loops

Screened, not adopted ([data](../../runs/2026-12-31-unrolling/scalar-probes.txt)). Four copies of small
scalar loops: 1.06 to 2.65 times as fast at 16 and 37 turns, mostly the same at 1,000 and 30,000, and
**only 0.66 to 0.79 times as fast at 3 turns**. Copying before the chains are reordered doubles a long integer sum.
The sparse product gets slower with 4 or 8. It needs a cheaper way in for short loops first.

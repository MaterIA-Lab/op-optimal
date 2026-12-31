---
author: agent:claude
date: 2026-12-31
status: decided
---

# How does the vectoriser know that 8 or 16 bits are enough?

The image blur adds nine bytes. The sum fits in 16 bits, but the compiler computes it in 32, so
each instruction handles 8 pixels where 16 would fit.

## Hypothesis and kill test (written before the code)

Narrow lanes raise blur from 0.60× to at least 0.85× of the fastest of gcc, clang and Rust, and no
other kernel gets slower. Measured with `bench/bench.py`, old and new compiler in the same run,
15 rounds. **Drop it** if blur gains less than 10%, or if it cannot be made safe without trusting
facts the optimised program no longer carries.

This comes before the structured loop level (roadmap step 0): it is where the measured gap is, and
what it adds (which widths a loop body needs) reads only the body, so it survives the move.

## Designs compared

| | A. Ranges rebuilt in the vectoriser (chosen) | B. Carry the ranges `sema` proved | C. Only look at which bits are used later |
|---|---|---|---|
| Source of a range | the types of loads, constants and the operations between them | proofs, conditions, contracts | none |
| Handles the blur's `>> 16` | yes | yes | no: a right shift needs the high bits |
| What a mistake costs | a wrong interval rule, in one short function | any stale annotation: value numbering merges values that had different facts on different paths | nothing extra |
| Sees refined elements (`[i32{0..256}; n]`) | no | yes | no |

B knows more, but every pass between `sema` and the vectoriser would have to keep its annotations
true, and nothing checks that. A needs nothing from earlier passes. C is not enough alone, but its
idea is part of A.

## The rule

In a lane of `B` bits every vector value holds its exact value **modulo 2^B**.

- `+ - * & | ^ <<` keep that by themselves, whatever the size of the values.
- `>>`, comparisons and the high half of a multiply read the value as a whole. Their operands must
  be proved to fit the lane, as unsigned or as signed numbers.
- A store of fewer bits than the lane first cuts the value, unless it is proved to fit.

So a range is needed in few places, and a range the analysis does not know only makes it choose a
wider lane.

**One exception, kept on purpose.** In 32-bit lanes the vectoriser still trusts the type of an
operand, as it did before: an `i32` is in the `i32` range because `sema` proved it. Lanes of 8 and
16 bits never rest on that; they use only ranges they rebuilt.

## The high multiply

`(x * k) >> s`, with `x` and `k` proved to fit 16 bits and `16 <= s < 32`, is the upper half of the
16×16 product shifted by `s - 16`. It is stated for unsigned and for signed operands.

## Short loops

Wider vectors leave a longer remainder: a loop of 20 bytes would no longer fill one. The loop that
is left after the narrow vectors is therefore vectorised again with 32-bit lanes, and only the last
few elements run one by one.

## What building it taught

- **Planning and emitting must decide from one place.** The first version checked a right shift in
  one function and chose the instruction in another. They disagreed for a small negative product
  shifted logically by 16: the plan took the high multiply, the emission a plain shift, which gives
  0 instead of 65535. `right_shift` is now the only decision, and both passes share its ranges.
- **An arithmetic shift of a value that is never negative must be emitted as a logical one.** 65535
  in a 16-bit lane has its top bit set.
- **The epilogue costs very short loops one more test**: 0.6 to 0.7 ns a call below 16 elements
  ([measured](../../runs/2026-12-31-narrow-lanes/README.md)).

## Not done

- Ranges from range types, `requires` and conditions (design B). A refined element such as
  `[i32{0..256}; n]` is still computed in 32 bits. If this turns out to matter, carry the element
  type's range on the load: it is a property of the array, not of a path.
- Division by a constant in vectors, sums carried between iterations, strided loads.

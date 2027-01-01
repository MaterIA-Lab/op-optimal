---
author: agent:claude
date: 2027-01-01
status: decided
---

# Sums and other results that a loop carries

`for i in 0..n { s = s +% i64(a[i]); }` ran one element at a time: the vectoriser refused any loop
that carried more than its counter. Every element waited for the sum of the one before.

## Hypothesis and kill test (written before the code, in the claim)

Sums, smallest and largest values and bit combinations run at least 2× as fast at 1,000 elements when
each vector copy keeps a partial result of its own. Integers need no change to the language; floats need
`+~` and `*~`. A sum wider than its elements is fastest by adding neighbouring lanes.
**Drop a form that gains under 10% at 1,000 elements, and all of it if a benchmark kernel loses over 1%
or loops of up to 20 elements lose over 10%.** Measurements: [run](../../runs/2027-01-01-reductions/README.md).

## The rule

A loop parameter is a reduction if its next value is a chain of one operation that gives the same result
in any order, the chain starts at the parameter, and **nothing else reads the parameter or any value on
the way**. The operations are `+` (with `-` of a term) and `*` modulo 2^n, `& | ^`, `min` and `max` on
integers, and `+~` and `*~` on floats. Exact `+` is included: once it is proved not to overflow, it is the
sum modulo 2^n.

Partial results start at the value that changes nothing (0, 1, all ones, the largest or smallest number;
-0.0 for `+~`, because 0.0 would turn a sum of -0.0 into 0.0). What the variable held before the loop joins
once, after it. So a `max` in 8-bit lanes is right whatever the 64-bit variable started with.

## Designs compared

### What `+~` means

| | A. The compiler chooses the order (chosen) | B. The language fixes one order that suits vectors |
|---|---|---|
| Example | `s = s +~ x` | sixteen sums of every sixteenth element, joined in a stated order |
| Result | the same each time a program runs; the last digits may change with the compiler | the same everywhere |
| Loops that cannot be vectorised | nothing to do | must still keep sixteen sums |
| Other vector widths | free to choose | tied to sixteen |
| Tested by | sums whose partial results are all exact, where any order agrees | every sum |
| Comparable with | C with `-fassociative-math` | nothing |

B is attractive for a language that wants one meaning for each thing, and results would match between
native code and the browser. It costs speed in every loop that does not fit the chosen shape, and it needs
a loop construct, not an operator. A is visible in the source, and `+` still means the written order.
**Reconsider B when the WebAssembly back end exists** and the two targets can be compared.

### Where to do it

| | In the vectoriser, on the SSA graph (chosen) | On the structured loop level first |
|---|---|---|
| What must be rediscovered | the value on the back edge, and who reads it: both are direct in SSA with block parameters | nothing |
| Cost | one function that recognises, one that plans | a third of the compiler changes first |

The [loop level](loop-level-ir.md) said reductions should wait for it. They did not need a fact the graph
had lost. Fusion still does.

### Adding narrow elements into a wide sum

| | Widen every element, then add | Add neighbours into wider lanes (chosen) |
|---|---|---|
| Bytes into 64 bits, 1,000 elements | 66 ns (clang, Rust) | 9.5 ns (`vpsadbw`) |
| 16-bit products into 32 bits | 32 ns (clang) | 20.6 ns (`vpmaddwd`) |
| 32-bit products into 64 bits | 131 ns (clang) | 72 ns (`vpmuldq` on even and odd lanes) |
| `i32` into `i64` | **65 ns**, loading each half already widened | 97 ns, loading once and splitting |

Which neighbours are added together does not matter, because all lanes end up in one sum. The last row is
the exception: with no cheap instruction for pairs of signed 32-bit lanes, an element that is only loaded
to be widened is loaded in halves, unless the loop stores anything (a store could come in between).

## What a lane must hold

- Lanes as wide as the variable: the value modulo 2^bits is enough for `+ - * & | ^`.
- Narrower lanes: the whole value, proved to fit as signed or as unsigned, with the same ranges as
  [narrow lanes](narrow-lanes.md). `product` and `partial` make every such decision once; the emission
  only follows them.
- Two products of 16-bit numbers can reach exactly 2^31. That is harmless in a 32-bit sum and wrong in a
  64-bit one, so there the product must be smaller.
- 64-bit lanes now accept narrower elements. They add, compare, shift right non-negative numbers, and
  multiply numbers that fit 32 bits; AVX2 has nothing else for them.

## Short loops

Two changes pay for the new code in front of a loop. If a test before the loop already says that the
counter is below the limit, it is not repeated (`below`). And a loop too short for either vector loop
leaves after one test, not two (`shortcut`).

## Not done

- Float `min` and `max`: with a NaN or two zeros the result depends on the order.
- Sums with an `if`, or of elements reached through an index (the sparse product).
- `f64` sums of `f32` elements, and any other conversion between floats or from integers.
- Absolute differences (`vpsadbw` does those too).

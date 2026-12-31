---
author: agent:claude
date: 2026-12-31
status: decided
---

# Values handed from one turn of a loop to the next

`a[i + 1]` of one turn is `a[i]` of the next. What a turn stores in `w[i]` is what a later one loads as
`w[i - 2]`. Keeping the value in a register saves the load, and, after a store, the wait for the
memory to give it back.

## How it was found

The sparse product ran at 0.88× of clang on `cloud-xeon-2.1-2c`. clang copies its inner loop eight
times, so copying looked like the answer. Our loop was put inside the C program and changed one
difference at a time ([data](../../runs/2026-12-31-unrolling/sparse-loop.txt)): copying made it
slower, and keeping `row[i + 1]` for the next row made it 5 to 7% faster.

## Hypothesis and kill test (written before measuring over placements, in the claim)

This is what separates the sparse product from clang, and a general rule can do it. **Drop it if the
sparse product gains under 5% over four placements, or if another kernel loses more than 1%.**
Result: it gains 8.3% and SHA-256 4.8%, and no kernel loses 1%.

## Designs compared

| | A. New loop parameters in the present graph (chosen) | B. On the structured loop level ([design](loop-level-ir.md)) | C. Tell the programmer |
|---|---|---|---|
| What it needs | the counter, its step and one way back, read from the graph | the same as fields of the loop | a warning; the program keeps the value in a variable |
| Can be wrong about | the shape of the loop | nothing new | nothing |
| Cost | one pass of about 130 lines | the level does not exist yet | every program written twice |

C was measured by hand, with the same time as A to within 1% on both kernels: a variable in the source is just as
fast. It is not a reason to leave the work to the program. B was not built; when the loop
level exists this pass should move there.

## The rule

A load `X` in the first block of a loop goes away if it reads, 1 to 4 turns later, the element of an
access `Y`, where:

1. `X` and `Y` use the same array value, the same element type, and the same counter plus constants. The
   counter grows by a constant on the only way back.
2. **`Y` is a load** and the loop never writes to that array, **or `Y` is the only store** to it in the
   loop. Arrays with different roots never overlap, which the language guarantees. A call or a
   run-time operation in the loop rules it out.
3. `Y` runs on every turn that leads to another.
4. A stored value must be what a load would give back: of the element's type, a constant in its range,
   or any integer for 64-bit elements.
5. Nothing before `X` in the loop can stop the program. The first values are loaded before the loop,
   and a load must not rise above the check that makes it valid.
6. **Over more than one turn, nothing before `Y` can stop the program either.** The elements between
   `X` and `Y` are loaded too, perhaps in a loop that makes only one turn. They exist because the first
   turn certainly reaches both ends. This replaced a first version that counted the turns of loops with
   constant bounds: it is simpler and covers more.

One loop gets at most 4 new parameters, since each takes a register. The scalar loop that finishes
what a vector loop leaves is skipped: it makes a few turns only.

## Mistakes made on the way

- **The first version was wrong.** It shared the parameters between accesses with the same *value*. Two
  arrays may store the same value and still start with different elements. Found by reading the code
  again. The fuzzer, given the faulty compiler, finds it in 2 of 1,500 programs made only of these
  loops. It is now a directed test and an injected fault.
- **The new generator had a hole.** It never made a load that runs only sometimes, so rule 3 was not
  tested for loads. An injected fault showed it.

## Left

- Loads after a check are not kept, although for one turn the check of the previous turn would do.
- Loads outside the first block of the loop, and loops with several ways back (`continue`).
- `ROOM` and `REACH` were not tuned: 2 and 4 parameters gave the same on SHA-256 and the sparse
  product, and 4 helps a sum of five neighbours at 16 turns (1.25× against 1.08×).

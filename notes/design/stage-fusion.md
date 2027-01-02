---
author: agent:claude
date: 2027-01-02
status: decided
---

# Stage fusion

`compiler/src/fuse.rs`, `compiler/src/show.rs`. Two or more loops over rows that follow each other become one that does a
few rows of each, and the arrays between them keep only those rows.

## Hypothesis and kill test (written first, in the claim)

Joining the loops in the source tree, with every step stated as a `prove` that the existing checker decides, gives what
joining by hand gives (about 1.4× on blur and sharpen at 1920×1080, measured before writing the pass). Drop it if it gives
under 1.15× there, if the six kernels get slower, or if stages as people write them are mostly not recognised.

## Where: three designs

| | A. On the SSA graph | B. A new structured level | **C. On the syntax tree (chosen)** |
|---|---|---|---|
| Loops, arrays and bounds | rebuilt from blocks; three memory bugs came from that | fields | as written |
| Who checks that the result is safe | nobody | nobody, until a validator exists | `sema.rs` and the kernel, as for any program |
| Who checks that the order is right | an analysis of its own | an analysis of its own | `prove` statements, decided by the same checker |
| How an agent sees what was done | an IR dump | an IR dump | a program that compiles |
| Cost | small change, large analysis | about a third of the compiler, two IRs | one pass and a printer, the function is checked several times |
| Against it | everything must be derived again after each pass | the largest change | calls must be expanded in the tree; only sees what the source says |

On 2026-12-31 we [decided](loop-level-ir.md) to build B, mainly because fusion would need it. It does not: the tree already is a
structured level, and C gives proofs that B would have to get from a validator that does not exist. B was not built, so its
numbers are not measured; what decided is who has to be trusted. B remains an option for interchange and layout.

## How

1. **Collect.** Loops and calls of functions made of such loops, one after the other, with definitions between them that
   can move in front. A called function is expanded with new names. A loop over all elements (`for i in 0..h * w`) is cut into rows.
2. **Order.** For stage X before stage Y, look for the smallest d from 0 to 16 so that Y's turn v can run after X's turn v + d.
   The accesses that change places are those of X's turn u and Y's turn v with u > v + d. For every pair of accesses to one array of
   which one writes, a copy of the function gets

   ```
   for u in .. { for x in .. { for v' in .. { for x' in .. { if u > v' + d { prove u * w + x != (v' - 1) * w + x'; } } } } }
   ```

   with what encloses each access: loops, conditions and definitions. What depends on a variable that changes is left
   out, which asks for more, or ends the attempt if the index needs it. If the copy is accepted, d is right.
3. **Smaller arrays.** Row r is kept at `r & (rows - 1)`. The three conditions are listed at `ring` in `fuse.rs`. The one that is easy to get wrong:
   an array starts at zero, and programs read places that nobody wrote (borders). Where that may happen, the row is cleared when its turn comes.
4. **Check.** The new function goes through `sema.rs` from the beginning. If it is not accepted, the version with whole arrays is tried, then nothing changes.

## Rows or elements

- **Any index modulo a size** would also serve indices that do not stay in their row, but the remainder would be in the inner loop,
  where it costs a mask per element and keeps the loop from being vectorised.
- **Whole rows (chosen):** the mask is outside the inner loop, which is as before. An index such as `p - step`, with `step` up to one row, is joined but its array keeps its size.

## When not to join

- **A turn of both stages goes through many rows** (two matrix products). Each keeps its matrix in the cache when it runs alone;
  in turns they push each other's out: 0.70× at 400 × 400. Now refused.
- Loops that share nothing: nothing to gain.
- Loops of one level: a test per element would cost more than it saves.

## What has to be trusted

That every pair of accesses is asked about, and that the conditions for smaller arrays are the right ones. Not trusted: that the indices of the joined
program are inside their arrays, and that each statement asked about is true. A mistake here can give a wrong result, not an access outside an array.

Attacks: `tests/fuse_fuzz.py` (random stages against Python, with and without, and the printed program built again), and the faults `fusion:` in `tests/mutants.py`.

## Left

- Stages with another number of rows (half size): the turn of one must be a multiple of the turn of the other.
- Arrays allocated outside the block, for example before a loop over frames.
- Blocks of columns, for rows too long for the cache.
- Joining inner loops: `sharpen` could work on the vectors that `blur_y` has just computed, without the row between them.

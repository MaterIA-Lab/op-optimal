---
author: agent:claude
date: 2026-12-31
status: not built; fusion went another way (2027-01-02)
---

# Do we need an IR level above SSA?

> **Update, 2027-01-02.** Fusion was the main reason for this level. It now works on the syntax tree, where its result is checked like any program ([why](stage-fusion.md)). This level is not planned until interchange or layout needs it.

**Decision: yes.** A level with structured loops, lowered to the present SSA graph before `x64.rs`.

## Evidence

Stage 0 has one level: an SSA control-flow graph. Every loop pass has to rediscover from blocks and branches what the source said outright. On 2026-12-30 three memory-safety bugs came from getting that wrong:

| Bug | What the pass assumed | What the source said |
|---|---|---|
| Vector loop ran past the limit | the loop is guarded on entry | `while true ... break` tests at the bottom |
| Value undefined after a loop | loop values leave only through exit arguments | ordinary scoping, after CFG clean-up removed the arguments |
| Load hoisted above an endless loop | whatever follows a loop is reached | an arbitrary `while` need not end |

All three are fixed in the present design (see [the run](../../runs/2026-12-31-vectoriser-soundness/README.md)). The point is that each fix is a new analysis that reconstructs a fact, and the roadmap adds fusion, reductions, layout and certificates, which need more such facts.

## Designs compared

### A. Keep one level, add analyses

A shared loop-information pass (counted, guarded, terminates, values live on exit) plus loop-closed SSA.

- For: small change; one dump format; the back end is untouched.
- Against: fusion needs to know that two loops run over the same range and what each reads and writes, per array and offset. That has to be re-derived after every pass that rewrites the graph. A certificate for fusion or interchange would have to prove that the recovered loop is the real one, which makes the recovery part of the trusted base.

### B. Structured level, lowered to SSA (chosen)

`sema` emits a tree of regions: straight-line SSA values, `if` with results, and two loop forms:

- `count i from lo to hi carry (...)`: ends by construction, body runs `max(0, hi - lo)` times unless it breaks;
- `loop carry (...)`: anything else; nothing is assumed about it.

Passes that change the shape of loops (vectorise, reductions, fusion, interchange, layout) work here. Then one lowering produces the current graph for scalar clean-up and register allocation.

- For: trip count, termination, guard and live-out values are fields, not inferences. Fusion and certificates can name a loop and its accesses. A validator can compare two trees structurally.
- Against: `sema`, inlining and the loop passes change, about a third of the compiler. Two IRs to print and test. `break` and `continue` need a representation inside regions.

### C. Sea of nodes or a dependence graph (not pursued)

Good for scalar scheduling, which is not where the measured gap is; harder to print, to check with a small validator and to debug. No evidence here asks for it.

## Why B

The language is meant to prove facts and use them. Design A throws the loop facts away in lowering and then works to get them back; B keeps them. The next milestones (fusion, certified transformations) are loop transformations.

## Migration, and what would reverse the decision

1. Define the tree and lower it to the present graph. Test: the six kernels produce the same binaries, or ones no slower.
2. Move the vectoriser onto `count`, delete its CFG pattern match. Test: fuzzer clean, the three regression tests pass.
3. Only then reductions and narrow lanes, written once, on the new level.
4. Fusion.

Reverse it if step 1 needs more than the two loop forms to express what `sema` accepts today, or if the kernels get slower for reasons that cannot be fixed in the lowering.

Narrow lanes (roadmap step 1) is mostly inside a loop body and could be built on the present vectoriser sooner, but would then be rewritten in step 2.

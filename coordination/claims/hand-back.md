---
title: Loops in functions that run once reach the engine's good code (WebAssembly)
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.3-2c
branch: agent/claude/hand-back
claimed: 2027-01-02 07:54
updated: 2027-01-02 07:54
---

# Loops in functions that run once reach the engine's good code (WebAssembly)

Hypothesis: a loop in a function that runs once can move to a function of its own that hands back its state after 1, 2, 4, ... turns, so the engine can swap in its good code between calls; such programs then run within 1.3x of the same module compiled only with the good compiler (node --no-liftoff). Measure: loops of 1, 2 and 3 levels in main, against the compiler at 76b2862 and plain outlining. Drop it if single loops stay over 1.5x, if kernels get over 2% slower, or if results differ for a reason the pass cannot fix.

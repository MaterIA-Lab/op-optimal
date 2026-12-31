---
title: Keep in a register what a later turn of the loop would read back
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.1-2c
branch: agent/claude/carried-values
claimed: 2026-12-31 21:40
updated: 2026-12-31 21:40
idea: ROADMAP next step 3
---

# Keep in a register what a later turn of the loop would read back

Hypothesis: a load that repeats what an earlier turn of the same loop loaded or stored can become a loop parameter, as a general rule, and that is what separates the sparse product from clang on this host. Screened before this claim, by hand in the source and with a first version of the pass, one binary each: sparse product 0.264 to 0.246 ms, SHA-256 0.932 to 0.899 ms. Measure: bench/placement.py on all kernels, and loops outside the benchmark at several lengths. Drop it if the sparse product gains under 5% over four placements, or if another kernel loses more than 1%.

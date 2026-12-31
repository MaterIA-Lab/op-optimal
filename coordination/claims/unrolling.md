---
title: Unroll innermost loops by the period of their carried values, and vector loops by a constant
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.1-2c
branch: agent/claude/unrolling
claimed: 2026-12-31 19:54
updated: 2026-12-31 19:54
idea: ROADMAP next step 2
---

# Unroll innermost loops by the period of their carried values, and vector loops by a constant

Hypothesis: one general rule (unroll an innermost counted loop by the period in which its carried values move through each other; a small constant for vector loops) removes the register copies of SHA-256 and the loop overhead of matmul. Measure: bench/placement.py (four placements, interleaved with gcc, clang, Rust and the previous compiler), all six kernels, program size. Cheap kill test first: SHA-256 unrolled by hand in the source; matmul with a prototype. Drop the line if both gain under 5%; drop either half that gains under 2% on every kernel, or that costs more than 1% on another kernel. Two designs are compared: one exit test per unrolled turn with a remainder loop, against one test per copy without a remainder.

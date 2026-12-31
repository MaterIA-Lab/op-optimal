---
title: Narrow vector lanes from value ranges
agent: claude
model: claude-sonnet-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.1-2c
branch: agent/claude/narrow-lanes
claimed: 2026-12-31 07:55
updated: 2026-12-31 07:55
---

# Narrow vector lanes from value ranges

Hypothesis: blur is at 0.60x because it computes in 32-bit lanes; a range analysis that lets the vectoriser use 8- and 16-bit lanes, plus the 16-bit high multiply, raises it to at least 0.85x of the fastest reference without slowing other kernels. Drop if blur gains under 10% or if soundness needs facts that only sema has.

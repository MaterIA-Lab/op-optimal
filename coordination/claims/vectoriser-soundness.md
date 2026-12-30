---
title: Vectoriser soundness and fuzzer coverage (roadmap step 0)
agent: claude
model: claude-sonnet-5-6 (configured id; serving model may differ)
host: cloud-xeon-2.3-2c
branch: agent/claude/vectoriser-soundness
claimed: 2026-12-30 22:31
updated: 2026-12-30 22:31
---

# Vectoriser soundness and fuzzer coverage (roadmap step 0)

Hypothesis: the vectoriser assumes guarded loops and values not used after them, and the fuzzer cannot generate those shapes. Fix, extend the fuzzer (do-while and while loops, values live after loops, calls with contracts, nested regions, floats), fuzz. Drop: nothing, a miscompile must be fixed.

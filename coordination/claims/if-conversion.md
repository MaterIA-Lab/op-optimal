---
title: An if inside a loop costs what select costs
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.3-2c
branch: agent/claude/if-conversion
claimed: 2027-01-01 13:57
updated: 2027-01-01 13:57
---

# An if inside a loop costs what select costs

Hypothesis: turning the branches of an innermost loop into selections, only when the result vectorises, gives loops with if the speed of select (8x on counting) and at least 1.0x the fastest of gcc, clang and Rust on most of a set of common loops with if (count, sum, clamp, filter sum, max, guarded store, && and ||, floats, bytes). Guarded loads and stores move only with a proof that does not use the condition. Measure: ns per 1,000 elements over several probabilities of the branch, interleaved, 15 rounds. Drop it if the counting loop with if stays over 1.2x the time of select, if any loop gets over 1.1x slower than before at any probability and no general cost rule avoids it, or if an unsafe read is found that the proof rule cannot exclude. The six kernels must compile to the same bytes or not be slower.

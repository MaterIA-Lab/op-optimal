---
title: Skip the work of a vector when no element needs it
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.3-2c
branch: agent/claude/skip-empty-vectors
claimed: 2027-01-01 19:55
updated: 2027-01-01 19:55
idea: 9. AI-friendly syntax: an if costs what select costs
---

# Skip the work of a vector when no element needs it

Hypothesis: testing once per vector whether any element needs the work behind a condition, and jumping over it if none does, makes loops with rare, heavy conditions at least 0.9x the best of gcc, clang and Rust (now 0.15x to 0.93x) and lets more loops be vectorised. Measure: heavy_i32, heavy_f64 and the 17 other loops of ifs.py at 0, 1, 10, 50, 100%, and chains of 1 to 48 steps at more frequencies, old and new compiler interleaved. Designs compared first in C: a test around the work in the vector loop; a vector scan that hands groups with work to the scalar loop. Drop it if a loop gets over 1.1x slower than before at any frequency and no general cost rule avoids it, or if the work cannot be told apart from the rest by a rule that is easy to check.

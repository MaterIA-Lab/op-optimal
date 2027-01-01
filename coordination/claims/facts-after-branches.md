---
title: Keep what is known after an if, a select and a break
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.3-2c
branch: agent/claude/facts-after-branches
claimed: 2027-01-01 07:54
updated: 2027-01-01 07:54
---

# Keep what is known after an if, a select and a break

Hypothesis: correct programs written with ordinary ifs are rejected because facts are dropped where branches join; keeping them as a case split checked by the same kernel makes them provable. Measure: programs written by a fresh agent from the guide and by me before the change, proved before/after, with false variants that must stay rejected; time of optimal check. Compare three designs: case split, summary facts (difference bounds), both. Drop if fewer than half of the rejected correct programs become provable, if checking an existing program takes over 1.5x as long, or if any false statement is accepted.

---
title: What a condition on an array element teaches
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.3-2c
branch: agent/claude/element-facts
claimed: 2027-01-02 02:05
updated: 2027-01-02 02:05
---

# What a condition on an array element teaches

Hypothesis: naming each element by (state of the array, index) lets conditions on a[i] prove later uses of a[i], also across stores and ifs. Measure: programs a fresh agent writes from the guide alone, accepted before and after; check time; false statements. Drop if under half of the correct programs rejected for this reason become accepted, if an existing program takes over 1.5x as long to check, or if a false statement is accepted and the design is the reason.

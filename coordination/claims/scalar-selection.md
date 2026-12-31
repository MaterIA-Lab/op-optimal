---
title: Instruction selection for scalar code
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.6-2c
branch: agent/claude/scalar-selection
claimed: 2026-12-31 11:47
updated: 2026-12-31 11:47
---

# Instruction selection for scalar code

Hypothesis: SHA-256 (0.91x) and the sparse product (0.88x) lose time to instructions a better selection avoids: separate loads, constants kept in stack slots, two branches per loop turn, left-to-right addition chains. General rules: loads folded into the instruction that uses them, 32-bit forms, andn, reassociation of wrapping and bitwise chains by depth, loop turns with one jump, short branches. Each rule is measured alone against the compiler at 31ca74a, interleaved on one pinned core. Kill: a rule that gains under 1% on every kernel and does not shrink the code is removed; the line is dropped if sha256 stays under 0.95x with all of them.

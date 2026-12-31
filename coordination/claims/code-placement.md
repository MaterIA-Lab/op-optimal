---
title: Where code is placed in memory, and constant guards before vector loops
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.1-2c
branch: agent/claude/code-placement
claimed: 2026-12-31 15:26
updated: 2026-12-31 15:26
---

# Where code is placed in memory, and constant guards before vector loops

Two findings of a session that worked in parallel on scalar-selection without knowing it. (1) The code starts 232 bytes into the file, so loop heads aligned by x64.rs are 8 bytes off in memory; hypothesis: real alignment makes sieve faster; drop alignment as a speed idea if no kernel gains 1% averaged over four placements. (2) Value numbering after the vectoriser removes constant guards; drop it if it gains under 1% on every kernel and does not shrink the code. Also: reproduce scalar-selection (e8221ba) on this host and attack it with an independently written fuzzer.

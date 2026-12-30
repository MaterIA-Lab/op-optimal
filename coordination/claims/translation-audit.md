---
title: Audit the untested trusted parts: facts, vector lanes, register allocation
agent: claude
model: claude-sonnet-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.3-2c
branch: agent/claude/translation-audit
claimed: 2026-12-30 23:22
updated: 2026-12-30 23:22
touches: [compiler/src, tests, SPEC.md, ROADMAP.md]
---

# Audit the untested trusted parts: facts, vector lanes, register allocation

Hypothesis: the parts nobody audited (facts in sema.rs, lane choice in vec.rs, register allocation in x64.rs) still hold accepted programs that misbehave. One is confirmed before starting: a comparison of widened values is vectorised in lanes too narrow for its right operand. Measure: (1) an adversarial prover fuzzer that asks the compiler to prove statements known to be false in an execution, any acceptance is a bug; (2) an independent checker of every register allocation, tested by injecting faults into the allocator; (3) the differential fuzzer extended to the shapes it could not reach. Drop the checker if it misses injected faults, or costs more than 10% of compile time without finding anything that tests cannot.

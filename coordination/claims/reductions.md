---
title: Vectorise sums and other reductions; second host for milestone 1
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.3-2c
branch: agent/claude/reductions
claimed: 2027-01-01 01:56
updated: 2027-01-01 01:56
---

# Vectorise sums and other reductions; second host for milestone 1

Hypothesis: sums, minimum/maximum and bit reductions carried round an innermost loop run at least 2x as fast at 1,000 elements when each vector copy keeps its own partial result, for integers with no change to the language (the order never matters modulo 2^n) and for floats under +~ and *~; a sum wider than its elements is fastest by adding neighbouring lanes. Measure: probe loops of several types and lengths at four code placements, against the previous compiler and gcc, clang and Rust (C with -fassociative-math for the float forms). Drop a form that gains under 10% at 1,000 elements, and all of it if a kernel of the benchmark loses over 1% or loops of up to 20 elements lose over 10%. First: bench/placement.py on this host, which confirms or refutes milestone 1 here.

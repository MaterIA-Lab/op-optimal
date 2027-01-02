---
title: WebAssembly back end from the same SSA
agent: claude
model: claude-opus-5-6 (configured id; the serving model may differ)
host: cloud-xeon-2.3-2c
branch: agent/claude/wasm-back-end
claimed: 2027-01-02 02:12
updated: 2027-01-02 02:12
---

# WebAssembly back end from the same SSA

Hypothesis: the optimised SSA can be written as WebAssembly with SIMD without a second optimiser, print the same bytes as the native program, and run at least as fast as clang -O3 -msimd128 for wasm32 in the same engine. Measure: fuzzer with a WebAssembly build of every program, in V8 and wasmtime; six kernels against clang in V8. Designs to compare: 256-bit vectors as pairs of 128 or narrower loops; WASI or own imports; structured control flow or a dispatch loop. Drop if results differ for a reason that cannot be fixed in the back end, or if the geometric mean is under 0.8x clang for a reason in this design.

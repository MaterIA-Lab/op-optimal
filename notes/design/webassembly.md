---
author: agent:claude
date: 2027-01-02
status: decided
---

# WebAssembly from the same SSA

`optimal build FILE.opt --target=wasm32` writes a module. Everything up to the optimised SSA is shared with
x86-64; `compiler/src/wasm.rs` replaces `x64.rs`, `regcheck.rs` and `elf.rs`.

## Hypothesis and kill test (written first, in the claim)

The optimised SSA can be written as WebAssembly with SIMD without a second optimiser, print the same bytes as
the native program, and run at least as fast as `clang -O3 -msimd128` in the same engine. Drop it if results
differ for a reason the back end cannot fix, or if the geometric mean is under 0.8× clang because of this design.

## Designs compared

### Vectors: pairs of 128 bits (chosen), or loops made for 128 bits

WebAssembly has vectors of 16 bytes; our SSA has vectors of 32.

| | Pairs | A vectoriser with a width |
|---|---|---|
| Code | each vector operation is written twice | every cost rule and lane table gets a second case |
| Testing | one vectoriser, tested natively and in Node | two |
| Float sums with `+~` | **same order, same digits on both targets** | another order: native and browser differ |
| Operations that cross halves | joining, widening, narrowing: 3 places | none |
| Cost | loops of under 32 bytes stay scalar; more live values | none |

The third row decides it. Milestone 2 asks for identical pixels from one source, and a program that uses `+~`
could not promise that with a second width. This also answers the question left open by
[reductions](reductions.md): float sums have one order, that of the 32-byte vector, on every target.

Not measured: how much a vectoriser made for 128 bits would gain on loops of 16 to 31 bytes.

### Control flow: from the dominator tree (chosen), or a dispatch loop

WebAssembly has no jumps, only nested blocks and loops. A loop around a `switch` on the next block takes any
graph, but an engine cannot see the loops in it. The dominator-tree method (Ramsey, *Beyond Relooper*, 2022)
gives nested loops for every graph in which each loop has one entry. Ours always has: the language has no
`goto`. If a pass broke that, the compiler would stop with `E-INTERNAL` and write nothing.

Changed against the paper: what follows a loop is written after it, not inside. In the paper's method the code
after a loop hangs from a block of the loop and ends up inside it.

### The host: WASI preview 1 (chosen), or our own imports

The module imports at most `fd_write`, `fd_read`, `clock_time_get` and `proc_exit`, and only those it uses. It
runs unchanged in Node and wasmtime. In a browser someone must provide them: [`web/optimal.mjs`](../../web/optimal.mjs),
about 50 lines. Imports of our own would need the same file, and no other host would run the module.

### Integers: 32 bits where they are enough

The SSA keeps integers extended to 64 bits. A pass finds which values 32 bits can hold, with their sign, with
zeros, or both (`bits_of`), going round loops until nothing changes. Those get 32-bit locals and operations.
Addresses are 32 bits, so this saves most conversions.

## Two things an engine changes

- **Inlining can make a program slower.** V8 compiles each function quickly and badly first, then well, but it
  cannot replace a function that is running. We inlined the kernels into `main`, which runs once, so they stayed
  in the bad code: SHA-256 took 4.4 ms instead of 0.84. Now a function with a loop is not inlined into code that
  runs once (`stuck` in `opt.rs`, only for this target). **A loop written directly in `main` still has the
  problem.** Moving such loops into functions of their own is the next step.
- **Division by a constant stays a division.** x86 code multiplies and takes the upper half of 128 bits, which
  WebAssembly cannot express. V8 does the same thing itself.

## Offsets without a proof

An engine adds a constant to an address for free, but the sum does not wrap: if the rest of the address were
negative, the access would fail. `a[i + 3]` with the 3 as an offset needs `address of a + 4 i >= 0`, and `i` may
be -3. No array begins before address 1024, and only constants of up to 1024 bytes become offsets. The element
is inside its array, so the address without the constant is at least 0. The matrix product gained 10%.

## What has to be trusted

The engine checks the types of the module and the bounds of its memory as a whole, so a bug here can give a
wrong result but not harm the host. Nothing checks that the module computes what the SSA says. Tests that attack
this: every program of `tests/fuzz.py` has a third build that runs in Node, all tests and the guide's programs
run as WebAssembly with two settings and two hosts, and `tests/mutants.py` has 25 faults named `wasm:`, all caught.

The fuzzer found one bug in the first version (25 of 1,500 programs failed): shifts by more than the width of a lane, which x86 turns into
zeros and WebAssembly takes modulo the width.

## Differences from x86-64 that a program can see

- Memory: under 4 GiB in total instead of 64 GiB. More is the same trap, `out of memory`.
- The bits of a NaN (`bits(x)` when `x` is a NaN) depend on the processor and the engine.
- The numbers of system errors: always negative, but those of WASI.
- `wasmtime` refuses exit codes of 126 and more. Node and our host accept 0 to 255. A trap is 101 everywhere.

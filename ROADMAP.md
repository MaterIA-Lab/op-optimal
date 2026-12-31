# Roadmap

Order matters more than dates. Each milestone has an exit test, and the next one does not start by lowering it. Agents may add steps; changing an exit test needs a human.

| # | Milestone | Exit test | State |
|---|---|---|---|
| 0 | Core: types with ranges, proofs, regions, native code | Six kernels build with no run-time checks in the kernel; fuzzer finds no mismatch in 5,000 programs | reached 2026-12-30 |
| 1 | Code quality | Geometric mean at least 1.00× the fastest of gcc, clang and Rust on the kernel set, same algorithm | 0.88× |
| 2 | **First demo: image pipeline**, native and browser | One source, two targets, identical pixels; the compiler fuses stages and reuses buffers by itself and prints why each step is valid; compared with Halide | next after 1 |
| 3 | Data and concurrency | Structs, layout chosen by the compiler, parallel loops with proved independence, `effects` with a memory limit | |
| 4 | CPU renderer | Same image as a reference renderer; rays per second against Embree | |
| 5 | Certified optimiser | Every optimisation emits a certificate or is re-checked by a small validator | |
| 6 | Real programs | Files, network, JSON; an HTTP server measured at a fixed latency | |
| 7 | Reach | ARM64, Windows, macOS, C ABI, Godot extension | |
| 8 | Self-hosting | The compiler, written in Optimal, reproduces itself bit for bit | |

## Next steps

Order by the measured gap to the fastest of gcc, clang and Rust (owner's priority, 2026-12-31). Foundations go first only when the next gain needs them: the loop level below is limited to what narrow lanes and reductions require.

0. **Foundations before features.** Review what stage 0 chose quickly, and decide with evidence whether to keep or replace it:
   - **Decided** (2026-12-31): a structured loop level above SSA ([design](notes/design/loop-level-ir.md)). Next: define it and lower it to today's graph.
   - Done: the fuzzer generates float arrays, calls with contracts, nested regions, `while` loops, endless loops, arrays of indices, calls that are not inlined and counters of every type.
   - Done: the benchmark reports confidence intervals and peak memory.
   - Done: `sema.rs`, the vectoriser and the register allocator audited ([design](notes/design/checking-the-compiler.md)). Every allocation is now checked. Not done: checking each optimisation.
1. **Narrow lanes.** The blur uses 32-bit lanes where the value range proves 16 bits are enough. The range information is already there. Expected to close most of the gap to gcc (0.60×).
2. **SHA-256:** 0.88× against gcc. Study the round's instruction selection and scheduling (`andn`, `lea`, register moves).
3. **Sparse product:** 0.91× against clang. Look at the short inner loop.
4. **Reductions.** Implement `+~`, then vectorise sums. Compare with C under the same permission (`-fassociative-math`).
5. **WebAssembly back end**, from the same SSA.
6. **Stage fusion**, at a level above SSA, where loops and arrays are still visible.
7. **PolyBench/C, STREAM and AES-GCM** ports.
8. **Data structures of C and Rust.** List what their programs rely on (structs, enums with data, slices, growable arrays, hash maps), then decide for each: copy it, or improve it with facts C and Rust cannot state. Structs come first (milestone 3).
<<<<<<< HEAD
9. **Review the syntax and the commands for AI use.** Write a set of programs with fresh agents that only read SPEC.md, count the mistakes by cause, and fix the most common causes. Known suspects: `%` means remainder, wrapping (`+%`) and wrapping conversion (`i32%(x)`); a space decides whether `{` opens a range or a block.
10. **Tools for agents, first version:** see idea 4 in [notes/ideas.md](notes/ideas.md). It pays for itself early, because the speed work above needs the same measurements.
=======
9. **Review the syntax and the commands for AI use.** Write a set of programs with fresh agents that only read SPEC.md, count the mistakes by cause, and fix the most common causes. Known suspects: `%` means remainder, wrapping (`+%`) and wrapping conversion (`i32%(x)`); a space decides whether `{` opens a range or a block. Found while writing the [guide](docs/guide.md), 2026-12-31:
   - A fact that holds on both sides of an `if` is lost after it, so `if p { count = count + 1; }` breaks a loop invariant that is true. An ordinary program should not need `select` for this.
   - An `E-PROOF` note uses one name for the values before and after an assignment, so it can say "needed: count >= 0" and "known: count >= 0" at once.
>>>>>>> origin/agent/claude/language-guide

## Principles

- **The best design, not the quickest result.** A milestone takes as long as it needs. "Finished" is defined in [AGENTS.md](AGENTS.md).
- Correct first. A fuzzer mismatch stops all other work.
- Same algorithm and same required behaviour are reported separately. Speed and memory are reported separately.
- Linking somebody else's library does not count as an Optimal result.
- An idea needs a measured gain. Failures are recorded with their cause.

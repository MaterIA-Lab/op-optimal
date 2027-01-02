# Roadmap

Order matters more than dates. Each milestone has an exit test, and the next one does not start by lowering it. Agents may add steps; changing an exit test needs a human.

[`roadmap.json`](roadmap.json) holds the same milestones with the conditions of each exit test and the runs that show them. The project's page on the [website](https://openprototypes.materiacore.com/projects/optimal) is drawn from it, so keep both in step: `scripts/build_progress.py --check` compares them.

| # | Milestone | Exit test | State |
|---|---|---|---|
| 0 | Core: types with ranges, proofs, regions, native code | Six kernels build with no run-time checks in the kernel; fuzzer finds no mismatch in 5,000 programs | reached 2026-12-30 |
| 1 | Code quality | Geometric mean at least 1.00× the fastest of gcc, clang and Rust on the kernel set, same algorithm | met on two shared hosts, not on a dedicated machine: 1.065× [1.058, 1.072] on `cloud-xeon-2.1-2c` and 1.069× [1.067, 1.071] on `cloud-xeon-2.3-2c`, with every kernel at 0.95× or more (the floor of [GOAL.md](GOAL.md) is 0.90×). On `cloud-xeon-2.6-2c`, two changes earlier: 1.01× [1.00, 1.01], with matmul (0.88×) under the floor |
| 2 | **First demo: image pipeline**, native and browser | One source, two targets, identical pixels; the compiler fuses stages and reuses buffers by itself and prints why each step is valid; compared with Halide | next after 1. Fusion and small buffers, with the reasons printed: done ([run](runs/2027-01-02-stage-fusion/)) |
| 3 | Data and concurrency | Structs, layout chosen by the compiler, parallel loops with proved independence, `effects` with a memory limit | |
| 4 | CPU renderer | Same image as a reference renderer; rays per second against Embree | |
| 5 | Certified optimiser | Every optimisation emits a certificate or is re-checked by a small validator | |
| 6 | Real programs | Files, network, JSON; an HTTP server measured at a fixed latency | |
| 7 | Reach | ARM64, Windows, macOS, C ABI, Godot extension | |
| 8 | Self-hosting | The compiler, written in Optimal, reproduces itself bit for bit | |

## Next steps

Order by the measured gap to the fastest of gcc, clang and Rust (owner's priority, 2026-12-31). Foundations go first only when the next gain needs them: the loop level below is limited to what narrow lanes and reductions require.

0. **Foundations before features.** Review what stage 0 chose quickly, and decide with evidence whether to keep or replace it:
   - **Changed** (2027-01-02): the structured loop level above SSA ([design](notes/design/loop-level-ir.md)) was decided on 2026-12-31 mainly for fusion, which did not need it ([why](notes/design/stage-fusion.md)). Not planned until interchange or layout needs it.
   - Done: the fuzzer generates float arrays, calls with contracts, nested regions, `while` loops, endless loops, arrays of indices, calls that are not inlined and counters of every type.
   - Done: the benchmark reports confidence intervals and peak memory.
   - Done: `sema.rs`, the vectoriser and the register allocator audited ([design](notes/design/checking-the-compiler.md)). Every allocation is now checked. Not done: checking each optimisation.
1. Done (2026-12-31): **narrow lanes** ([design](notes/design/narrow-lanes.md)). Blur went from 0.60× to 1.32× of the fastest reference on one host. Left: ranges from range types, division by a constant in vectors.
2. Done (2026-12-31): **unrolling of vector loops** ([design](notes/design/unrolling.md)). Matmul went from 0.95× to 1.20× on one host. By the rotation period, for SHA-256: tried and dropped, 4.5% slower. Left: scalar loops, which gain up to 2.65× at 16 to 37 turns and lose a quarter or more at 3.
3. Done (2026-12-31): **values handed from one turn to a later one** ([design](notes/design/carried-values.md)). Sparse product from 0.89× to 0.96×, SHA-256 from 0.99× to 1.04×.
   **Confirm milestone 1:** done on a second shared host (2027-01-01). Left: `cloud-xeon-2.6-2c`, where matmul was the weak one, and a dedicated machine.
   **Sieve:** 0.89× against Rust on one host, 0.97× on another. Its time moves by up to 8% with where the code is placed, and aligning loops does not help (done 2026-12-31, [measurements](runs/2026-12-31-code-placement/)). Compare with `bench/placement.py`, never with one binary. Next: the crossing loop.
4. Done (2027-01-01): **reductions** ([design](notes/design/reductions.md)). Sums, counts, extremes and bit combinations of integers, and `+~` and `*~` on floats: 3.9 to 27× as fast as before at 1,000 elements, 0.91 to 6.9× the fastest reference. Left: sums through an index, which the sparse product needs (with `+~`); conversions inside a sum, such as `f32` elements into an `f64`; float `min` and `max`; (the order of float sums is now fixed: that of the 32-byte vector, on every target).
5. Done (2027-01-02): **WebAssembly back end**, from the same SSA ([design](notes/design/webassembly.md)). In Node, 1.41× the speed of clang's WebAssembly over the six kernels, 1.09× without blur, 0.96× at worst; 1.26 times the native time. Float sums have one order on every target. Done the same day: **loops that run once reach the engine's good code** ([design](notes/design/hand-back.md)), 2.0× as fast on average over 16 programs written directly in `main` or in a function called once. Left: functions that a page can call with its own arrays, whose first call has the same problem; threads (milestone 3).
6. Done (2027-01-02): **stage fusion** ([design](notes/design/stage-fusion.md)), on the syntax tree, with the order proved by the language's own checker. 12 programs by a fresh agent 1.21× as fast at 1920×1080 with 2.7 times less memory. Next, for the demo: **the comparison with Halide** (it installs with pip), then functions that a page can call. Left: stages with another number of rows (half size); arrays allocated outside the block, as before a loop over frames; joining inner loops, so that no row is stored between two stages.
7. **PolyBench/C, STREAM and AES-GCM** ports.
8. **Data structures of C and Rust.** List what their programs rely on (structs, enums with data, slices, growable arrays, hash maps), then decide for each: copy it, or improve it with facts C and Rust cannot state. Structs come first (milestone 3).
9. **Review the syntax and the commands for AI use.** Write a set of programs with fresh agents that only read SPEC.md, count the mistakes by cause, and fix the most common causes. Known suspects: `%` means remainder, wrapping (`+%`) and wrapping conversion (`i32%(x)`); a space decides whether `{` opens a range or a block. Found while writing the [guide](docs/guide.md), 2026-12-31:
   - Done (2027-01-01): **what is known after a branch** ([design](notes/design/facts-after-branches.md)). Of 24 programs by a fresh agent, 11 correct ones were rejected because facts were lost after an `if`; now all 11 are accepted. Messages name the case that fails and tell earlier values of a variable apart.
   - Left from those 24 programs: three forgot `effects alloc`, which `print_i64` needs. A condition on an array element (`if a[i] < n { b[a[i]] = 1; }`) still teaches nothing: the element needs a name. Checked with a fresh agent and **dropped** (2027-01-02): 0 of 24 programs needed it ([run](runs/2027-01-02-element-facts/)). What they did need: a loop that validated an array cannot say so to a later loop, so three of them test the same data twice.
   - Mistakes made while writing tests, 2027-01-01: `u64(a[i])` of an `i32` whose sign is not known, and `a[3] + 90` that could overflow. Both were reported clearly.
   - Done (2027-01-01): **an `if` in a loop costs what `select` costs** ([design](notes/design/if-conversion.md)). Loops with `if`, `&&`, `||` and `continue` become vector loops when that is estimated to pay: 2.7 to 84× as fast as before at 1,000 elements on 16 of 19 common loops, 12 of them faster than the best of gcc, clang and Rust. Guarded loads and stores move only with a proof that does not use the condition. Left: the position of the largest element; conditions on the counter; `break`.
   - Done (2027-01-01): **a vector in which no element needs the work jumps over it** ([design](notes/design/skip-empty-vectors.md)). 25 loops with much work behind a condition are 1.2 to 29× as fast as before on new data, at every share of elements; on small arrays repeated, up to 1.4× slower for `f64` square roots and up to 2× in regular patterns. Left: **hand a group that has work to the scalar loop**, which would avoid most of those losses and serve loops that no vector can do; a way to say that a condition rarely holds, which gcc guesses and we do not (up to 8× at 0%).
   - Mistakes made while writing tests, later on 2027-01-01: dividing by `b[i]` behind `if b[i] > 0`, adding to `a[i]` behind `if a[i] < k` (three times: the element needs a name), and `i64(bits(x))` where `i64%` is needed. All reported clearly.
   - Mistake made while writing tests, in the evening of 2027-01-01: counting with `good = good + 1`, six times in one program. The error names the fix; the counter needs `+%`, or a range that proves it fits.
   - Done (2027-01-02): **constants can be computed.** 10 of 12 programs by a fresh agent began with `const N: i64 = W * H;`, which was an error. Left from the same programs: `bits` of an `f32`.
   - Mistakes made while writing tests and benchmarks, 2027-01-02: `print_str` (it is `print(_, "...")`), `bits` of an `f32`, `~x` (it is `x ^ 4294967295`), `-v` without a proof that `v` is not the smallest number, and `for i in 18446744073709551500..18446744073709551615`, where both numbers are taken for `i64`. All reported; only the last message hides the fix (give the first number a type with `let`).
10. **Tools for agents, first version:** see idea 4 in [notes/ideas.md](notes/ideas.md). It pays for itself early, because the speed work above needs the same measurements.
11. **Compile time.** An expression of 1,000 terms with 2,000 loads takes 18 s to build (before and after the 2026-12-31 selection work). Find which step is quadratic.

## Principles

- **The best design, not the quickest result.** A milestone takes as long as it needs. "Finished" is defined in [AGENTS.md](AGENTS.md).
- Correct first. A fuzzer mismatch stops all other work.
- Same algorithm and same required behaviour are reported separately. Speed and memory are reported separately.
- Linking somebody else's library does not count as an Optimal result.
- An idea needs a measured gain. Failures are recorded with their cause.

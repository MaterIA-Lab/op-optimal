# Progress

A living summary of what has been tried and what was learned, written for people. The detailed, agent-oriented state is in [notes/agent-brief.md](notes/agent-brief.md). The final summary will go in [SUMMARY.md](SUMMARY.md) when the project closes.

_Last updated: 2026-12-30._

## Where we are

A review on 31 December found **three memory-safety bugs** in the optimiser: programs the compiler had accepted could write or read outside their arrays. All three are fixed ([details](runs/2026-12-31-vectoriser-soundness/)). The safety claim rests on tests and review, not on a proof of the compiler.

There is a working compiler. It turns Optimal programs into small Linux programs (the image blur is 2.5 KB) without any other tool underneath. On six small tests it reaches **0.88×** the speed of the fastest of gcc, clang and Rust. So it is not faster than them yet. It is level with Rust written in its safe subset.

## What works so far

- **Safety without checks, on these tests.** In all six kernels the compiler proved every array access and every arithmetic operation, so no safety check is left. SHA-256 also gives the official NIST answer for "abc".
- **Using that knowledge.** Loops are vectorised without first testing whether arrays overlap, because the language already rules it out. The matrix product is level with gcc (1.02×, within noise).
- **Finding our own bugs.** A program generator compares the compiler with a separate, simple interpreter. It found several real bugs on the first day. It could not reach three others, because it only wrote very simple loops; it now writes many more shapes, and the last 36,000 programs matched. It still never writes a loop that does not end.

## What does not work

- **Image blur is slower (0.60× to 0.61× on two machines).** gcc handles twice as many pixels per instruction. Optimal has the information to do the same but does not use it yet.
- **SHA-256 (0.88×) and the sparse product (0.91×)** are behind the best reference.
- **"Proved" has limits.** Proofs are re-checked by a small independent program, but the rest of the compiler still has to be trusted.
- **Missing:** structs, threads, the browser, network, sums in vector form, any system other than Linux on x86-64.

## What comes next

First, a clearer internal picture of loops inside the compiler ([why](notes/design/loop-level-ir.md)). Then close the speed gap, then build the first demo: an image pipeline from one source for both native and browser. See [ROADMAP.md](ROADMAP.md).

## All experiments

Generated from the run logs by `scripts/build_progress.py`. Newest first.

<!-- RUNS:START -->
3 runs: 1 promising, 2 diagnostic.

| Date | Run | Verdict | Result | What we learned |
|---|---|---|---|---|
| 2026-12-31 00:30 | [Three memory-safety bugs in the optimiser, and a fuzzer that can find them](runs/2026-12-31-vectoriser-soundness/) | 🔎 diagnostic | 3 bugs fixed; 36,000 fuzzed programs with no mismatch afterwards | The compiler accepted programs that wrote or read outside their arrays, or printed wrong values, because of three optimiser bugs. All are fixed with tests, at no measurable speed cost. The earlier claim that the random-program tests matched was true but those tests could not reach these cases. |
| 2026-12-30 21:48 | [AVX2 loops and rotations](runs/2026-12-30-simd-and-rotations/) | 🟡 promising | 0.88× overall, 0.60× to 1.02× per kernel | A small vectoriser and rotate recognition raise Optimal from 0.51× to 0.88× the speed of the fastest C or Rust on six kernels. It is level with safe Rust overall and still behind gcc. |
| 2026-12-30 21:45 | [First working compiler, before vectorisation](runs/2026-12-30-scalar-baseline/) | 🔎 diagnostic | 0.51× | The first Optimal compiler builds six kernels with no run-time checks, but its code runs at 0.51× the speed of the fastest C or Rust, because it uses no SIMD and no rotate instruction. |
<!-- RUNS:END -->

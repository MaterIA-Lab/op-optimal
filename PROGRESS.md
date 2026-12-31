# Progress

A living summary of what has been tried and what was learned, written for people. The detailed, agent-oriented state is in [notes/agent-brief.md](notes/agent-brief.md). The final summary will go in [SUMMARY.md](SUMMARY.md) when the project closes.

_Last updated: 2026-12-31._

## Where we are

A review on 31 December found **three memory-safety bugs** in the optimiser: programs the compiler had accepted could write or read outside their arrays. All three are fixed ([details](runs/2026-12-31-vectoriser-soundness/)). The safety claim rests on tests and review, not on a proof of the compiler.

A second review the same day went through the parts nobody had checked. It found three more bugs, none of them in the proofs: one gave wrong results, one crashed programs with more than about 500 parameters, one crashed the compiler ([details](runs/2026-12-31-translation-audit/)). All are fixed. Hours later one of the new tests found a seventh, in a part we had just called clean: an assignment made in both branches of an `if` could be lost ([details](runs/2026-12-31-lost-assignment/)). It is fixed too. An eighth came with the new instruction rules and was in the published compiler for about two and a half hours: some 64-bit results lost their upper half ([details](runs/2026-12-31-constant-type/)). Two independently written test generators, run together, found it.

There is a working compiler. It turns Optimal programs into small Linux programs (the image blur is 2.4 KB) without any other tool underneath. On six small tests it is **slightly ahead on average** of the fastest of gcc, clang and Rust: 1.065× in the latest measurement, on one machine. It is faster on the image blur (1.29×), the matrix product (1.20×) and SHA-256 (1.04×), equal on following pointers (1.00×), and slower on the sparse product (0.96×) and the prime sieve (0.95×). The goal asks for an average of at least 1.00× and no test under 0.90×. **This is the first measurement that meets both, but it is one shared machine.** It needs a second machine and a dedicated one before we call it met.

**The machine matters.** The version before the two latest changes was measured on two processors: 1.01× on average on one, where the matrix product (0.88×) was the slowest, and 1.00× on the other, where the sparse product (0.88×) was. Those two changes have only been measured on the second.

## What works so far

- **Safety without checks, on these tests.** In all six kernels the compiler proved every array access and every arithmetic operation, so no safety check is left. SHA-256 also gives the official NIST answer for "abc".
- **Narrow arithmetic.** When the compiler can show that 8 or 16 bits are enough, it handles two or four times as many values per instruction. This took the image blur from 1.10 to 0.50 ms; the best C version takes 0.66 ms ([details](runs/2026-12-31-narrow-lanes/)).
- **Better instructions.** The compiler now orders long chains of additions and bit operations so that the number that arrives last is used last, and picks shorter instructions. SHA-256 takes 1.02 ms instead of 1.26; gcc takes 0.97. The other tests did not get faster, but five of the six programs are 6 to 7% smaller ([details](runs/2026-12-31-scalar-selection/)). Dropping filler that turned out to be useless made them another 11% smaller ([details](runs/2026-12-31-code-placement/)).
- **Using that knowledge.** Loops are vectorised without first testing whether arrays overlap, because the language already rules it out. 
- **Four turns between two questions.** Small vector loops now repeat their work four times before asking whether to go on. The matrix product takes 2.47 ms instead of 3.13; the best reference takes 2.97. Small loops outside our tests gain up to 2.3× if the data fits in the fastest memory; very short ones lose up to 8% ([details](runs/2026-12-31-unrolling/)).
- **Not reading twice.** If one turn of a loop has a value that a later turn needs, the compiler keeps it instead of going back to memory. The sparse product runs 1.08 times and SHA-256 1.05 times as fast; loops outside our tests that build on their previous result, such as running totals, 1.5 to 4.2 times from 16 steps on ([details](runs/2026-12-31-carried-values/)).
- **Finding our own bugs.** A program generator compares the compiler with a separate, simple interpreter. It found several real bugs on the first day. It could not reach three others, because it only wrote very simple loops; it now writes many more shapes, loops that never end included, and the last 12,000 programs matched. Its arrays were too short to test the newest loops, so we made them longer.
- **The compiler checks itself more.** It retraces where every number is kept in the processor, for every program, and writes nothing if one is out of place. A second generator tries to make it prove false statements: it found one real bug, and since the fix none of 556,887 was accepted. We also broke the compiler on purpose in 97 places, and the tests noticed every one. We chose those places ourselves, so that is not a guarantee.

## What does not work

- **The prime sieve (0.95×) and the sparse product (0.96×)** are a little behind the best reference on the latest machine. On another one the matrix product was, before the latest change.
- **Removing copies from SHA-256.** Four rounds per turn make it unnecessary to move its numbers around, but the program got 4.5% slower: this processor makes those moves for free. Dropped ([measurements](runs/2026-12-31-unrolling/)).
- **Three ideas for instructions that gave nothing** were removed: one jump per loop turn instead of two, delaying a different copy, and moving each value next to its use ([measurements](runs/2026-12-31-scalar-selection/)).
- **Aligning loops in memory** does not make our tests faster, although it is common practice. We also found that ours were never aligned, contrary to what we had written ([measurements](runs/2026-12-31-code-placement/)).
- **"Proved" has limits.** Proofs and the use of registers are re-checked by small independent programs, but the optimisations and the rest of the compiler still have to be trusted.
- **Missing:** structs, threads, the browser, network, sums in vector form, any system other than Linux on x86-64.

## What comes next

Confirm the speed on a second machine and on a dedicated one. Then build the first demo: an image pipeline from one source for both native and browser. See [ROADMAP.md](ROADMAP.md).

## All experiments

Generated from the run logs by `scripts/build_progress.py`. Newest first.

<!-- RUNS:START -->
11 runs: 5 promising, 6 diagnostic.

| Date | Run | Verdict | Result | What we learned |
|---|---|---|---|---|
| 2026-12-31 22:42 | [Do not read again what the last turn already had](runs/2026-12-31-carried-values/) | 🟡 promising | 1.065× overall (before 1.043×), 0.95× to 1.29× per kernel; sparse product 0.96× (before 0.89×), SHA-256 1.04× (before 0.99×) | The compiler now keeps a value that one turn of a loop reads or writes if a later turn needs it again. The sparse product runs 1.08 times and SHA-256 1.05 times as fast, and the average over six tests is 1.065× the fastest of gcc, clang and Rust. For the first time no test is under the 0.90× floor of the goal, but on one shared machine only. |
| 2026-12-31 21:15 | [Repeating the body of a loop, and copies that cost nothing](runs/2026-12-31-unrolling/) | 🟡 promising | matrix product 1.20× (before 0.95×); 1.040× overall (before 1.000×), 0.88× to 1.28× per kernel | Repeating small vector loops four times between two tests makes the matrix product 1.27 times as fast (3.13 to 2.47 ms) and the average over six tests 1.04× the fastest of gcc, clang and Rust, on one machine. The same idea made SHA-256 4.5% slower and was dropped there, because the copies it removes cost nothing on this processor. The sparse product, at 0.88×, is the only test under the 0.90× floor. |
| 2026-12-31 17:00 | [Does it matter where the code is placed in memory?](runs/2026-12-31-code-placement/) | 🔎 diagnostic | same speed (1.001× the previous compiler), programs 11% smaller; SHA-256 1.19× reproduced | Loops were never aligned in memory as we believed, and aligning them for real makes nothing faster. Removing the alignment makes the six test programs 11% smaller at the same speed. A second machine also confirms the faster SHA-256 of the previous run. |
| 2026-12-31 16:20 | [Wrong 64-bit results after reordering a chain with constants](runs/2026-12-31-constant-type/) | 🔎 diagnostic | 1 bug fixed; 12,000 fuzzed programs with no mismatch afterwards | The compiler merged a few hours earlier could lose the upper half of a 64-bit number when a program mixed 32-bit values and constants with "exclusive or". Two of 12,000 random programs showed it. It is fixed, with a test that fails without the fix. |
| 2026-12-31 13:30 | [Choosing better instructions, one rule at a time](runs/2026-12-31-scalar-selection/) | 🟡 promising | SHA-256 0.95× (before 0.77×); 1.010× overall (before 0.974×), 0.88× to 1.30× per kernel | Six general rules for choosing and ordering instructions make SHA-256 1.24 times as fast as before (1.26 to 1.02 ms) and five of the six test programs 6 to 7% smaller. SHA-256 is still 5% slower than gcc, and the other five tests did not get faster. Three more rules gave nothing and were removed. |
| 2026-12-31 10:30 | [Computing in 8 and 16 bits when that is enough](runs/2026-12-31-narrow-lanes/) | 🟡 promising | 1.000× overall (before 0.880×), 0.88× to 1.32× per kernel | The compiler now works out when 8 or 16 bits give identical results and handles two or four times as many values per instruction. Image blur goes from 1.10 to 0.50 ms, and the average over six tests reaches 1.00× the fastest of gcc, clang and Rust, on one machine. Three tests are still slower than the best reference. |
| 2026-12-31 08:30 | [An assignment lost after an if, found by the new false-statement test](runs/2026-12-31-lost-assignment/) | 🔎 diagnostic | 1 bug fixed; 0 of 556,887 false statements accepted afterwards | When both branches of an if gave a variable the same new value, the compiler kept the old one, so correct programs printed wrong results. The test that asks for proofs of false statements found it in the automatic checks, hours after we wrote that this part had no wrong fact. It is fixed. |
| 2026-12-31 01:30 | [Checking the parts of the compiler that nothing proved](runs/2026-12-31-translation-audit/) | 🔎 diagnostic | 3 bugs fixed; 0 of 185,425 false statements accepted; 56 of 56 injected faults caught | An audit found three more compiler bugs, one that printed wrong results, one that crashed programs with over 500 parameters and one that crashed the compiler. All are fixed. The compiler now checks its own use of registers in every program, and two new test tools attack what it believes. None of 185,425 false statements was accepted as proved. |
| 2026-12-31 00:30 | [Three memory-safety bugs in the optimiser, and a fuzzer that can find them](runs/2026-12-31-vectoriser-soundness/) | 🔎 diagnostic | 3 bugs fixed; 36,000 fuzzed programs with no mismatch afterwards | The compiler accepted programs that wrote or read outside their arrays, or printed wrong values, because of three optimiser bugs. All are fixed with tests, at no measurable speed cost. The earlier claim that the random-program tests matched was true but those tests could not reach these cases. |
| 2026-12-30 21:48 | [AVX2 loops and rotations](runs/2026-12-30-simd-and-rotations/) | 🟡 promising | 0.88× overall, 0.60× to 1.02× per kernel | A small vectoriser and rotate recognition raise Optimal from 0.51× to 0.88× the speed of the fastest C or Rust on six kernels. It is level with safe Rust overall and still behind gcc. |
| 2026-12-30 21:45 | [First working compiler, before vectorisation](runs/2026-12-30-scalar-baseline/) | 🔎 diagnostic | 0.51× | The first Optimal compiler builds six kernels with no run-time checks, but its code runs at 0.51× the speed of the fastest C or Rust, because it uses no SIMD and no rotate instruction. |
<!-- RUNS:END -->

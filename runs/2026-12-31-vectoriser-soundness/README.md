---
title: Three memory-safety bugs in the optimiser, and a fuzzer that can find them
date: 2026-12-31 00:30
verdict: diagnostic
milestone: 0
summary: The compiler accepted programs that wrote or read outside their arrays, or printed wrong values, because of three optimiser bugs. All are fixed with tests, at no measurable speed cost. The earlier claim that the random-program tests matched was true but those tests could not reach these cases.
model: claude-sonnet-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: 3 bugs fixed; 36,000 fuzzed programs with no mismatch afterwards
baseline: the compiler at adae184
closes: [loop guard assumption, live-out values in vector loops, load hoisting over endless loops]
opens: [structured loop level above SSA, then narrow lanes]
cost: not captured
how: The compiler rearranges loops to make them faster. Each rearrangement relies on facts about the loop, such as whether it runs at all and whether it ever ends. Three of these facts were assumed instead of checked.
compared_with: The same compiler before the fixes, and an independent interpreter of random programs written in Python. Speed was timed against C (gcc and clang) and safe Rust on six kernels.
faster_where: Nothing got faster or slower. Before and after the fixes Optimal ran at 0.857× the fastest of gcc, clang and Rust (geometric mean, six kernels, 15 rounds, one shared cloud machine).
title_es: Tres fallos de seguridad de memoria en el optimizador, y un probador que ya los encuentra
result_es: 3 fallos de seguridad corregidos. 36.000 programas aleatorios sin discrepancias después.
how_es: El compilador reorganiza los bucles para que vayan más rápido. Cada cambio se apoya en hechos sobre el bucle, como si llega a ejecutarse o si termina alguna vez. Tres de esos hechos se daban por supuestos sin comprobarlos.
compared_with_es: El mismo compilador antes de los arreglos y un intérprete independiente, escrito en Python, de programas generados al azar. La velocidad se midió frente a C (gcc y clang) y Rust seguro en seis programas pequeños.
faster_where_es: Nada fue más rápido ni más lento. Antes y después de los arreglos, Optimal rindió 0,857× frente al más rápido de gcc, clang y Rust (media geométrica, seis programas, 15 rondas, una máquina en la nube compartida).
---

# Three memory-safety bugs in the optimiser

Work on step 0 of the roadmap (foundations). Reading the loop passes turned up the first bug before anything new was built.

## The bugs

All three were in programs the compiler accepted with **no run-time check**.

| # | Pass | Cause | Effect | Test |
|---|---|---|---|---|
| 1 | vectoriser | assumed every loop is entered only when `i < bound`; `while true ... break` tests at the bottom, and `bound - i` compared unsigned is huge when negative | wrote past the array into the next one | `tests/run/vector_exits.opt` |
| 2 | vectoriser | values computed in the loop and read after it were not defined when the vector loop did all the iterations | `for i in 0..64 { b[i] = a[i]; last = a[i]; }` left `last` = 0 instead of 64 | same |
| 3 | loop-invariant motion | moved a load above an inner loop, although its bounds proof rested on that loop having ended | read far outside the array; segmentation fault in a program that should loop for ever | `tests/run/endless.opt` |

Both new tests fail on the compiler at `adae184` (wrong output, segmentation fault).

## Fixes

- The vector loop is entered only if `i < bound` and at least one full vector remains.
- A loop whose values other than the counter are read outside it is not vectorised; the counter is handed over through a new exit block.
- Loads and checks stay behind an inner loop unless it is a counted loop, which certainly ends. New preheaders also join the enclosing loops (no failing program was found for that second point; it removes a dependence on a fragile argument).

The alternative for bug 1, vectorising only loops shown to be guarded, needs a dominance argument and rejects valid loops. For bug 3, a barrier at every inner loop is simpler but also stops hoisting past ordinary `for` loops.

## Why the fuzzer missed them

It generated only `for` loops with constant bounds and one store. It now also generates `while` and bottom-tested loops with bounds known only at run time, several statements per body, values and counters read after the loop, functions with contracts called more than once, nested regions, and `f32`/`f64` loops compared bit for bit. With bug 1 put back it gives 7 mismatches in 6,000 programs; with bug 2, 10. About a third of programs contain a vector loop (131 of 400). It takes about 2 minutes per 6,000 programs here, up from under one.

It would **not** have found bug 3: it never generates a loop that does not end.

After the last fix: 36,000 programs (seeds 2200000 to 7200000 in blocks of 6,000), no mismatch.

## Speed and memory

`bench/bench.py`, 15 rounds, host `cloud-xeon-2.3-2c`, raw data in [`results.json`](results.json). Intervals are 95% bootstrap over rounds and cover only the variation inside this run.

| Kernel | Optimal (ms) | Optimal before (ms) | gcc | clang | Rust | Fastest ÷ Optimal |
|---|---|---|---|---|---|---|
| blur | 0.803 | 0.802 | 0.488 | 0.709 | 0.727 | 0.61× |
| chase | 6.259 | 6.261 | 6.258 | 6.254 | 6.257 | 1.00× |
| matmul | 2.700 | 2.649 | 2.421 | 2.549 | 2.568 | 0.90× |
| sha256 | 0.908 | 0.914 | 0.772 | 0.836 | 0.850 | 0.85× |
| sieve | 4.910 | 4.999 | 5.167 | 5.013 | 4.815 | 0.98× |
| spmv | 0.215 | 0.215 | 0.209 | 0.188 | 0.207 | 0.87× |

Geometric mean: **0.857×** [0.855, 0.858] after, 0.857× [0.854, 0.859] before. The earlier run reported 0.88× on another host; the two are not comparable.

Peak resident memory is now measured, through a tiny static launcher (`bench/peak.c`): Linux carries the parent's high-water mark into a child, and the obvious method reported 14 MB for `/bin/true`. Optimal's processes peaked at 0.3 to 4.1 MB, the C and Rust ones at 2.0 to 6.3 MB. That mostly reflects libc being loaded, and each C binary holds all six kernels, so it says little about the code generator.

## Also

- `notes/design/loop-level-ir.md`: two designs compared; decided to add a structured loop level above SSA. Not implemented.
- `bench/bench.py` pinned core 2, which does not exist on a two-core host; it now picks one that does, can time an older compiler in the same run, and prints intervals.
- `SPEC.md` now says what float `min`/`max` do with NaN and zeros, that a loop need not end, and that running out of memory traps without the `trap` effect.

## Limits

- Three bugs found by reading a few passes in one session suggests there are more. The translation in `sema.rs` and the register allocator were not audited this way.
- The fuzzer still does not generate endless loops, `break` inside vector-shaped loops, refined element types, `u64` checked arithmetic on large values, or system calls other than printing.
- One host, not reviewed by another agent.

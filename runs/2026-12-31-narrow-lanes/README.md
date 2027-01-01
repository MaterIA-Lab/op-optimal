---
title: Computing in 8 and 16 bits when that is enough
date: 2026-12-31 10:30
verdict: promising
milestone: 1
summary: The compiler now works out when 8 or 16 bits give identical results and handles two or four times as many values per instruction. Image blur goes from 1.10 to 0.50 ms, and the average over six tests reaches 1.00× the fastest of gcc, clang and Rust, on one machine. Three tests are still slower than the best reference.
model: claude-sonnet-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.1-2c
result: 1.000× overall (before 0.880×), 0.88× to 1.32× per kernel
baseline: fastest of gcc, clang and Rust per kernel
closes: [narrow lanes]
opens: [sieve loop placement, element ranges in the vectoriser]
cost: not captured
speedup: 0.88–1.32
how: A processor instruction works on 32 bytes at a time, so it handles 8 numbers of 32 bits or 16 numbers of 16 bits. The compiler now looks at where each number comes from, and uses the smaller size when the answer cannot change.
compared_with: The same six algorithms in C (gcc and clang) and safe Rust, fully optimised for the same processor and with the same results required, plus the compiler before this change in the same measurement.
faster_where: On one shared 2-core machine. Faster on image blur (1.32×, was 0.60×) and matrix product (1.06×). Equal on pointer chasing (1.00×). Slower on SHA-256 (0.91×), prime sieve (0.89×) and sparse product (0.88×). Loops shorter than 16 elements are about 13% slower than before.
title_es: Calcular con 8 y 16 bits cuando es suficiente
result_es: De 0,88× a 1,00× de media, en una máquina.
how_es: Una instrucción del procesador trabaja con 32 bytes a la vez, así que maneja 8 números de 32 bits o 16 números de 16 bits. El compilador ahora mira de dónde viene cada número y usa el tamaño pequeño cuando el resultado no puede cambiar.
compared_with_es: Los mismos seis algoritmos en C (gcc y clang) y Rust seguro, con optimización completa para el mismo procesador y exigiendo los mismos resultados, además del compilador anterior en la misma medición.
faster_where_es: En una sola máquina compartida de 2 núcleos. Más rápido en el desenfoque de imagen (1,32×, antes 0,60×) y en el producto de matrices (1,06×). Igual al seguir punteros (1,00×). Más lento en SHA-256 (0,91×), la criba de primos (0,89×) y el producto disperso (0,88×). Los bucles de menos de 16 elementos son un 13 % más lentos que antes.
---

# Narrow vector lanes

**Hypothesis** (written first, [design](../../notes/design/narrow-lanes.md)): narrow lanes raise blur from 0.60× to at least 0.85× and slow no other kernel. Drop it if blur gains under 10%.

## Kernels

`ROUNDS=15`, old and new compiler interleaved in the same run ([`results.json`](results.json)).

| Kernel | Before (ms) | After (ms) | gcc | clang | Rust | Fastest ÷ after |
|---|---|---|---|---|---|---|
| blur | 1.104 | 0.501 | 0.661 | 0.975 | 1.004 | 1.32× [1.28, 1.33] |
| chase | 8.237 | 8.242 | 8.314 | 8.262 | 8.278 | 1.00× [0.99, 1.01] |
| matmul | 2.781 | 2.767 | 2.928 | 2.983 | 3.034 | 1.06× [1.02, 1.08] |
| sha256 | 1.152 | 1.152 | 1.047 | 1.125 | 1.116 | 0.91× [0.89, 0.91] |
| sieve | 6.371 | 6.597 | 6.752 | 6.871 | 5.904 | 0.89× [0.89, 0.91] |
| spmv | 0.284 | 0.283 | 0.276 | 0.248 | 0.274 | 0.88× [0.87, 0.91] |

Geometric mean: **1.000× [0.988, 1.006]**, before 0.880× [0.873, 0.888]. The intervals cover one run on one host, not other hosts.

- Peak memory is unchanged (within 4 KiB) for every kernel.
- chase, matmul, sha256 and spmv are byte-for-byte the same binaries. Their new ratios come from the host, not from this work.
- **The goal of [GOAL.md](../../GOAL.md) is not met:** sieve and spmv are under the 0.90× floor, the mean's interval includes values below 1.00, and nobody has reproduced it.

### Sieve is 3.5% slower

Its only change is the new epilogue after the loop that clears the array, which never runs there (2,000,000 is a multiple of 32) but moves the later loops by 160 bytes. Padding the **old** compiler's binary by 0, 32, 160 or 192 bytes, 8 interleaved runs each, gave medians from 6.3 to 6.7 ms, with the new compiler at 6.7 ms. So the difference is inside what code placement alone does. Loop heads are already aligned to 32 bytes. *(Correction, same day: they were not. The header put them 8 bytes off in memory, and aligning them for real changes nothing: [code placement](../2026-12-31-code-placement/README.md).)*

### Is the C blur as good as we can write it?

Tried, 9 interleaved runs, medians in ms: gcc 0.659, with 16-bit sums and row pointers 0.654; clang 0.976 and 1.245; Rust 1.002, with 16-bit sums 1.005, with equal-length slices 0.951. Flags on the original C, 7 runs: `-mprefer-vector-width=128` 0.774, `-funroll-loops` 0.661, `-O2` 3.18, clang `-fno-slp-vectorize` 0.974. Optimal: 0.500. No version with hand-written intrinsics was tried; it is the reference to add.

## Short loops

`d[i] = u8((i32(a[i]) * 3 + 2) >> 2)`, ns per call, [`short_loops.py`](short_loops.py), median of 9:

| n | 7 | 12 | 20 | 31 | 33 | 47 | 70 | 1000 |
|---|---|---|---|---|---|---|---|---|
| before | 5.4 | 4.5 | 5.6 | 8.1 | 7.0 | 10.6 | 15.1 | 183 |
| after | 6.1 | 5.2 | 4.9 | 8.1 | 3.9 | 8.6 | 7.9 | 68 |

Below 16 elements the extra vector loop adds one test.

## Soundness

- A mistake here gives wrong numbers, not out-of-bounds accesses: which elements are read and written does not depend on the lane width beyond the guard that was there before.
- **A bug in my own first version**, which its tests and 600 fuzzed programs passed and reading the code found: the plan and the emission decided right shifts separately. A negative product shifted logically by 16 gave 0 instead of 65535. One function decides now.
- **A second one**, same review: an arithmetic shift of a value up to 65535 would have been done arithmetically in a 16-bit lane.
- **The fuzzer did not reach these shapes.** It now writes loops over 8- and 16-bit arrays with fixed-point products. 600 programs with 135 such statements contain 85 stores from 16-bit lanes, 42 from 8-bit lanes and 16 high multiplies (all statements counted).
- **Injected faults:** the first round left three uncaught. One was unreachable code (the check was simplified); two got directed cases in `tests/run/narrow_lanes.opt`, whose expected output is computed in exact integers.
- A unit test checks each range rule on every pair of members of small intervals around the edges.
- **Runs:** 6,000 fuzzed programs before the change (seed 202612320000) and 18,000 after (202612340000, 202612350000, and 202612360000 with the final binary), each built twice, no mismatch; 92,520 false statements, none accepted (seed 410000000); the test with all the lane shapes built with 200 random register placements.

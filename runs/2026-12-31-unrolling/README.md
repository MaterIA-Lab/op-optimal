---
title: Repeating the body of a loop, and copies that cost nothing
date: 2026-12-31 21:15
verdict: promising
milestone: 1
summary: Repeating small vector loops four times between two tests makes the matrix product 1.27 times as fast (3.13 to 2.47 ms) and the average over six tests 1.04× the fastest of gcc, clang and Rust, on one machine. The same idea made SHA-256 4.5% slower and was dropped there, because the copies it removes cost nothing on this processor. The sparse product, at 0.88×, is the only test under the 0.90× floor.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.1-2c
result: matrix product 1.20× (before 0.95×); 1.040× overall (before 1.000×), 0.88× to 1.28× per kernel
baseline: fastest of gcc, clang and Rust per kernel
closes: [unrolling by the rotation period, unrolled vector loops]
opens: [loads carried to the next turn (sparse product), unrolling of scalar loops with a cheap way in]
cost: not captured
speedup: 0.88–1.28
how: Every turn of a loop pays for counting and for asking whether to go on. If the work of one turn is small, doing four turns between two questions saves most of that. We tried the same on SHA-256 for another reason: after four turns its eight working numbers are back in place, so nothing has to be moved.
compared_with: The compiler before this change, and the same algorithms in C (gcc and clang) and safe Rust, fully optimised for the same processor, all in the same measurement with the code at four places in memory. Also 42 small loops of different sizes that are not in the benchmark.
faster_where: On one shared 2-core machine. The matrix product went from 0.95× to 1.20× of the best reference, and the other five tests did not change: image blur 1.28×, pointer chasing 1.00×, SHA-256 0.99×, prime sieve 0.95×, sparse product 0.88×. Small loops gain up to 2.3× when the data fits in the fastest memory, nothing when it does not, and very short ones lose up to 8%.
title_es: Repetir el cuerpo de un bucle, y copias que no cuestan nada
result_es: El producto de matrices pasa de 0,95× a 1,20×.
how_es: Cada vuelta de un bucle paga por contar y por preguntar si hay que seguir. Si el trabajo de una vuelta es pequeño, hacer cuatro vueltas entre dos preguntas ahorra casi todo eso. Probamos lo mismo en SHA-256 por otra razón: después de cuatro vueltas sus ocho números de trabajo vuelven a su sitio, así que no hay que mover nada.
compared_with_es: El compilador anterior a este cambio, y los mismos algoritmos en C (gcc y clang) y Rust seguro, con optimización completa para el mismo procesador, todo en la misma medición y con el código en cuatro lugares de la memoria. También 42 bucles pequeños de distintos tamaños que no están en las pruebas.
faster_where_es: En una sola máquina compartida de 2 núcleos. El producto de matrices pasó de 0,95× a 1,20× de la mejor referencia, y las otras cinco pruebas no cambiaron: desenfoque de imagen 1,28×, seguir punteros 1,00×, SHA-256 0,99×, criba de primos 0,95×, producto disperso 0,88×. Los bucles pequeños ganan hasta 2,3× si los datos caben en la memoria más rápida, nada si no caben, y los muy cortos pierden hasta un 8 %.
---

# Unrolling

**Hypothesis and kill test** (written first, in the claim): one rule, copying the body by the period in which carried values return to their place, or by a constant for vector loops, helps both SHA-256 and the matrix product. Drop the line if both gain under 5%; drop either half that gains under 2% everywhere or costs more than 1% on another kernel.

**Outcome:** the vector half is kept, the rotation half is dropped. Designs and reasons: [design](../../notes/design/unrolling.md).

## Kernels

Mean of four code placements, 25 rounds, everything interleaved ([`results.json`](results.json)). "Before" is b6f0400. Medians in ms.

| Kernel | Before | After | Before ÷ after | Fastest reference ÷ after |
|---|---|---|---|---|
| blur | 0.474 | 0.473 | 1.002 [0.991, 1.011] | 1.28× [1.27, 1.30] |
| chase | 7.419 | 7.422 | 1.000 [0.999, 1.000] | 1.00× [1.00, 1.00] |
| matmul | 3.134 | 2.473 | 1.267 [1.264, 1.271] | 1.20× [1.20, 1.21] |
| sha256 | 0.927 | 0.927 | 1.001 [0.997, 1.005] | 0.99× [0.99, 1.00] |
| sieve | 6.146 | 6.139 | 1.001 [0.991, 1.007] | 0.95× [0.94, 0.96] |
| spmv | 0.262 | 0.263 | 0.996 [0.989, 1.007] | 0.88× [0.86, 0.90] |
| **mean** | | | **1.040 [1.037, 1.043]** | **1.040× [1.036, 1.047]** |

- **The goal is not met:** spmv is under 0.90×, and this is one host. Matmul was 0.88× on `cloud-xeon-2.6-2c`; the change has not been measured there.
- **Is it fair?** Our kernels are inlined, so the compiler sees that `n` is 256 and the references do not. With `n` read from memory the time is the same, 2.476 ms ([`hidden-length.txt`](hidden-length.txt)).
- **Size:** matmul 2,295 to 2,471 bytes, sieve 1,687 to 1,735, the other four unchanged. Peak memory not measured.

## Loops outside the benchmark

Six bodies at seven lengths, mean of four placements, 9 rounds ([`probes.py`](probes.py), [`probes.json`](probes.json)). Before ÷ after:

| Body (instructions) | 5 | 20 | 37 | 100 | 1,000 | 30,000 | 2,000,000 |
|---|---|---|---|---|---|---|---|
| copy (2) | 1.00 | 0.92 | 1.00 | 2.26 | 1.64 | 1.01 | 0.99 |
| bytes (4) | 1.00 | 1.00 | 0.96 | 0.93 | 1.35 | 1.01 | 1.01 |
| triad (5) | 0.97 | 1.05 | 1.23 | 1.39 | 1.20 | 1.01 | 1.01 |
| chain (8) | 0.95 | 1.05 | 1.19 | 1.15 | 1.09 | 1.01 | 0.99 |
| mix (10) | 1.00 | 0.99 | 1.02 | 1.01 | 1.02 | 1.04 | 1.00 |
| chain (11) | 0.97 | 1.01 | 1.14 | 1.08 | 1.02 | 1.00 | 0.97 |

The losses are loops too short to reach the copies: they pay for one more comparison.

## SHA-256: the copies were free

[`rotation.txt`](rotation.txt), 15 rounds at four placements. Four copies per turn, the period of the eight values, remove the moves between rounds: 30 instructions per round instead of 43. The kernel goes from 0.927 to 0.968 ms. The rounds alone take 0.601 and 0.600 ms. So the moves never cost time here, and the earlier note that they were what is left between SHA-256 and gcc was wrong. Why the whole kernel gets slower when neither half does is not known.

Copying **before** common values are shared, which is what unrolling by hand in the source does, is worse still (1.03 ms): `a & b` of one round is `b & c` of the next, so it is kept, and other values go to memory.

**A mistake found on the way.** The pass that orders long sums compared values of one turn with parameters of the next, so with several rounds per turn it added the oldest value last. Fixed: hand-unrolled SHA-256 goes from 1.033 to 0.994 ms, and the six kernels compile to the same bytes.

## What is behind the sparse product

[`sparse-loop.txt`](sparse-loop.txt): our loop inside the C program, one difference at a time (`sparse_loop.py` needs `clang.s`, the output of `clang -S` on `bench/ref.c`). Copying the body 4 or 8 times, as clang does, makes it **slower** (0.261 to 0.272 ms). Keeping `row[i + 1]` in a register for the next row, which clang also does, takes it to 0.250 ms (0.244 in an earlier run). Memory layout does not matter: clang's program takes the same time with its arrays laid out like ours. That is the next line of work.

Scalar loops in general were screened and not adopted; see the [design](../../notes/design/unrolling.md) and [`scalar-probes.txt`](scalar-probes.txt).

## Checks

- **The fuzzer could not have tested this.** Its byte arrays had 200 elements, and two turns of the new loop need 256. They now have 600. Of the five new injected faults it catches four alone (1,000 programs); the fifth needs a counter next to the smallest 64-bit number, and only the new directed test has one.
- `tests/run/vector_unrolled.opt`: every length from 0 to 300 at four starting points for four element types, and counters at both ends of the 64-bit range; also with 20 random register placements.
- 12,000 fuzzed programs on the final compiler (seeds 320000000000 and 320000010000) and 6,000 on the version before two lines were exchanged (310000000000), each built twice: no mismatch. 92,784 false statements, none accepted. Before the change: 6,000 programs and 93,122 statements, clean.
- All 87 injected faults are caught, run on this exact compiler; five are new.
- Text output files come from switches in private copies of the compiler. `discarded_unroll.rs` is the general pass as last used, switches included.

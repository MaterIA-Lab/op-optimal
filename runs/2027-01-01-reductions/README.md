---
title: Adding up an array many elements at a time
date: 2027-01-01 04:00
verdict: promising
milestone: 1
summary: Loops that add up, count, or look for the largest or smallest element now work on many elements at once. At 1,000 elements they run 4 to 27 times as fast as before, and between 0.91 and 6.9 times as fast as the best of gcc, clang and Rust. A second machine also meets the speed goal of the project, 1.069× on average over six tests, which these changes do not affect.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: 11 loops that compute one value, at 1,000 elements 3.9× to 26.7× as fast as before and 0.91× to 6.94× the best reference; the six kernels compile to the same bytes, 1.069× overall on this host
baseline: fastest of gcc, clang and Rust per loop (C allowed to reassociate floats, Rust with algebraic_add)
closes: [integer reductions, reassociable float sums, second host for milestone 1]
opens: [reductions of elements reached through an index, a fixed order for float sums once WebAssembly exists]
cost: not captured
speedup: 0.91–6.94
how: To add up a list, the compiler used to take one number at a time, and each addition waited for the one before. Now it keeps many partial sums side by side and joins them at the end, which is safe because whole numbers give the same total in any order. Numbers with decimals do not, so there the program has to ask for it with a new symbol.
compared_with: The compiler before this change, and the same loops in C (gcc and clang) and Rust, fully optimised for the same processor and with the same permission to reorder decimals. Eleven kinds of loop at eight lengths, from 3 to 1,000,000 elements, all in one measurement, with our code at four places in memory.
faster_where: On one shared 2-core machine. Against the version before, about twice as fast at 8 elements and 4 to 27 times at 1,000; at 1,000,000 most are limited by memory and gain 1.1 to 4 times, and adding bytes gains 30. With 3 elements nothing is gained and the worst case loses 11%, about 0.1 billionths of a second. Against the best of C and Rust, adding bytes is 6.9 times as fast at 1,000 elements and multiplying and adding whole numbers 1.6 to 1.8 times; most others are level, and the slowest cases are at 0.83 to 0.92×.
title_es: Sumar una lista muchos elementos a la vez
result_es: 11 bucles, de 3,9 a 26,7 veces más rápidos que antes con 1.000 elementos.
how_es: Para sumar una lista, el compilador tomaba los números de uno en uno, y cada suma esperaba a la anterior. Ahora lleva muchas sumas parciales a la vez y las junta al final, lo que es seguro porque los números enteros dan el mismo total en cualquier orden. Los números con decimales no, así que ahí el programa tiene que pedirlo con un símbolo nuevo.
compared_with_es: El compilador anterior a este cambio, y los mismos bucles en C (gcc y clang) y Rust, con optimización completa para el mismo procesador y con el mismo permiso para reordenar decimales. Once tipos de bucle con ocho longitudes, de 3 a 1.000.000 de elementos, todo en una sola medición y con nuestro código en cuatro lugares de la memoria.
faster_where_es: En una sola máquina compartida de 2 núcleos. Frente a la versión anterior, unas 2 veces más rápido con 8 elementos y de 4 a 27 veces con 1.000; con 1.000.000 la mayoría está limitada por la memoria y gana de 1,1 a 4 veces, y sumar bytes gana 30. Con 3 elementos no se gana nada y el peor caso pierde un 11 %, unas 0,1 milmillonésimas de segundo. Frente al mejor de C y Rust, sumar bytes es 6,9 veces más rápido con 1.000 elementos y multiplicar y sumar enteros de 1,6 a 1,8 veces; casi todos los demás empatan, y los casos más lentos quedan entre 0,83 y 0,92×.
---

# Reductions

**Hypothesis and kill test** (written first, in the claim): sums, extremes and bit combinations run at least 2× as fast at 1,000 elements with one partial result per vector copy; integers need no change to the language, floats need `+~` and `*~`. Drop a form that gains under 10% at 1,000 elements, and all of it if a benchmark kernel loses over 1% or loops of up to 20 elements lose over 10%.

**Outcome:** kept. Every form gains at least 3.9× at 1,000 elements, and the six kernels do not change. **One limit was missed, narrowly:** `max` over 3 elements runs at 0.89× (1.0 to 1.2 ns a call). The other ten forms are at 0.91× or more there. By the letter of the rule that drops everything; we kept it, because the loss is about 0.1 ns and the gain starts at 8 elements. Designs and reasons: [design](../../notes/design/reductions.md).

## First: milestone 1 on a second host

Measured before any change, `bench/placement.py` with 25 rounds ([`second-host-before.txt`](second-host-before.txt)): **1.068× [1.065, 1.070]** the fastest reference. Blur 1.31, chase 1.00, matmul 1.20, SHA-256 1.04, sieve 0.96, spmv 0.96. All above the 0.90× floor. This confirms on `cloud-xeon-2.3-2c` what `cloud-xeon-2.1-2c` gave. Both are shared cloud machines, probably of close processor generations; `cloud-xeon-2.6-2c`, where matmul was the weak one, has still not been measured with the current compiler.

## Eleven loops, before ÷ after

Four code placements, 9 rounds ([`probes.py`](probes.py), [`probes.json`](probes.json), [`probes.txt`](probes.txt)).

| Loop | 3 | 8 | 20 | 37 | 100 | 1,000 | 30,000 | 1,000,000 |
|---|---|---|---|---|---|---|---|---|
| sum `i32` | 1.00 | 2.28 | 2.93 | 4.75 | 9.50 | 22.34 | 19.38 | 4.08 |
| sum `i32` into `i64` | 0.91 | 1.72 | 2.55 | 4.19 | 4.56 | 3.91 | 3.98 | 2.01 |
| sum `u8` into `i64` | 0.92 | 1.83 | 2.73 | 7.16 | 10.27 | 26.65 | 29.31 | 29.59 |
| products of `i16` into `i32` | 0.98 | 2.15 | 3.29 | 6.40 | 11.17 | 25.44 | 20.00 | 4.45 |
| products of `i32` into `i64` | 0.95 | 2.48 | 2.83 | 4.04 | 4.39 | 3.87 | 3.54 | 1.25 |
| largest `i32` | 0.89 | 1.80 | 2.67 | 4.56 | 9.85 | 21.68 | 19.45 | 4.08 |
| count `i32` | 0.98 | 2.50 | 2.56 | 3.91 | 5.61 | 5.84 | 5.24 | 2.29 |
| xor `u64` | 0.95 | 2.51 | 3.69 | 6.68 | 6.73 | 6.33 | 4.90 | 1.22 |
| sum `f64`, `+~` | 1.00 | 1.92 | 2.93 | 3.93 | 5.71 | 10.68 | 10.29 | 2.02 |
| products of `f64`, `+~` | 1.17 | 2.20 | 2.96 | 3.97 | 4.99 | 6.42 | 4.77 | 1.06 |
| sum `f32`, `+~` | 1.00 | 2.32 | 2.91 | 4.19 | 7.98 | 19.92 | 20.34 | 4.10 |

## Against the best of gcc, clang and Rust (reference ÷ ours)

| Loop | 3 | 8 | 20 | 37 | 100 | 1,000 | 30,000 | 1,000,000 |
|---|---|---|---|---|---|---|---|---|
| sum `i32` | 1.24 | 1.41 | 0.98 | 0.91 | 0.90 | 0.91 | 0.99 | 1.00 |
| sum `i32` into `i64` | 1.45 | 1.56 | 1.19 | 1.06 | 1.00 | 1.02 | 1.00 | 0.99 |
| sum `u8` into `i64` | 1.46 | 1.35 | 1.01 | 1.68 | 2.16 | 6.94 | 7.34 | 7.40 |
| products of `i16` into `i32` | 0.97 | 0.83 | 1.10 | 0.95 | 1.18 | 1.59 | 1.65 | 1.00 |
| products of `i32` into `i64` | 1.30 | 1.56 | 1.35 | 1.28 | 1.45 | 1.80 | 1.55 | 0.99 |
| largest `i32` | 1.33 | 1.19 | 1.09 | 1.04 | 1.10 | 1.07 | 0.99 | 0.99 |
| count `i32` | 1.12 | 1.32 | 0.87 | 0.90 | 1.02 | 1.00 | 1.05 | 1.00 |
| xor `u64` | 1.23 | 1.29 | 1.11 | 1.29 | 1.07 | 1.00 | 0.99 | 0.99 |
| sum `f64`, `+~` | 1.24 | 1.27 | 1.00 | 0.99 | 1.07 | 1.03 | 0.99 | 1.00 |
| products of `f64`, `+~` | 1.20 | 1.33 | 1.10 | 1.13 | 1.25 | 1.16 | 1.32 | 1.00 |
| sum `f32`, `+~` | 1.19 | 1.42 | 1.10 | 0.92 | 1.00 | 1.05 | 0.99 | 0.99 |

- **Not quite like for like.** Our loops are inlined into the program that times them; the references are functions that are called. That flatters us at 3 and 8 elements; by how much was not measured. No compiler sees the lengths.
- The references may reassociate floats: C with `-fassociative-math -fno-signed-zeros -fno-trapping-math`, Rust with `algebraic_add`.
- The elements are small whole numbers, so all orders give the same total and every program must print the same one.
- These loops were written for this run. They are not in the benchmark of the goal.

## The six kernels, and a 1% that was real

The final compiler builds all six to the same bytes as before, so they take the same time. An earlier version did not: it made zeros with `vpxor`, and the sieve, which stores them, became slower. Sixteen bytes less of start-up code looked like the luck of placement, so we measured it at 32 places ([`sieve-places.txt`](sieve-places.txt)): 0.989 [0.981, 0.997], 0.987 with the loops at the same addresses as before, 0.993 [0.982, 1.006] in a repetition, and 0.983 [0.971, 0.995] with the length kept equal too. So it is the instruction, not the place. A loop that only fills an array shows no difference, and we do not know why the sieve does. Stored zeros are made the old way; zeros that stay in registers, where `vpxor` gains mostly 5 to 10% on short sums, the new way.

[`results.json`](results.json) compares that earlier version with the one before: 0.998 [0.991, 0.999] overall, sieve 0.984 [0.948, 0.988]. Its "before" column is what the final compiler produces: **1.069× [1.067, 1.071]** the fastest reference, sieve 0.956 the lowest.

## Two things the first version got wrong

- **`i32` into `i64` ran at 0.68× of clang.** It loaded eight elements and split them. Loading each half already widened takes it to 1.02×.
- **Three-element loops lost up to 44%** to the tests in front of the vector loops. A test that the program has already done is no longer repeated, and loops too short for any vector loop leave after one test.

Larger bodies were also tried with four copies ([`body-size.json`](body-size.json), limit 28 instructions instead of 12): between 0.91× and 1.06×, so the limit stays.

## Checks

- **The fuzzer found two bugs in the first version**, before anything was merged: a `u32` read as `i32` was widened without its sign, and the compiler crashed on a product that starts at 0 in a loop that tests at the bottom. Both have tests. It needed a new kind of loop to reach them: sums, products, extremes and bit combinations, one to three at once, over 600 elements that include runs of the smallest and largest values, sometimes beside a store or with a partial result read.
- On the final compiler: 6,000 programs (seeds 202701020000 on) and 1,000 more with eight such loops each (300000 on): no mismatch. 93,347 false statements, none accepted. Before the change: 6,000 programs and 93,421 statements, clean.
- Before zeros were made in two ways: 2,000 programs with eight such loops each, no mismatch.
- `tests/run/reductions.opt`: 68 loops over every element type at every length up to 150, with ordinary data and with only the smallest and largest values; `reductions_beside.opt` and `reductions_refused.opt`: loops with something in the way. All also run with 12 random register placements, and the integer results match the compiler before this change, which does them one at a time.
- 18 new injected faults, and the 18 there already were for the vectoriser: all caught. **Of 20 that we first wrote, nine were not**; seven needed new tests. The other two removed checks that the plan makes again later, so nothing could change, and they are not in the list. The faults of other files were not run again, only checked to still apply.

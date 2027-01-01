---
title: Do not read again what the last turn already had
date: 2026-12-31 22:42
verdict: promising
milestone: 1
summary: The compiler now keeps a value that one turn of a loop reads or writes if a later turn needs it again. The sparse product runs 1.08 times and SHA-256 1.05 times as fast, and the average over six tests is 1.065× the fastest of gcc, clang and Rust. For the first time no test is under the 0.90× floor of the goal, but on one shared machine only.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.1-2c
result: 1.065× overall (before 1.043×), 0.95× to 1.29× per kernel; sparse product 0.96× (before 0.89×), SHA-256 1.04× (before 0.99×)
baseline: fastest of gcc, clang and Rust per kernel
closes: [loads carried to the next turn (sparse product)]
opens: [confirm the goal on a second host and a dedicated machine, carried loads behind a check]
cost: not captured
speedup: 0.95–1.29
how: In a table of rows, the end of one row is the start of the next. Our program read that number from memory twice, once as an end and once as a start. Now it keeps it in the processor. The same rule helps when each step needs the result of the previous ones, as in running totals, filters and part of SHA-256.
compared_with: The compiler before this change, and the same algorithms in C (gcc and clang) and safe Rust, fully optimised for the same processor, all in the same measurement with the code at four places in memory. Also 35 small loops that are not in the benchmark, only against the compiler before.
faster_where: On one shared 2-core machine. Against the best of C and Rust: image blur 1.29×, matrix product 1.20×, SHA-256 1.04×, pointer chasing 1.00×, sparse product 0.96× and prime sieve 0.95×. Loops that use what they have just written run 1.5 to 4.2 times as fast as before from 16 steps on. One loop of three steps got 10% slower.
title_es: No volver a leer lo que la vuelta anterior ya tenía
result_es: 1,065× de media. Por primera vez ninguna prueba baja de 0,90×, en una máquina.
how_es: En una tabla de filas, el final de una fila es el principio de la siguiente. Nuestro programa leía ese número de la memoria dos veces, una como final y otra como principio. Ahora lo guarda en el procesador. La misma regla ayuda cuando cada paso necesita el resultado de los anteriores, como en sumas acumuladas, filtros y una parte de SHA-256.
compared_with_es: El compilador anterior a este cambio, y los mismos algoritmos en C (gcc y clang) y Rust seguro, con optimización completa para el mismo procesador, todo en la misma medición y con el código en cuatro lugares de la memoria. También 35 bucles pequeños que no están en las pruebas, solo frente al compilador anterior.
faster_where_es: En una sola máquina compartida de 2 núcleos. Frente al mejor de C y Rust: desenfoque de imagen 1,29×, producto de matrices 1,20×, SHA-256 1,04×, seguir punteros 1,00×, producto disperso 0,96× y criba de primos 0,95×. Los bucles que usan lo que acaban de escribir van de 1,5 a 4,2 veces más rápido que antes a partir de 16 pasos. Un bucle de tres pasos se volvió un 10 % más lento.
---

# Values handed from one turn to the next

**Hypothesis and kill test** (in the claim): this is what separates the sparse product from clang on this host, and a general rule can do it. Drop it if the sparse product gains under 5% over four placements, or if another kernel loses more than 1%. **It was screened before the claim**, with one binary each, so the hypothesis was not blind; the measurement below is.

**Outcome:** kept. The rule, the designs compared and the mistakes made: [design](../../notes/design/carried-values.md).

## Kernels

Mean of four code placements, 25 rounds, everything interleaved ([`results.json`](results.json)). "Before" is e31e18a, with vector loops already unrolled. Medians in ms.

| Kernel | Before | After | Before ÷ after | Fastest reference ÷ after |
|---|---|---|---|---|
| blur | 0.472 | 0.469 | 1.007 [1.001, 1.017] | 1.29× [1.26, 1.31] |
| chase | 7.419 | 7.421 | 1.000 [0.999, 1.011] | 1.00× [0.96, 1.01] |
| matmul | 2.469 | 2.471 | 0.999 [0.995, 1.002] | 1.20× [1.20, 1.21] |
| sha256 | 0.931 | 0.888 | 1.048 [1.046, 1.051] | 1.04× [1.03, 1.04] |
| sieve | 6.141 | 6.160 | 0.997 [0.990, 1.004] | 0.95× [0.93, 0.97] |
| spmv | 0.268 | 0.247 | 1.083 [1.077, 1.095] | 0.96× [0.95, 0.98] |
| **mean** | | | **1.022 [1.020, 1.025]** | **1.065× [1.058, 1.072]** |

- **Every kernel is above 0.90×, on this host and in this run.** The goal also asks for a mean of at least 1.00×, which holds too. It is not confirmed: one shared machine, measured by the agent that wrote the compiler. `cloud-xeon-2.6-2c`, where the matrix product was the slowest, has not been measured since.
- **Size:** SHA-256 2,921 to 2,937 bytes, the sparse product 2,483 to 2,499, the rest unchanged. Peak memory not measured.
- SHA-256 gains in its message schedule, which reads back the word written two steps earlier.

## Loops outside the benchmark

Seven bodies at five lengths, mean of four placements, 9 rounds ([`probes.py`](probes.py), [`probes.json`](probes.json)). Before ÷ after:

| Loop | What is kept | 3 | 16 | 100 | 1,000 | 100,000 |
|---|---|---|---|---|---|---|
| filter | a store, one turn | 1.14 | 1.95 | 2.49 | 1.88 | 1.86 |
| sums | a store, one turn | 1.08 | 1.55 | 2.90 | 4.02 | 4.22 |
| pairs | a store, two turns | 1.03 | 1.67 | 3.02 | 3.05 | 3.14 |
| smooth | a store, one turn | 1.43 | 1.77 | 2.05 | 2.20 | 2.21 |
| steps | a load, one turn | 0.99 | 1.02 | 1.02 | 1.00 | 1.00 |
| rows | a load, one turn | 0.90 | 1.03 | 0.98 | 1.01 | 1.01 |
| five | loads, four turns | 1.16 | 1.25 | 1.06 | 1.00 | 1.00 |

- The large gains are loops that waited for the memory to return what they had just stored. gcc and clang have passes for this too; these loops were **not** compared with them.
- Keeping a value that was only **read** saves a load, and seldom any time. The sparse product is the exception we know of, and why it gains as much as it does is not known.
- `rows` with 3 turns is 10% slower: 0.1 ns for the load before the loop.

## Checks

- **The first version was wrong, and reading the code found it, not a test.** Two arrays that store the same value shared one parameter, although they start different. The program printed 0 instead of 203391. The faulty compiler was then given to the new generator, which finds it in 2 of 1,500 programs made only of these loops. It never reached `main`.
- **New generator `recur`:** several offsets of the same arrays; stores that run always, sometimes, twice or in an inner loop; loads that run sometimes; steps of 2, 3 and -1; ways out half way; limits known only at run time; eight integer types and both float types. In a sample of 150 loops the rule changed 26.
- `tests/run/carried_values.opt`: 14 functions at every length from 0 to 12, with outputs computed in Python and confirmed by the compiler before this change; also with 40 random register placements. `carried_check.opt` and `carried_check_between.opt` crash instead of trapping if a load rises above its check.
- **Runs on the final compiler:** 12,000 fuzzed programs (seeds 330000000000 and 330000010000) and 3,000 made only of `recur` loops (340000000000), each built twice: no mismatch. 92,765 false statements, none accepted.
- **97 injected faults.** The 46 in the optimiser were run on this compiler. Two old ones were missed: **earlier runs had caught them only because one or two of 250 random programs happened to**, and changing the generator changed the luck. One had a directed test that could not work, since the compiler folded its constant arguments. Both now have a directed test and are caught. The 51 others were run earlier today on the compiler before this change, and caught.

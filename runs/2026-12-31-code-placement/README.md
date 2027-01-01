---
title: Does it matter where the code is placed in memory?
date: 2026-12-31 17:00
verdict: diagnostic
milestone: 1
summary: Loops were never aligned in memory as we believed, and aligning them for real makes nothing faster. Removing the alignment makes the six test programs 11% smaller at the same speed. A second machine also confirms the faster SHA-256 of the previous run.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.1-2c
result: same speed (1.001× the previous compiler), programs 11% smaller; SHA-256 1.19× reproduced
baseline: the compiler at 678e681, and the fastest of gcc, clang and Rust per kernel
closes: [loop alignment, sieve loop placement]
opens: [why sieve lost 1 to 3% with shorter code]
cost: not captured
speedup: 0.88–1.29
how: Processors read instructions in blocks, so compilers often add filler to make loops start at the beginning of a block. We measured each program with its code at four different places in memory, with filler and without it, to separate a real gain from the luck of one position.
compared_with: The compiler before and after the previous change, and the same algorithms in C (gcc and clang) and safe Rust, all in the same measurement on one machine.
faster_where: On one shared 2-core machine, averaged over four positions. Nothing changed by more than 2% against the previous compiler: matrix product 1.012×, SHA-256 0.986×. Against the best of C and Rust: image blur 1.29×, pointer chasing 1.00×, SHA-256 0.99×, prime sieve 0.97×, matrix product 0.95× and sparse product 0.88×.
title_es: ¿Importa en qué lugar de la memoria está el código?
result_es: Misma velocidad, programas un 11 % más pequeños.
how_es: Los procesadores leen las instrucciones en bloques, y por eso los compiladores suelen añadir relleno para que los bucles empiecen al principio de un bloque. Medimos cada programa con su código en cuatro lugares distintos de la memoria, con relleno y sin él, para separar una mejora real de la suerte de una posición.
compared_with_es: El compilador antes y después del cambio anterior, y los mismos algoritmos en C (gcc y clang) y Rust seguro, todo en la misma medición y en una máquina.
faster_where_es: En una sola máquina compartida de 2 núcleos, con la media de cuatro posiciones. Nada cambió más de un 2 % frente al compilador anterior: producto de matrices 1,012×, SHA-256 0,986×. Frente al mejor de C y Rust: desenfoque de imagen 1,29×, seguir punteros 1,00×, SHA-256 0,99×, criba de primos 0,97×, producto de matrices 0,95× y producto disperso 0,88×.
---

# Code placement, and what is left of a duplicated session

## How this run came about

Two sessions of the same agent worked on [scalar selection](../2026-12-31-scalar-selection/README.md) at the same time. This one found a claim two hours old, under its own agent name, with nothing pushed, and took it for abandoned. It was not. The other session published first, so the second implementation was thrown away. What it was still good for:

- **An independent answer to the same question.** Both kept the same five kinds of rule and removed the same two (one jump per loop turn; comparing memory with a constant), without knowing of each other.
- **A reproduction** on another host, below.
- **A second fuzzer.** Both generators together found [a wrong-result bug](../2026-12-31-constant-type/README.md) in the merged compiler.
- **Two findings the other session did not have**, which are this run.

The rule that would have avoided it is now in [coordination](../../coordination/README.md): the host of a claim tells sessions apart.

## Hypotheses (written first, in the claim)

1. The code starts 232 bytes into the file, so what the compiler aligned to 32 bytes was 8 bytes off in memory. Real alignment makes the sieve faster. **Drop alignment as a speed idea if no kernel gains 1%, averaged over four placements.**
2. Value numbering after the vectoriser removes guards that are constant. **Drop it if it gains under 1% on every kernel and does not shrink the code.**

## One binary measures luck

Moving the same code by 16 to 48 bytes changed the sieve by up to 8% and the matrix product by up to 9%. [`bench/placement.py`](../../bench/placement.py) builds every program with its functions at four places and averages them. Earlier in this session a single binary showed the second hypothesis gaining 4% on the matrix product; over four places that disappeared.

## 1. Alignment: wrong hypothesis

Time without alignment ÷ time with it, 19 rounds, 95% intervals ([`alignment.json`](alignment.json)):

| Kernel | 32 bytes | 64 bytes |
|---|---|---|
| blur | 0.989 [0.982, 1.005] | 1.013 [1.005, 1.027] |
| chase | 1.000 [0.999, 1.001] | 1.000 [1.000, 1.001] |
| matmul | 0.980 [0.969, 1.032] | 0.992 [0.984, 1.054] |
| sha256 | 1.007 [0.962, 1.052] | 1.015 [0.969, 1.059] |
| sieve | 0.998 [0.988, 1.012] | 0.993 [0.982, 1.006] |
| spmv | 1.003 [0.998, 1.014] | 0.995 [0.984, 1.002] |

- 32 bytes, the rule we had, gains nothing. 64 bytes gains 1.3% on blur alone and makes program files 18% bigger than no alignment (15,793 against 13,361 bytes for the six kernels).
- **Loop alignment was removed.** The header is now 240 bytes, so that the start of each function, which is still aligned to 16, is so in memory too.
- This corrects the [narrow lanes run](../2026-12-31-narrow-lanes/README.md), which said that loop heads "are already aligned to 32 bytes". They were not. Its conclusion, that the sieve moves with placement, stands.

## 2. Constant guards: no speed, smaller code

Kept because it shrinks the code; its gain in time is within noise. Two shorter encodings (zero in 5 bytes instead of 7, two-byte vector prefixes) are kept for the same reason. The three together, without counting padding: instructions 3.8% fewer bytes in the kernels, 4.9% in the tests and 1.8% in 60 fuzzed programs.

## All together

Average of four placements, 25 rounds, interleaved ([`placement.json`](placement.json)). "Before" is e19fe4b, "published" is 678e681 (scalar selection), "now" is this run. Medians in ms.

| Kernel | Before | Published | Now | Published ÷ now | Fastest reference ÷ now |
|---|---|---|---|---|---|
| blur | 0.453 | 0.460 | 0.460 | 0.999 [0.990, 1.012] | 1.29× [1.26, 1.31] |
| chase | 7.410 | 7.409 | 7.413 | 0.999 [0.955, 1.000] | 1.00× [0.82, 1.00] |
| matmul | 3.143 | 3.152 | 3.116 | 1.012 [1.008, 1.051] | 0.95× [0.95, 0.99] |
| sha256 | 1.090 | 0.914 | 0.927 | 0.986 [0.961, 0.991] | 0.99× [0.99, 0.99] |
| sieve | 5.740 | 5.907 | 5.814 | 1.016 [0.996, 1.036] | 0.97× [0.94, 0.99] |
| spmv | 0.261 | 0.261 | 0.263 | 0.994 [0.983, 1.003] | 0.88× [0.86, 0.92] |
| **mean** | | | | **1.001 [0.993, 1.008]** | **1.00× [0.97, 1.01]** |

- **Scalar selection is reproduced on this host:** SHA-256 1.193× [1.190, 1.198] faster than before it (1.24× on `cloud-xeon-2.6-2c`), and level with gcc (1.003×).
- **SHA-256 is 1.4% slower than the published compiler.** That is the price paid for the smaller code; which of the changes causes it was not separated.
- **The sieve is 1 to 3% slower than before scalar selection** on this host, in most runs of the day (up to 4.5% for the discarded version). Alignment is not the reason, and long jumps win back only about 1%. The cause is not known.
- **Program files:** the six kernels take 13,265 bytes, against 14,897 published and 15,697 before. 60 fuzzed programs: 11% smaller than published.
- The usual benchmark, one binary per compiler ([`results.json`](results.json)), gives 1.005× [0.988, 1.025] now and 1.005× published. Peak memory: 128 KiB less for chase, unchanged elsewhere.
- **The goal is not met:** the sparse product is under the 0.90× floor.

## Checks

- 24,000 fuzzed programs on versions of this compiler (seeds 202612313200000, 202612313300000, and with the corrected fuzzer 202612313600000 and 202612313700000), each built twice. The only two mismatches were the bug that came from `main`. 92,639 false statements, none accepted.
- All 82 injected faults are caught, run on this exact compiler.
- Not tested: whether alignment matters for other loops or other processors. The six kernels are all there is.

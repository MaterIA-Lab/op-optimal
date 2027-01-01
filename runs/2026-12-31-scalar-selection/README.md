---
title: Choosing better instructions, one rule at a time
date: 2026-12-31 13:30
verdict: promising
milestone: 1
summary: Six general rules for choosing and ordering instructions make SHA-256 1.24 times as fast as before (1.26 to 1.02 ms) and five of the six test programs 6 to 7% smaller. SHA-256 is still 5% slower than gcc, and the other five tests did not get faster. Three more rules gave nothing and were removed.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.6-2c
result: SHA-256 0.95× (before 0.77×); 1.010× overall (before 0.974×), 0.88× to 1.30× per kernel
baseline: fastest of gcc, clang and Rust per kernel
closes: [SHA-256 instruction selection]
opens: [unrolling by the rotation period, unrolled vector loops, compile time of long expressions]
cost: not captured
speedup: 0.88–1.30
how: The same calculation can be written with different processor instructions, and in a different order. The compiler now reads memory inside the instruction that needs the value, uses one instruction for "not this, and that", and adds long sums so that the number that arrives last is added last. That way less work has to wait.
compared_with: The same six algorithms in C (gcc and clang) and safe Rust, fully optimised for the same processor and with the same results required, plus the compiler before this change in the same measurement.
faster_where: On one shared 2-core machine. SHA-256 went from 0.77× to 0.95× of the best reference, so it is still slower than gcc. The other tests did not change beyond the noise. Image blur is 1.30×, pointer chasing 1.00×, sparse product 0.99×, prime sieve 0.97× and matrix product 0.88×.
title_es: Elegir mejores instrucciones, regla por regla
result_es: SHA-256 pasa de 0,77× a 0,95×.
how_es: El mismo cálculo se puede escribir con instrucciones distintas del procesador y en otro orden. El compilador ahora lee la memoria dentro de la instrucción que necesita el valor, usa una sola instrucción para «no esto, y aquello», y suma las cadenas largas de forma que el número que llega el último se sume el último. Así hay menos trabajo esperando.
compared_with_es: Los mismos seis algoritmos en C (gcc y clang) y Rust seguro, con optimización completa para el mismo procesador y exigiendo los mismos resultados, además del compilador anterior en la misma medición.
faster_where_es: En una sola máquina compartida de 2 núcleos. SHA-256 pasó de 0,77× a 0,95× de la mejor referencia, así que sigue siendo más lento que gcc. Las demás pruebas no cambiaron más allá del ruido. El desenfoque de imagen queda en 1,30×, seguir punteros en 1,00×, el producto disperso en 0,99×, la criba de primos en 0,97× y el producto de matrices en 0,88×.
---

# Instruction selection for scalar code

**Hypothesis and kill test** (written first, in the claim): SHA-256 and the sparse product lose time to instructions a better selection avoids. Remove any rule that gains under 1% on every kernel and does not shrink the code. Drop the line if SHA-256 stays under 0.95× with all rules.

**Outcome:** SHA-256 reaches 0.954× [0.953, 0.955], just over the limit; an earlier run of the same rules plus three later removed gave 0.953×. The hypothesis was **wrong for the sparse product**: its loop now has one instruction less and takes the same time. Rules and designs: [design](../../notes/design/scalar-selection.md).

## Kernels

`ROUNDS=15`, old (31ca74a) and new compiler interleaved in the same run ([`results.json`](results.json)). Medians in ms.

| Kernel | Before | After | gcc | clang | Rust | Fastest ÷ after | Program size (bytes) |
|---|---|---|---|---|---|---|---|
| blur | 0.432 | 0.434 | 0.566 | 0.833 | 0.862 | 1.30× [1.30, 1.31] | 2681 → 2697 |
| chase | 6.023 | 6.026 | 6.024 | 6.170 | 6.171 | 1.00× [1.00, 1.00] | 1726 → 1614 |
| matmul | 2.877 | 2.856 | 3.057 | 2.605 | 2.520 | 0.88× [0.88, 0.89] | 2847 → 2671 |
| sha256 | 1.258 | 1.015 | 0.969 | 1.054 | 1.063 | 0.95× [0.95, 0.95] | 3489 → 3265 |
| sieve | 7.035 | 7.033 | 7.235 | 7.015 | 6.827 | 0.97× [0.95, 0.99] | 2079 → 1935 |
| spmv | 0.245 | 0.245 | 0.246 | 0.244 | 0.251 | 0.99× [0.97, 1.00] | 2875 → 2715 |

Geometric mean **1.010× [1.003, 1.014]**, before 0.974× [0.967, 0.981]. The intervals cover this run only. Peak memory is unchanged.

**Do not compare with the previous run's 1.000×:** that was another processor. The compiler of that run scores 0.974× here. Matmul, 1.06× there, is 0.88× here with practically the same code, because clang and Rust do better on this machine.

## Each rule alone

Time with one rule switched off ÷ time with all, median of 15 interleaved processes ([`ablation.py`](ablation.py); the switches were in a private copy of the compiler and are not published). Differences under about 2% are noise here. The sieve moves more.

| Rule switched off | sha256 | Other kernels | SHA-256 size | Decision |
|---|---|---|---|---|
| Chains in arrival order, with factoring | 1.219 | 0.985–1.005 | same | keep |
| Factoring only | 1.156 | 0.988–0.999 | same | keep |
| `!a & b` | 1.016 | 0.982–1.001 | same | keep |
| Loads inside their user | 0.995 | 0.990–1.003 | +128 bytes | keep: smaller |
| 32-bit constants | 0.997 | 0.989–1.001 | +32 bytes | keep: smaller |
| Short jumps | 0.999 | 0.977–0.998 | +192 bytes | keep: smaller |
| One jump per loop turn | 0.997 | 0.983–1.003 | same | **removed** |
| Choice of the delayed copy | 1.006 | 0.986–1.004 | same | **removed** |
| Values next to their use | 0.993 | 0.988–1.002 | same | **removed** |

- With all three removed, SHA-256 takes 0.999 of the time, blur 1.037 and the sieve 1.024. The last two looked like losses, so the final benchmark above was the check: there both equal the compiler before this work (0.434 against 0.432 ms, 7.033 against 7.035).
- **Comparing memory with a constant in one instruction** looks better and is worse: the sieve took 7.21 to 7.26 ms with it and 6.99 to 7.11 without, at five code placements, 11 runs each. Only register comparisons do it now.
- **Counting loop turns to decide what stays in registers:** SHA-256 1.036 ms against 1.025. Removed.

## Soundness

- **Designed against:** a load done later than written could see a newer value. The allocator's independent checker now rejects that, for every program compiled.
- **The fuzzer did not reach these shapes.** It now writes loops that carry several values, mix them in long chains, read an element before overwriting it and compare elements with each other.
- **19 faults injected** in the new code. The first round left 7 uncaught. One showed no fault at all (it only missed an opportunity) and was rewritten. One could not change any result and was dropped, with a rule left as a precaution. One went with the removed rule that it tested. The rest needed new test cases. My first directed test also had two mistakes that made it blind: the value it held had a second use, and signed and unsigned comparisons happened to give the same count. The full list was then run on the final compiler: all 81 faults, 17 of them new, are caught.
- `tests/run/memory_operands.opt` has outputs computed with exact integers in Python and also runs with 100 random register placements (new `//! stress: N` line).
- **Runs with the final compiler:** 19,000 fuzzed programs (seeds 202612410000, 202612420000 and 202612430000), each built twice. In 103 of them the generator had written a constant outside its type, which the compiler rightly rejected; corrected and run again, they match. No mismatch otherwise. 92,431 false statements, none accepted. Before the change: 6,000 programs, no mismatch.

## Found on the way

An expression of 1,000 terms with 2,000 loads takes about 18 s to compile, before and after this work. It is on the roadmap.

---
title: Loops with an if, many elements at a time
date: 2027-01-01 15:55
verdict: promising
milestone: 1
summary: A loop that contains an if was about 8 times slower than the same loop written with the select function, because the compiler handled its elements one by one. Now it computes both sides for many elements at once and keeps the right result. At 1,000 elements 16 of 19 common loops run 2.7 to 84 times as fast as before, and 12 of them beat the best of gcc, clang and Rust. Three loops did not change and remain behind, and loops of up to 7 elements can be up to 1.9 ns slower.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: counting with if costs the same as with select (67 ns per 1,000 elements; before 710 and 90); 16 of 19 loops with an if 2.7× to 84× as fast as before, 0.78× to 17.8× the best reference; the other 3 as before, 0.15× to 0.93×; the six kernels compile to the same bytes
baseline: the compiler at 82f5258, and the fastest of gcc, clang and Rust per loop (C allowed to reassociate the float sum, Rust with algebraic_add)
closes: [an if in a loop turned into a selection, select on floats, float and unsigned comparisons in vector loops]
opens: [skip a vector when no element needs the work, position of the largest element, learning from a condition on an array element]
cost: not captured
how: A processor can work on up to 32 numbers with one instruction, but not if each of them may take a different path. The compiler now computes both paths for all of them and lets the condition choose each result. That is only safe if nothing can go wrong on the path that was not meant to run, so the compiler must first prove that every element it touches exists, without using the condition. It also estimates whether the extra work pays, and leaves the loop alone if not.
compared_with: The same compiler before the change, and the same loops in C (gcc and clang) and Rust at their highest normal settings, on 1,000 elements with a condition that holds for 0, 1, 10, 50 and 100% of them. We chose the 19 loops ourselves, as examples of counting, adding, limiting, copying and searching.
faster_where: With 1,000 elements, 16 of the 19 loops run 2.7 to 84 times as fast as before. Against the best of C and Rust, six loops on single bytes are 1.4 to 18 times as fast, and the ten others between 0.78 and 1.4 times. Three loops did not get faster. Two do a lot of work behind the condition, where gcc is up to 6.7 times as fast because it can skip groups that need no work; one looks for the position of the largest element, where we reach 0.45 to 0.78 times the best. With 7 elements or fewer and a condition that almost never holds, loops take up to 1.9 billionths of a second more than before. All on one shared machine.
title_es: Bucles con un if, muchos elementos a la vez
result_es: 16 de 19 bucles con if, de 2,7 a 84 veces más rápidos que antes con 1.000 elementos.
how_es: Un procesador puede trabajar con hasta 32 números en una sola instrucción, pero no si cada uno puede seguir un camino distinto. Ahora el compilador calcula los dos caminos para todos y deja que la condición elija cada resultado. Eso solo es seguro si nada puede salir mal en el camino que no debía ejecutarse, así que antes debe demostrar que todos los elementos que toca existen, sin usar la condición. También estima si el trabajo extra compensa y, si no, deja el bucle como estaba.
compared_with_es: El mismo compilador antes del cambio, y los mismos bucles en C (gcc y clang) y Rust con sus ajustes normales más altos, con 1.000 elementos y una condición que se cumple en el 0, 1, 10, 50 y 100 % de ellos. Los 19 bucles los elegimos nosotros, como ejemplos de contar, sumar, limitar, copiar y buscar.
faster_where_es: Con 1.000 elementos, 16 de los 19 bucles van entre 2,7 y 84 veces más rápido que antes. Frente al mejor de C y Rust, seis bucles sobre bytes van entre 1,4 y 18 veces más rápido, y los otros diez entre 0,78 y 1,4 veces. Tres bucles no mejoran. Dos hacen mucho trabajo detrás de la condición, y ahí gcc es hasta 6,7 veces más rápido porque sabe saltarse los grupos que no lo necesitan; el tercero busca la posición del elemento mayor, y nos quedamos entre 0,45 y 0,78 veces el mejor. Con 7 elementos o menos y una condición que casi nunca se cumple, los bucles tardan hasta 1,9 milmillonésimas de segundo más que antes. Todo en una sola máquina compartida.
---

# An `if` inside a loop

**Hypothesis and kill test** (written first, in the [claim](../../coordination/README.md)): turning the branches of an innermost loop into selections, only when the result vectorises, gives loops with `if` the speed of `select` and at least 1.0× the best reference on most of a set of common loops. Drop it if counting with `if` stays over 1.2× the time of `select`, if any loop gets over 1.1× slower than before at any probability of the branch and no general cost rule avoids it, or if an unsafe read is found that the proof rule cannot exclude.

**Outcome:** kept. Counting costs the same both ways. 12 of 19 loops beat the best reference. At 1,000 elements the worst loop found takes 1.09× as long as before. **In very short loops the 1.1× is exceeded** (below), and the rule that avoids it there costs more elsewhere. No unsafe read was found.

Designs, the proof rule and the cost model: [design](../../notes/design/if-conversion.md).

## Loops of 1,000 elements

ns per loop, median of 11 interleaved processes, each the best of 15 repetitions ([`ifs.py`](ifs.py), [all numbers](results.txt), [raw](results.json)). "After" and the ratios give the range over conditions that hold for 0, 1, 10, 50 and 100% of the elements.

| Loop | Before, 0% | Before, 1% | Before, 50% | After | Before ÷ after | Best reference ÷ after |
|---|---|---|---|---|---|---|
| `count_i32` | 273 | 399 | 933 | 68 to 72 | 3.9 to 13.0× | 1.25 to 1.36× |
| `count_u8` | 274 | 399 | 948 | 21 to 22 | 12.3 to 45.7× | 6.44 to 6.74× |
| `sum_i32` | 277 | 403 | 923 | 98 to 104 | 2.7 to 9.1× | 0.89 to 0.93× |
| `sum_other` | 269 | 359 | 794 | 98 to 101 | 2.7 to 7.9× | 0.91 to 0.93× |
| `sum_other_u8` | 269 | 360 | 793 | 20 | 13.4 to 39.6× | 8.56 to 17.80× |
| `sum_f64` | 402 | 501 | 712 | 121 | 3.3 to 8.2× | 1.12 to 1.13× |
| `and_i32` | 269 | 360 | 881 | 93 | 2.9 to 9.5× | 1.09× |
| `or_u8` | 692 | 720 | 993 | 44 to 45 | 6.1 to 22.6× | 3.99 to 12.11× |
| `max_i32` | 276 | 358 | 794 | 59 to 62 | 4.6 to 13.3× | 1.22 to 1.26× |
| `clamp_i32` | 294 | 392 | 904 | 27 to 28 | 10.3 to 33.1× | 1.34 to 1.41× |
| `threshold_u8` | 292 | 391 | 899 | 11 | 26.8 to 84.1× | 1.41× |
| `store_i32` | 272 | 408 | 895 | 65 | 4.2 to 13.8× | 0.80 to 0.91× |
| `store_u8` | 274 | 404 | 919 | 23 | 12.1 to 40.7× | 7.74 to 16.54× |
| `relu_f32` | 411 | 488 | 918 | 45 to 46 | 9.0 to 20.3× | 1.18 to 1.20× |
| `two_ifs` | 970 | 965 | 1191 | 195 to 200 | 4.7 to 6.1× | 0.78 to 0.79× |
| `steps_u8` | 269 | 409 | 1050 | 52 to 53 | 5.2 to 21.2× | 3.88 to 14.05× |
| `heavy_i32` | 269 | 369 | 1297 | 269 to 2481 | 1.0× | 0.15 to 0.43× |
| `heavy_f64` | 401 | 510 | 3423 | 401 to 6904 | 1.0× | 0.28 to 0.93× |
| `argmax` | 269 | 362 | 1003 | 269 to 1003 | 1.0× | 0.45 to 0.78× |

- **`sum_other_u8`, `store_u8`**: neither gcc nor clang uses vectors here. C cannot know that `b[i]` exists where the condition is false, and AVX2 has no masked load for bytes. Our compiler proves it. In `count_u8` and `or_u8` the gain over C is mostly the cheaper addition of bytes from the [reductions](../2027-01-01-reductions/README.md).
- **`store_i32`**: clang uses masked loads and stores (`vpmaskmovd`); we load, choose and store. **`sum_i32`, `sum_other`, `two_ifs`**: clang is faster at adding 32-bit numbers into 64 bits; the cause was not studied.
- **`heavy_i32`, `heavy_f64`**: the estimate says that computing everything could be slower, so the loop stays as it was. gcc tests whether any element of a vector needs the work (`vptest`). This is the next step.
- **`argmax`** carries the position of the largest element, which is not a sum or an extreme.
- These loops were written by the author of the change. They show what it does, not how often programs gain.

**Correction, later the same day:** the processor does learn much of these 1,000 elements, because every loop runs over them
thousands of times. The times "before" are for repeated data; on new data branches cost about twice as much
([measured](../2027-01-01-skip-empty-vectors/README.md)).

## When it pays

Chains of 1 to 48 steps behind a condition that holds for 0, 1, 10 and 50% ([`break_even.py`](break_even.py), [final](break_even.txt)). The worst loop that is changed takes 292 ns instead of 269. The [first cost model](break_even_before_window.txt) only counted instructions and let long chains of narrow lanes through at 0.57×; it was found by trying a probability of 0% and longer chains than it had been tuned with.

## Short loops

On rows of random numbers that the processor cannot learn ([`short.py`](short.py), [data](short.txt); columns: before, after, and a variant that always keeps the branches for the turns left over):

| | 0% | 1% | 10% | 50% |
|---|---|---|---|---|
| `count_i32`, 7 elements | 2.2 → 4.0 | 3.7 → 4.0 | 10.3 → 4.0 | 21.3 → 4.0 |
| `count_i32`, 20 elements | 11.2 → 4.4 | 14.1 → 4.4 | 32.1 → 4.4 | 72.4 → 4.4 |

Up to 7 elements nothing is done in vectors. If the condition almost never holds, the loop is up to 1.9 ns slower (0.53×); if it is hard to predict, up to 17 ns faster. In a loop of one element repeated on the same place, `store_i32` takes 2.0 ns instead of 0.4, because each store waits for the one before (`length-*.json`). Always keeping the branches for what is left over was tried and is worse from 7 elements on.

## Attempts to break it

- `fuzz.py`, with the new `branchy` (trees of `if`s with stores, sums, extremes, `continue`, kept conditions, NaN, and values that only fit their type behind the condition): 12,000 programs, no mismatch. `branchy` alone: about 4,000 programs of eight such loops over the versions of this change, 600 of them with the last, no mismatch. Every program is built twice, the second time with every possible branch flattened, whatever it costs.
- `prove_fuzz.py`: 185,156 false statements, none accepted.
- [`branch_guards_index.opt`](../../tests/run/branch_guards_index.opt): an index that is only valid behind the condition, far outside the memory of the program otherwise. Moving it would stop the program.
- Faults in `mutants.py`: all 22 new ones and the 34 of the vectoriser are caught in the end. Three were missed at first and needed new tests (a division that moves, the largest of negative numbers, a loop of exactly 64 turns). Five more cannot give a wrong result and were dropped; the brief lists them.
- Found while building it, before publishing: the marks of every other loop in the function were lost after the first one; conditions kept in variables and rows of `if`s could take exponential time; a loop with a constant length lost its vector form.

## Cost

Checking takes 1.02× and building 1.06× as long on average; 1.74× at most, on the test made of such loops ([data](times.txt)). The six kernels compile to the same bytes, so the benchmark was not run again.

## Not done

- Everything is measured on one shared host.
- Nobody else has reviewed it. The rule that lets a load leave its condition is new trusted code.

---
title: Skipping the groups that need no work
date: 2027-01-01 22:52
verdict: promising
milestone: 1
summary: A loop that does a lot of work behind an if used to handle its elements one by one. Now it asks once for each group of 4 to 32 elements whether any of them needs the work, and skips the group if not. On data that the processor has not seen before, 25 such loops run 1.2 to 29 times as fast as before, whatever share of the elements needs the work. If the same small array is processed again and again, two of them can take up to 1.4 times as long, and with one element in every four needing the work, up to twice as long.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: 25 loops with much work behind a condition 1.2× to 29× as fast as before on 250,000 elements at every random share, 0.70× to 28× on 1,000 elements repeated; the integer one where gcc was 6.7× ahead is now at 0.57× to 1.08× the best reference, the square roots at 0.59× to 1.51×; the six kernels compile to the same bytes
baseline: the compiler at 29c4c0a, and the fastest of gcc, clang and Rust per loop
closes: [skip a vector when no element needs the work]
opens: [hand a group with work to the scalar loop, say how often a condition holds]
cost: not captured
how: A processor can work on 4 to 32 numbers with one instruction, but then it does the work for all of them, also if only one in a hundred needs it. The compiler now finds out which part of a loop only matters where the condition holds. Before that part it asks one question for the whole group, and if no element needs the work it jumps to the next group.
compared_with: The same compiler before the change, and for nine loops also gcc, clang and Rust at their highest normal settings. We chose the loops ourselves. Each ran on 1,000 elements over and over, which lets the processor learn what comes next, and on 250,000 elements, which does not.
faster_where: On 250,000 elements all 25 loops that changed are faster at every share from 0 to 100%, between 1.2 and 29 times. On 1,000 elements repeated, long calculations with square roots of 64-bit numbers take up to 1.4 times as long as before when 10 to 30% of the elements need them. If exactly one in every four elements does, in a regular pattern, loops can take twice as long. Against the best of C and Rust, the five nine-loop examples that changed are between 0.57 and 24 times as fast. In two more, with a medium amount of rare work, gcc is still up to 8 times as fast, because it takes a risk that we do not take. All on one shared machine.
title_es: Saltarse los grupos que no necesitan trabajo
result_es: Los bucles con mucho trabajo detrás de una condición van entre 1,2 y 29 veces más rápido con datos nuevos; con los mismos datos repetidos, alguno tarda hasta el doble.
how_es: Un procesador puede trabajar con entre 4 y 32 números en una sola instrucción, pero entonces hace el trabajo para todos, aunque solo lo necesite uno de cada cien. Ahora el compilador averigua qué parte de un bucle solo importa donde se cumple la condición. Antes de esa parte hace una sola pregunta para todo el grupo y, si ningún elemento necesita el trabajo, salta al grupo siguiente.
compared_with_es: El mismo compilador antes del cambio y, en nueve bucles, también gcc, clang y Rust con sus ajustes normales más altos. Los bucles los elegimos nosotros. Cada uno se midió con 1.000 elementos una y otra vez, lo que permite al procesador aprender qué viene después, y con 250.000, lo que no se lo permite.
faster_where_es: Con 250.000 elementos, los 25 bucles que cambian son más rápidos con cualquier proporción, del 0 al 100 %, entre 1,2 y 29 veces. Con 1.000 elementos repetidos, los cálculos largos con raíces cuadradas de 64 bits tardan hasta 1,4 veces más que antes cuando los necesita entre el 10 y el 30 % de los elementos. Si los necesita exactamente uno de cada cuatro, en un patrón regular, algunos bucles pueden tardar el doble. Frente al mejor de C y Rust, los cinco ejemplos de nueve que cambian van entre 0,57 y 24 veces su velocidad. En otros dos, con una cantidad media de trabajo poco frecuente, gcc sigue siendo hasta 8 veces más rápido, porque asume un riesgo que nosotros no asumimos. Todo en una sola máquina compartida.
---

# Skipping the groups that need no work

**Hypothesis and kill test** (written first, in the claim): testing once per vector whether any element needs the work
behind a condition, and jumping over it if none does, makes loops with rare, heavy conditions at least 0.9× the best of gcc,
clang and Rust (before: 0.15× to 0.93×), and lets more loops be vectorised. Drop it if a loop gets over 1.1× slower than
before at any frequency and no general cost rule avoids it, or if the work cannot be told apart by a rule that is easy to check.

**Outcome:** kept, with two reservations.

1. **The 0.9× is only partly met.** With a condition that holds for 0 to 3% of the elements, `heavy_i32` is at 0.57× to
   1.08×, `divide_f32` at 0.67× to 1.09×, and `heavy_f64` and `two_conditions` at 0.87× or more. At 1% gcc spends about half as
   much on each group that does need work; the cause was not studied.
2. **The 1.1× is exceeded when the processor has learnt the data.** A stricter cost rule (limit 1.1) was tried and avoids
   most of it, but it leaves all square roots of `f64` scalar, which gain at every share on new data. We chose the gain.

Designs, the rule that finds the work, and the cost model: [design](../../notes/design/skip-empty-vectors.md).

## Nine loops against gcc, clang and Rust

Ranges over conditions that hold for 0, 1, 3, 10, 20, 50 and 100% of the elements, in random order. Median of 7 interleaved
processes, each the best of 15 repetitions ([`rare.py`](rare.py); [1,000 elements](rare-1000.txt),
[250,000](rare-250000.txt)). Under 10% is noise at 250,000 elements, sometimes more.

| Loop | Before ÷ after, 1,000 | Before ÷ after, 250,000 | Best reference ÷ after, 1,000 | Best reference ÷ after, 250,000 |
|---|---|---|---|---|
| `heavy_i32` | 1.8 to 5.5× | 2.0 to 8.2× | 0.57 to 0.97× | 0.62 to 1.08× |
| `heavy_f64` | **0.66** to 3.7× | 1.3 to 2.8× | 0.59 to 1.03× | 0.87 to 1.51× |
| `two_conditions` | 1.9 to 5.1× | 1.7 to 10× | 0.75 to 1.33× | 0.61 to 2.36× |
| `divide_f32` | 2.8 to 6.5× | 2.4 to 11.6× | 0.67 to 1.09× | 0.60 to 1.05× |
| `chain_u8` | 0.95 to 7.9× | 0.93 to 11× | 3.2 to 23× | 4.1 to 24× |
| `sum_of_work`, `or_else_copy` | same code | same code | 0.97 to 1.10× | 0.68 to 1.20× |
| `count_and_work` | same code | same code | 0.34 to 1.26× | 0.41 to 1.57× |
| `chain_f32` | same code | same code | 0.24 to 1.00× | 0.13 to 1.04× |

- **The last two** have 5 to 9 cycles of work for a vector, less than one wrong guess costs, so they compute everything as
  before. gcc jumps, and is 2 to 8 times as fast at 0 and 1%. At 10% on new data it is 1.6 to 1.7 times as slow as we are.
  Nothing in the program tells the compiler which case it is in.
- clang and Rust always compute everything and store through a mask. At 0% on 250,000 elements they are 20 to 30 times
  slower than at 1%, probably because such a store to memory that nobody has touched is slow. They are not the best
  reference there.

## Chains of steps, at more frequencies

27 chains of 1 to 48 steps, nine random shares, and one element in every 4, 8 or 16 ([`break_even.py`](break_even.py);
[1,000](break_even-1000.txt), [250,000](break_even-250000.txt)). Loops that compile to the same bytes are left out. Two of the
27 changed only in what runs after the main loop; the figures below are for the other 25.

| | 1,000 elements, repeated | 250,000 elements |
|---|---|---|
| 0 to 100% in random order, before ÷ after | 0.70 to 28×; 5 of 225 under 0.91× | 1.19 to 29×; none under 1 |
| 0% | 2.1 to 12× | 1.8 to 18× |
| one in every 4, 8 or 16 | 0.50× at worst | 0.52× at worst |

**Slower:** two and three square roots of `f64` in a row, at 10 to 30%, on 1,000 elements repeated: up to 1.43 times as long.
Regular patterns in which every vector has exactly one element with work: up to twice as long, for square roots and
divisions of `f64` and for long chains on `i32` and `i64`. The branches are learnt there and cost nothing, and the vector
does the work of four or eight elements for one.

## A mistake in our earlier measurements

The run on [loops with an `if`](../2027-01-01-if-conversion/README.md) says that its 1,000 elements were in an order that
the processor cannot learn. It can, to a good part: `heavy_f64` at 10% takes 0.78 ns for each element if the same 1,000 come
again and again, and 1.69 ns if there are 250,000. That run's numbers stand for repeated data. On new data, branches are
worse than it says, so its gains over the branches are probably larger; not measured.

## Attempts to break it

- `fuzz.py`: the first 6,000 programs gave two mismatches: a partial maximum that no vector joined gave its starting
  value, and the compiler stopped on a loop in which nothing is needed. Both are fixed. 12,000 programs since then, 6,000 of
  them with the final version: none.
- `prove_fuzz.py`: 92,300 false statements, none accepted.
- 1,000 programs of eight `branchy` loops each, and 300 of eight reductions, with the final version: no mismatch. An
  earlier version of these found that the compiler could take for ever: following both sides of every choice doubled the time with
  each condition. [`skip_many_conditions.opt`](../../tests/run/skip_many_conditions.opt) did not build in 70 s and now takes 0.03 s.
- Every program is built a second time with every possible jump, whatever it costs. A sample of 480 `branchy` loops then
  had 222 jumps.
- [`skip_empty_vectors.opt`](../../tests/run/skip_empty_vectors.opt): one case for each thing that can go wrong, with 24
  random register placements.
- Faults in `mutants.py`: all 15 new ones and the 56 of the vectoriser, the branches and the masks are caught, by the directed
  tests alone. Three of the new ones were missed at first and needed new tests. Four more were dropped: three only make
  code slower, and one cannot be reached.

## Cost

Checking takes as long as before (1.005× on average, noise), building 1.02× on average, 1.6× at most
([data](times.txt)). The six kernels and 17 of the 19 loops of the run on `if` compile to the same bytes, so the benchmark was
not run again. The other two are `heavy_i32` and `heavy_f64`.

## Not done

- Everything is measured on one shared host, and nobody else has reviewed it. The rule that says what may be skipped is new
  trusted code.
- Handing a group to the scalar loop (design B): better for `f64` roots, and it could serve loops that no vector can do.

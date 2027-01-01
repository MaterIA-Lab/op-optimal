---
title: Wrong 64-bit results after reordering a chain with constants
date: 2026-12-31 16:20
verdict: diagnostic
milestone: 0
summary: The compiler merged a few hours earlier could lose the upper half of a 64-bit number when a program mixed 32-bit values and constants with "exclusive or". Two of 12,000 random programs showed it. It is fixed, with a test that fails without the fix.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: none
result: 1 bug fixed; 12,000 fuzzed programs with no mismatch afterwards
baseline: the compiler at 678e681
cost: not captured
how: Two sessions wrote the same optimisation without knowing of each other. Joining the random-program generators of both and running them on the merged compiler produced shapes that neither had tried alone, and two programs printed wrong numbers.
compared_with: The compiler before the optimisation, the second independent version of it, and a simple interpreter that works out the right answer. All three agreed against the merged compiler.
faster_where: Nothing was timed. This is a correction of wrong results, not a speed change.
title_es: Resultados de 64 bits incorrectos al reordenar una cadena con constantes
result_es: 1 fallo corregido. 12.000 programas aleatorios sin discrepancias después.
how_es: Dos sesiones escribieron la misma optimización sin saberlo. Al juntar los generadores de programas al azar de ambas y pasarlos por el compilador publicado salieron formas que ninguna había probado, y dos programas imprimieron números incorrectos.
compared_with_es: El compilador anterior a la optimización, la segunda versión independiente y un intérprete sencillo que calcula la respuesta correcta. Los tres coincidían frente al compilador publicado.
faster_where_es: No se midió ningún tiempo. Es la corrección de resultados incorrectos, no un cambio de velocidad.
---

# The type of a constant says nothing

**The bug**, in `chains.rs`, merged with [scalar selection](../2026-12-31-scalar-selection/README.md): a new value made from two values "of one type" was given that type. Value numbering keeps one constant for every type that uses its value. The `-1` that `x - 1` creates on a `u32` is therefore also the `u64` with all bits set, and it is labelled `u32`. A chain such as

```
u64(a[0]) ^ 0xffffffffffffffff ^ u64(a[1])      // a holds u32
```

joined the constant with a `u32` first, called the result a `u32`, and the back end then used a 32-bit instruction. It printed 4294967293 where the answer is 18446744073709551613.

The brief already listed the trap ("judge constants by value"), from the vectoriser.

**Consequences.** Wrong numbers. We found no out-of-bounds access from it, but an index computed this way would be wrong after its proof, so memory safety was at risk for the hours it was in `main` (from 14:09 UTC).

**The fix.** `meet` looks at the value of a constant, and two constants are folded into one. The rest of the compiler was read for the same mistake: the vectoriser and `narrow` in `x64.rs` judge constants by value, and comparisons with constants are not folded.

**How it was found.** Fuzzing had passed 19,000 programs when it was merged and 6,000 more here with an independently written generator. The bug showed in 2 of 12,000 programs when both generators ran together (seeds 202612313205728 and 202612313205755, with the generator in this commit).

**Tests.** `tests/run/constant_type.opt` prints wrong numbers with the old compiler. A fault that puts the mistake back is in `tests/mutants.py`; the first version of the test missed it, because folding the constants hid it, so a chain with one constant was added. The two generators (`late`, `mixer`) and `tests/run/instruction_selection.opt` come from the second version of the optimisation.

**A false alarm on the way.** The automatic checks rejected the first push of this fix: seed 50025 differed. There the compiler was right, and so was every earlier version. The evaluator in `tests/fuzz.py` took an element of `knob` at its first value although an earlier statement had changed it. The correct number was worked out separately in exact integers. The evaluator now reads the element when the loop runs.

**Afterwards:** 12,000 fuzzed programs (seeds 202612313400000 and, with the corrected evaluator, 202612313500000), each built twice, no mismatch.

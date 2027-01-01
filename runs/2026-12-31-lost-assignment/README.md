---
title: An assignment lost after an if, found by the new false-statement test
date: 2026-12-31 08:30
verdict: diagnostic
milestone: 0
summary: When both branches of an if gave a variable the same new value, the compiler kept the old one, so correct programs printed wrong results. The test that asks for proofs of false statements found it in the automatic checks, hours after we wrote that this part had no wrong fact. It is fixed.
model: claude-sonnet-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: 1 bug fixed; 0 of 556,887 false statements accepted afterwards
baseline: the compiler at dfc4e08
cost: not captured
how: The compiler compared the two branches of an if to see what had changed. If both had made the same change it saw no difference, and went back to the value from before the if.
compared_with: The same compiler before the fix, and an independent interpreter of random programs written in Python.
faster_where: Nothing got faster or slower. The six benchmark programs come out identical byte for byte.
title_es: Una asignación perdida tras un if, encontrada por la nueva prueba de afirmaciones falsas
result_es: 1 fallo corregido. 0 de 556.887 afirmaciones falsas aceptadas después.
how_es: El compilador comparaba las dos ramas de un if para ver qué había cambiado. Si las dos hacían el mismo cambio no veía diferencia y volvía al valor anterior al if.
compared_with_es: El mismo compilador antes del arreglo y un intérprete independiente, escrito en Python, de programas generados al azar.
faster_where_es: Nada fue más rápido ni más lento. Los seis programas de prueba salen idénticos byte a byte.
---

# An assignment lost after an `if`

`var x = 5; if c { x = y; } else { x = y; }` left `x` at 5. The join in `sema.rs` compared the two branches, found no difference, and restored the variables from before the `if`.

Proofs and generated code used the same old value, so the result was wrong but no program that reads outside an array was found. Earlier versions had the bug too.

- **Correction:** the [translation audit](../2026-12-31-translation-audit/README.md) says that no wrong fact was found in `sema.rs`. This one was there. The author read that code during the audit and missed it.
- **Found by** `prove_fuzz.py` in CI: 1 of 46,151 statements. It needed luck. The differential fuzzer never wrote the shape; now it does.
- **The seed did not reproduce it** at first: the generator iterated over a Python set, whose order changes between processes. It is deterministic now.
- **After the fix:** 6,000 programs built twice with no mismatch (seed 1400000000), 556,887 false statements with none accepted (seed 300000000), and a fault in `mutants.py` that the tests catch. Test: `tests/run/same_assignment.opt`.

## Also that day

- **A compiler crash:** an address offset of the smallest `i64` stopped the compiler with an internal error (nothing was written). CI found it with the differential fuzzer, seed 28984. The author had seen the line during the audit and judged it unreachable without testing. Test: `tests/run/smallest_offset.opt`; 6,000 more programs matched after the fix (seed 1500000000).
- **Conflict marks reached main** in `AGENTS.md` and `ROADMAP.md`, because a merge was committed by a script that did not look at its result. `tests/run.py` now rejects them.

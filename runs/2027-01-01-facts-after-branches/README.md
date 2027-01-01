---
title: Remembering what is true after an if
date: 2027-01-01 08:54
verdict: promising
milestone: 0
summary: The compiler forgot what it knew when the two paths of an if met again, so it rejected correct programs. Of 24 common programs written by an AI that had only read our guide, 11 correct ones failed for this reason; now all 11 are accepted and print the right result. None of 554,626 false statements was accepted. Speed of the generated programs does not change.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: 11 of 11 correct programs rejected for this reason are now accepted (21 of 24 first drafts pass, before 9); 0 of 554,626 false statements accepted; checking takes 1.07× as long on average, 1.31× at most on existing programs
baseline: the compiler at d77dec4
closes: [facts lost after an if, messages that use one name for two values]
opens: [an if in a loop turned into a selection, conditions on array elements]
cost: not captured
how: To accept a program without safety checks, the compiler must prove facts such as "this counter never passes the end of the list". When an if changed the counter on one path only, it dropped everything it knew about it. Now it remembers both paths, proves the fact on each one separately, and has every proof checked again by a small independent program. Error messages now say on which path the proof fails.
compared_with: The same compiler before the change, on 24 first drafts written by an AI that had read only the documentation and could not compile, and on 12 more written to exercise the change. Three designs were compared, a cheap summary of both paths, a full look at each path, and both together.
faster_where: This is about which programs are accepted, not about speed; the six speed tests produce exactly the same program as before. The summary alone fixes 8 of the 11 programs, and looking at each path fixes all 11 but gives up with 8 or more ifs in a row. Together they fix all 11 and handle 24 in a row in about 0.03 seconds. Checking a program takes 7% longer on average. The worst case we built, 64 ifs in a row with nothing provable, takes 3.6 seconds instead of 0.04. Three of the 24 drafts still fail because of a missing declaration, which is a mistake in the program.
title_es: Recordar lo que es cierto después de un if
result_es: 11 de 11 programas correctos que antes se rechazaban ahora se aceptan.
how_es: Para aceptar un programa sin comprobaciones de seguridad, el compilador debe demostrar cosas como "este contador nunca pasa del final de la lista". Cuando un if cambiaba el contador solo en uno de los caminos, olvidaba todo lo que sabía de él. Ahora recuerda los dos caminos, demuestra el hecho en cada uno por separado y un pequeño programa independiente vuelve a comprobar cada demostración. Los mensajes de error dicen ahora en qué camino falla.
compared_with_es: El mismo compilador antes del cambio, con 24 primeros borradores escritos por una IA que solo había leído la documentación y no podía compilar, y con 12 más escritos para ejercitar el cambio. Se compararon tres diseños, un resumen barato de los dos caminos, una revisión completa de cada camino, y los dos juntos.
faster_where_es: Aquí importa qué programas se aceptan, no la velocidad; las seis pruebas de velocidad producen exactamente el mismo programa que antes. El resumen solo arregla 8 de los 11 programas, y mirar cada camino arregla los 11 pero se rinde con 8 o más if seguidos. Juntos arreglan los 11 y resuelven 24 seguidos en unos 0,03 segundos. Revisar un programa tarda un 7 % más de media. El peor caso que construimos, 64 if seguidos sin nada que se pueda demostrar, tarda 3,6 segundos en vez de 0,04. Tres de los 24 borradores siguen fallando porque les falta una declaración, que es un error del programa.
---

# What is known after a branch

**Hypothesis and kill test** (written first, in the claim): keeping what each branch leaves as a case split, checked by the same kernel, makes correct programs with ordinary `if`s provable. Drop it if fewer than half of the rejected correct programs become provable, if checking an existing program takes over 1.5× as long, or if any false statement is accepted.

**Outcome:** kept. 11 of 11, 1.31× at most, and none accepted. Designs, rules and what must be trusted: [design](../../notes/design/facts-after-branches.md).

It was chosen before the first open item of the roadmap (WebAssembly) because nearly half of the programs of a new user were rejected, and every later demo is written in the language.

## The programs

[`programs/`](programs/) holds the 24 first drafts, unedited, and [`result.txt`](programs/result.txt) what each compiler says. The agent read `SPEC.md` and the guide **without the paragraph that warned about this limit**, so it wrote what came naturally. One agent of one model wrote them: another could write differently.

| | Before | After |
|---|---|---|
| Accepted | 9 | 21 |
| Correct, rejected because of a branch | 11 | 0 |
| Correct, rejected by a weakness of the proof search | 1 | 0 |
| Missing `effects alloc` | 3 | 3 |

The 21 accepted ones print what their author expected. The other three do too, once the effect is declared.

## Attempts to break it

- `prove_fuzz.py`, which now also writes `bool` variables and false statements with `||`: 554,626 false statements, none accepted. Older versions of this change: 92,495 more, none accepted.
- `fuzz.py`, with the new `cursor` (an index moved by branches, selections and loops that stop early, then used without a mask): 12,000 programs and 3,000 of `cursor` alone, no mismatch. In those that never trap, the checks left on such an index fell from 417 to 236, so the new proofs are used there.
- 29 false variants of [`after_branches.opt`](../../tests/run/after_branches.opt) ([`twins.py`](twins.py)): all rejected.
- Faults `facts:` and `cases:` of `mutants.py`: all caught in the end. Two were missed at first. One needed a new test, [`condition_arithmetic.opt`](../../tests/run/condition_arithmetic.opt): a condition can be true in exact arithmetic while its own sum overflows. The other removed a line that did nothing, and the line is gone.

## Cost

[`measurements.txt`](measurements.txt), from [`check_time.py`](check_time.py), [`rows.py`](rows.py) and [`worst.py`](worst.py). The kernels and all older test programs compile to the same bytes, so no benchmark was run.

## What it does not do

- A loop with an `if` is still not vectorised. The same count takes about 755 ns per 1,000 elements with `if` and 93 ns with `select` ([`count_if.opt`](count_if.opt)). Accepting the `if` makes this matter more. It is the proposed next step.
- `if a[i] < n` teaches nothing about `a[i]`. It must be given a name first.

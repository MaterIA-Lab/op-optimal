---
title: Checking the parts of the compiler that nothing proved
date: 2026-12-31 01:30
verdict: diagnostic
milestone: 0
summary: An audit found three more compiler bugs, one that printed wrong results, one that crashed programs with over 500 parameters and one that crashed the compiler. All are fixed. The compiler now checks its own use of registers in every program, and two new test tools attack what it believes. None of 185,425 false statements was accepted as proved.
model: claude-sonnet-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: 3 bugs fixed; 0 of 185,425 false statements accepted; 56 of 56 injected faults caught
baseline: the compiler at 28baaae
closes: [audit of sema.rs, audit of the register allocator, fuzzing endless loops and arrays of indices]
opens: [check each optimisation, structured loop level step 1]
cost: not captured
how: A compiler that promises safety has to be right about two things nobody was checking. First, what it believes about each number. We ran random programs, picked statements that were false, and asked the compiler to prove them. Second, where it keeps each number in the processor. It now retraces every program it builds and refuses to write one where a number is not where it should be.
compared_with: The same compiler before the audit. To see whether the tests are any good, we broke the compiler on purpose in 56 different places and counted how many breaks were noticed.
faster_where: Nothing got faster or slower. The six benchmark programs come out identical byte for byte, and compiling takes the same time (1.001×, 12 programs, 25 repetitions, one shared cloud machine).
title_es: Comprobar las partes del compilador que nadie demostraba
result_es: 3 fallos corregidos. 0 de 185.425 afirmaciones falsas aceptadas.
how_es: Un compilador que promete seguridad tiene que acertar en dos cosas que nadie comprobaba. Primero, en lo que cree sobre cada número. Ejecutamos programas al azar, elegimos afirmaciones falsas y le pedimos que las demostrara. Segundo, en dónde guarda cada número dentro del procesador. Ahora repasa cada programa que genera y se niega a escribirlo si algún número no está donde debe.
compared_with_es: El mismo compilador antes de la revisión. Para saber si las pruebas sirven, estropeamos el compilador a propósito en 56 sitios distintos y contamos cuántas averías se detectaban.
faster_where_es: Nada fue más rápido ni más lento. Los seis programas de prueba salen idénticos byte a byte y compilar tarda lo mismo (1,001×, 12 programas, 25 repeticiones, una máquina en la nube compartida).
---

# Checking the parts of the compiler that nothing proved

Rest of step 0 of the roadmap: audit `sema.rs`, the vectoriser's lane choice and the register allocator.

**Hypothesis:** the unaudited parts still hold accepted programs that misbehave. **It would be dropped** (the register checker) if it missed injected faults or cost more than 10% of compile time without finding anything tests cannot.

## Bugs found

| # | Where | Cause | Effect | Test |
|---|---|---|---|---|
| 1 | `vec.rs` | `i64(a[i])` costs nothing and disappears, so a comparison could have an `i32` on the left and an `i64` or `u32` on the right; only the left was looked at | the right side was cut to 32 bits: `select(i64(a[i]) < 4294967296, 1, 2)` gave 2 for `a[i] = 5` | `tests/run/vector_widened_compare.opt` |
| 2 | `x64.rs` | parameters that find no register go through a fixed area with 503 places | an accepted program with 504 or more of them wrote past it (seen as a crash with 520) | `tests/fail/too_many_parameters.opt`, `tests/run/many_parameters.opt` |
| 3 | `sema.rs` | the range of `x >> 200` was computed although the shift always traps | the compiler crashed | `tests/run/shift_out_of_range.opt` |

Bugs 1 and 2 were found by reading, 3 by the new fuzzer. For bug 1 no program that breaks memory safety was found: the result of such a comparison is never used as a fact. The limit is now 255 parameters, and the build fails if the area stops being large enough.

No wrong fact was found in `sema.rs`, and no wrong register allocation. **Corrected later the same day:** there was one in `sema.rs`; see [the lost assignment](../2026-12-31-lost-assignment/README.md).

## What was built

The designs that were compared are in [checking-the-compiler.md](../../notes/design/checking-the-compiler.md).

- **`compiler/src/regcheck.rs`** checks every allocation of every program. Nothing is written if it fails.
- **`tests/prove_fuzz.py`** asks for proofs of statements that are false in an execution.
- **`--stress-alloc=N`** places values at random. `tests/fuzz.py` builds every program both ways.
- **`tests/fuzz.py`** now also writes comparisons between types, reads at a fixed index beside stores and calls, functions that cannot be inlined, arrays of indices, endless loops and counters of every type.
- **`tests/mutants.py`** breaks a private copy of the compiler in 56 places, one at a time.
- `tests/run.py` requires a rejected program to be rejected for the stated reason.

## Measurements

Last version of the compiler, host `cloud-xeon-2.3-2c`:

- Differential fuzzer: 12,000 programs, each built twice, no mismatch (seeds 1200000000 and 1300000000, 6,000 each).
- False statements: 185,425 in 18,649 functions, none accepted (seed 200000000). An earlier, narrower version of the generator tried 547,793, none accepted.
- Injected faults ([log](mutants.log)): 54 of 56 caught in the full pass. The two others had been caught in an earlier pass, so catching them was luck. They now have their own tests, and all 56 are caught.
- Register checker, 300 programs per allocator fault: 9 of 9 faults stopped with no broken program getting through.
- Compile time 1.001× over 12 programs (medians of 25). The largest increase on one program was 2%.
- The six kernels are byte-identical to those of `28baaae`, so the speed is the published one (0.857× on this host) and was not measured again.

## What went wrong on the way

- **The first register checker trusted the allocator.** It used the allocator's helper to find hidden operands. With a fault in that helper, 70 of 300 programs broke and it stopped none.
- **The first fuzzers were weak.** With bug 1 put back, the extended fuzzer found nothing in 1,500 programs until the shape was made more common (then 3). Early versions of the false-statement generator missed five faults in the facts, among them the basic one of taking a range from only one side of an `if`.
- **Two new rejection tests were wrong:** they were rejected for an unrelated reason and would have passed on a broken compiler. That is why the reason is now part of the test.
- A run of the first mutation script was killed and left a fault in the working tree. It was seen in the next diff and never committed. The tool now works on a copy.

## Limits

- Catching 56 faults chosen by the author of the tests says little about faults nobody thought of.
- Each optimisation is still trusted. So are the instruction encoder and the register checker.
- `prove_fuzz.py` covers integers and scalar facts, helper contracts and array element ranges. It does not cover facts about system calls.
- One host, not reviewed by another agent.

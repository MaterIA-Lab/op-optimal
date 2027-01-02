---
title: Loops that run once, at full speed in the browser
date: 2027-01-02 08:50
verdict: promising
milestone: 2
summary: A browser first translates each function quickly and badly, and can only change to its good translation when the function is called again, so a long loop that runs once stayed slow to its end. The compiler now makes such loops pause after 1, 2, 4, 8 and so on turns, and the browser changes over in a pause. 16 programs written in the most direct way run 2.0 times as fast as before on average, and take 1.07 times as long as if the good translation had been there from the start.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: 16 programs that do their work once run 2.02× [1.99, 2.04] as fast as before, 1.19× to 4.01× each; before, they took 2.16 times as long as with the engine's good code alone, now 1.07 times, 1.14 at worst; the six kernels keep their speed; modules are 1.4 to 1.8 times as large
baseline: the same compiler with loops left where they are, in the same Node 22
closes: [loops written directly in main stay in the slow code of an engine]
opens: [the first call of a function that a page calls itself]
cost: not captured
speedup: 2.02
how: A loop that runs once becomes a function that does a limited number of turns, notes down where it was and returns. The program calls it again with twice as many turns, until the loop is done. Each return gives the browser the chance to put its good translation in place. Because the number doubles, a loop of a million turns needs about ten pauses, and they cost almost nothing.
compared_with: The same programs built without the change, and the same programs run with only the good translation from the start, which a web page cannot ask for. Six of them also in C, translated by clang with full optimisation. All in Node 22, which uses the engine of Chrome.
faster_where: Faster in all 16 programs, from 1.19× on a heat simulation to 4.0× on a hash calculation; 1.97× on average in the Chromium browser too, with 1.09× at worst. Against clang's C written the same way, 1.06× to 4.1× on six programs, because clang leaves the problem to the programmer. With the good translation from the start, clang is ahead in four of the six. Functions that are called many times do not change. We wrote the 16 programs ourselves, and all was measured on one shared machine.
title_es: Bucles que se ejecutan una sola vez, a toda velocidad en el navegador
result_es: 16 programas que hacen su trabajo de una sola vez van de media 2,0 veces más rápido que antes en el motor de Chrome, en una máquina compartida.
how_es: El navegador traduce primero cada función deprisa y mal, y solo puede pasar a su traducción buena cuando la función se llama otra vez. Un bucle que se ejecuta una vez se convierte ahora en una función que da un número limitado de vueltas, apunta por dónde iba y vuelve. El programa la llama de nuevo con el doble de vueltas, hasta terminar. En cada vuelta a casa el navegador puede colocar su traducción buena. Como el número se duplica, un bucle de un millón de vueltas necesita unas diez pausas, que no cuestan casi nada.
compared_with_es: Los mismos programas sin el cambio, y los mismos programas ejecutados solo con la traducción buena desde el principio, algo que una página web no puede pedir. Seis de ellos también en C, traducidos por clang con toda la optimización. Todo en Node 22, que usa el motor de Chrome.
faster_where_es: Más rápido en los 16 programas, desde 1,19× en una simulación de calor hasta 4,0× en un cálculo de tipo hash; en el navegador Chromium, 1,97× de media y 1,09× en el peor caso. Frente al C de clang escrito de la misma forma, entre 1,06× y 4,1× en seis programas, porque clang deja el problema en manos del programador. Con la traducción buena desde el principio, clang va por delante en cuatro de los seis. Las funciones que se llaman muchas veces no cambian. Los 16 programas los escribimos nosotros, y todo se midió en una sola máquina compartida.
---

# Loops that run once, at full speed in the browser

Design, alternatives and what must be trusted: [notes/design/hand-back.md](../../notes/design/hand-back.md). Code: `compiler/src/handback.rs`. Only WebAssembly changes.

## Written first, in the claim

- **Hypothesis:** a loop in a function that runs once can move to a function of its own that hands back its state after 1, 2, 4, ... turns, so the engine can swap in its good code between calls; such programs then run within 1.3× of the same module compiled only with the good compiler.
- **Drop it if** single loops stay over 1.5×, if kernels get over 2% slower, or if results differ for a reason the pass cannot fix.

None of the three happened: 1.14× at worst in Node, kernels between 0.99× and 1.00×, no different result.

## Speed

`C=1 ROUNDS=15 python3 bench/once.py`, medians over 15 interleaved processes ([table](once.txt), [data](once.json)). Milliseconds, and in brackets the time divided by that of the engine's good code alone (`node --no-liftoff`, module without the change).

| Program | Good code | Before | Now | Before / now |
|---|---|---|---|---|
| blur_once | 4.21 | 7.00 (1.66) | 4.71 (1.12) | 1.49× |
| collatz | 67.02 | 122.08 (1.82) | 69.05 (1.03) | 1.77× |
| few_long | 33.89 | 53.87 (1.59) | 35.15 (1.04) | 1.53× |
| fill_sum | 28.90 | 49.89 (1.73) | 30.28 (1.05) | 1.65× |
| mandel | 30.73 | 53.32 (1.74) | 31.89 (1.04) | 1.67× |
| matmul | 10.97 | 35.00 (3.19) | 12.49 (1.14) | 2.80× |
| mix | 7.24 | 31.95 (4.41) | 7.96 (1.10) | 4.01× |
| short_rows | 13.74 | 26.55 (1.93) | 14.03 (1.02) | 1.89× |
| sieve | 68.97 | 119.47 (1.73) | 75.15 (1.09) | 1.59× |
| sort | 32.64 | 123.82 (3.79) | 33.73 (1.03) | 3.67× |
| tiny_rows | 19.72 | 50.65 (2.57) | 21.76 (1.10) | 2.33× |
| *floyd* | 14.54 | 48.77 (3.35) | 16.57 (1.14) | 2.94× |
| *jacobi* | 19.27 | 25.46 (1.32) | 21.42 (1.11) | 1.19× |
| *lcs* | 33.03 | 79.40 (2.40) | 34.81 (1.05) | 2.28× |
| *lines* | 23.22 | 36.90 (1.59) | 23.30 (1.00) | 1.58× |
| *nbody* | 11.14 | 23.01 (2.07) | 12.30 (1.10) | 1.87× |
| **geometric mean** | 1 | 2.16 | **1.07** | **2.02× [1.99, 2.04]** |

The five in italics were written after the design and its numbers were fixed: 2.04 before, 1.08 now. The interval covers the variation inside this run, not the choice of programs.

**In Chromium 159** ([data](chromium.txt), medians of 7 fresh pages each, [script](browser_check.cjs)): 1.97× on average, 1.09× (blur_once) to 3.9×.

**The six kernels** are called many times and do not change: 0.99× to 1.00× ([table](kernels.txt)).

### The simpler designs

Same table, last two columns; [the patch](ablation.patch) that makes them.

- **Only innermost loops:** 1.46 times the good code on average, 3.3 on matmul and floyd.
- **Only the outermost loop of each nest:** 1.11 on average. Worse where the outer loop has few turns (few_long 1.31 against 1.04, tiny_rows 1.45 against 1.10, sieve 1.17 against 1.09), within 3 hundredths elsewhere.
- **Both, chosen while running (used):** 1.07. The gain over the second is small on average and costs about a fifth more code; it was kept because it removes the bad cases.

### Against clang

Six of the programs in C, also directly in `main` ([source](../../bench/once.c)). clang's modules have the same problem: 1.33 to 4.13 times their good code. So Optimal is now 1.06× (jacobi) to 4.14× (mix) as fast, 1.79× on average; before this change it was 0.78×. This is not a comparison of code quality: with the good code alone Optimal is at 0.93×, and lcs at 0.60×. A C programmer can avoid the problem by splitting the work by hand.

## Is it right?

- **Fuzzer:** 11,000 programs on the final version and 1,500 on an early one, no mismatch. Three of four WebAssembly builds hand back after every 1, 2, 4, ... turns. Before the change, 6,000 with the old compiler, also none.
- **The automatic checks failed twice** with 5 programs in 6,000, all "Text file busy": the fuzzer wrote a new build over the program it had just run. No result was different. Each build now has a file of its own, and the 5 programs pass.
- **False statements:** 0 of 184,832 accepted in two sets (this change does not touch the prover).
- **Tests:** 101 of 101, each run one built at three paces. The new one, [hand_back.opt](../../tests/run/hand_back.opt), has counters that go up and down to the ends of their types, values of every type read after a loop, nests that change form, output inside loops and recursion. Most of its expected results were worked out with a separate Python program, not only with our compiler.
- **Faults:** 10 in `handback.rs`, all caught; one of them only after writing a test.
- **wasmtime:** 60 of 61 tests, and it refuses the exit code 255 of the other, as before.
- **Native programs:** 83 of 83 compile to the same bytes as before (tests, kernels and these programs).

**A bug that the fuzzer did not find.** `sieve` was twice as slow as it should be. The way out of one loop led straight into the next and passed one value too many, which went into the place of a value read after the loop. Here it only spoiled the number of turns; in another program it could have given a wrong result. 1,500 fuzzed programs had passed. It never left this branch, and an assertion now stops it.

## Costs and limits

- **Size:** the modules of these programs are 1.83 times as large (1.9 to 3.6 KB on average), the kernels' 1.39 times, those of 24 programs by another agent 1.47 times.
- **Only what `main` calls is known.** If a page calls a function itself, its first call will have the old problem. That is not possible yet, and is the next step together with it.
- **A nest that suddenly changes:** if its inner loops are short at first and then one is very long, that one may run to its end in bad code, as before.
- One engine timed (V8, in Node and in Chromium), on one shared host. Firefox and Safari were not tested.

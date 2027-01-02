---
title: Image steps joined by the compiler, with the proof of why
date: 2027-01-02 19:30
verdict: promising
milestone: 2
summary: Programs that treat an image in several steps are clearest with one loop per step and a whole image between them, but that wastes memory and time. The compiler now joins the steps into one loop that does a few rows of each, and keeps only those rows. It proves that the new order is right with the same checker that proves programs safe. 12 programs by an AI that had only read our guide run 1.21 times as fast on average at 1920×1080 and need 2.7 times less memory; the best one is 2.6 times as fast, and five gain 5% or less.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: 12 programs by another agent 1.21× [1.16, 1.24] as fast at 1920×1080 (0.98× to 2.57×) with 2.67 times less peak memory; 11 of 12 have loops joined across their steps; blur and sharpen 1.39× [1.37, 1.48], the same as joined by hand; 9,000 random programs with no mismatch on the two last versions
baseline: the same compiler with --no-fuse
closes: [stage fusion, structured loop level above SSA]
opens: [stages with another number of rows, comparison with Halide]
cost: not captured
speedup: 1.21
how: Each step of an image program reads a few rows of the step before. So the second step can begin as soon as those rows exist, and a row can be forgotten once nobody needs it. The compiler looks for the smallest delay between two steps, and to be sure that it is enough it writes the statement "no pixel is touched in the wrong order" into a copy of the program and asks its own proof checker. The joined program is then checked from the beginning like any other. A new command prints it, with the reasons.
compared_with: The same programs built without the change, 15 interleaved rounds on one core. For one pipeline of blur and sharpen also the version joined by hand, and the same in C with gcc and clang, in both forms. Halide, the specialised language for this, was not measured yet.
faster_where: At 1920×1080 from 1.8× to 2.6× on two programs that compute with decimal numbers, 1.1× to 1.2× on five, and no clear difference on the other five. Small images (320×240) gain 1.07× on average. Blur and sharpen takes 0.64 ms, against 0.99 ms for C written the same way and 0.73 ms for C joined by hand. In the browser format the same pipeline gains 1.33×. Programs that change the size of the image between steps are not joined at that point. One shared and noisy machine.
title_es: Los pasos de una imagen, unidos por el compilador y con su demostración
result_es: 12 programas de imagen escritos por otra IA van de media 1,21 veces más rápido a 1920×1080 y usan 2,7 veces menos memoria, en una máquina compartida.
how_es: Cada paso de un programa de imagen lee unas pocas filas del paso anterior. Por eso el segundo puede empezar en cuanto existen esas filas, y una fila se puede olvidar cuando ya nadie la necesita. El compilador busca el menor retraso entre dos pasos y, para estar seguro de que basta, escribe la afirmación "ningún píxel se toca en el orden equivocado" en una copia del programa y se la pregunta a su propio comprobador de demostraciones. Después, el programa unido se comprueba desde el principio como cualquier otro. Una orden nueva lo muestra, con los motivos.
compared_with_es: Los mismos programas sin el cambio, en 15 rondas alternas y un solo núcleo. Para una cadena de desenfoque y enfoque, también la versión unida a mano, y la misma en C con gcc y clang, en las dos formas. Halide, el lenguaje especializado en esto, aún no se ha medido.
faster_where_es: A 1920×1080, entre 1,8× y 2,6× en dos programas que calculan con decimales, entre 1,1× y 1,2× en cinco, y sin diferencia clara en los otros cinco. Las imágenes pequeñas (320×240) ganan 1,07× de media. El desenfoque con enfoque tarda 0,64 ms, frente a 0,99 ms del C escrito igual y 0,73 ms del C unido a mano. En el formato del navegador, esa cadena gana 1,33×. Los programas que cambian el tamaño de la imagen entre dos pasos no se unen en ese punto. Una sola máquina, compartida y con ruido.
---

# Image steps joined by the compiler, with the proof of why

Design, alternatives and what must be trusted: [notes/design/stage-fusion.md](../../notes/design/stage-fusion.md). Code: `compiler/src/fuse.rs`, `compiler/src/show.rs`.

## Written first

- **Ceiling, measured before writing the pass:** three stages joined by hand in Optimal, about 1.4× at 1920×1080 and 1.7× at 6000×4000.
- **Drop it if** the automatic version gives under 1.15× at 1920×1080, the six kernels get slower, or stages as people write them are mostly not recognised.

The first two did not happen. **The third did, with the first version:** of 12 programs by a fresh agent that had read only the guide and SPEC.md, it joined stages in 3 and made no array smaller. What they do and the first version did not understand:

| What the programs do | Programs | Now |
|---|---|---|
| loops over all elements, `for i in 0..N { d[i] = s[i]; }`, next to loops over rows | 10 | cut into rows |
| copy the whole image, then write only the inside | 9 | several stages may write one array |
| array lengths with a name, `const N`, that hides the row | 9 | the row is taken from the indices |
| rows through a loop, `for dy in -1..2`, or held at the border, `max(y - 1, 0) * w` | 3 | the nearest and the farthest row are found by asking the prover |
| an index with a variable that changes, `p - step` | 1 | its range type is enough to join; the array keeps its size |
| a stage with a check at run time | 1 | joined; the check stays |

Now 11 of 12 have stages joined, and 11 have at least one array made smaller. In the other (two matrix products) joining was possible and made it slower.

## Speed and memory

`python3 runs/2027-01-02-stage-fusion/measure.py OUT.json`, 15 interleaved rounds, one core, median of the ratios and the middle half ([table](times.txt), [data](times.json)).

Blur in two directions and sharpen, 8 bits ([source](pipeline.opt), [C](pipeline.c)), kernel only:

| | 320×240 | 1920×1080 | 6000×4000 | peak memory at 1920×1080 |
|---|---|---|---|---|
| separate | 0.026 ms | 1 | 1 | 7.9 MiB |
| **joined** | 1.09× | **1.39×** (0.64 ms) | 1.99× (1.66× in an earlier, quieter series) | 4.0 MiB |
| joined by hand in Optimal | 1.08× | 1.41× (earlier series) | 1.67× (earlier series) | 4.0 MiB |
| gcc, written the same way | | 0.89× | | 9.6 MiB |
| gcc, joined by hand | | 1.22× | | 5.6 MiB |
| clang, joined by hand | | 1.15× | | 5.6 MiB |
| WebAssembly in Node, joined / separate | 1.08× | 1.33× | 1.60× | |

The [programs of the other agent](programs/), whole process with input and checksum, at 1920×1080 (400×400 for the matrices):

| | Joined / separate | Peak memory, KiB |
|---|---|---|
| 01 Gaussian blur | 1.21× [1.04, 1.24] | 6,028 to 2,048 |
| 02 blur, Sobel | 1.08× [0.96, 1.13] | 6,028 to 2,048 |
| 03 unsharp mask | 1.13× [1.05, 1.16] | 6,024 to 2,056 |
| 04 RGB to grey, blur, threshold | 1.18× [1.09, 1.38] | 12,172 to 2,060 |
| 05 corners, 10 arrays of `f32` | **2.57×** [2.38, 2.69] | 81,044 to 8,204 |
| 06 erode, dilate | 1.03× [0.91, 1.14] | 6,016 to 2,048 |
| 07 half size, blur | 1.01× [0.98, 1.22] | 3,072 to 2,572 |
| 08 Canny without hysteresis | 1.22× [1.09, 1.28] | 30,348 to 10,128 |
| 09 three Jacobi steps, `f64` | **1.82×** [1.78, 1.97] | 64,780 to 16,392 |
| 10 two matrix products | 1.05× [0.98, 1.08] (not joined: noise) | 6,280 to 6,292 |
| 11 stretch, blur | 1.02× [0.99, 1.06] | 6,028 to 4,108 |
| 12 bilateral, gamma | 0.98× [0.93, 1.05] | 6,028 to 4,108 |
| **geometric mean** | **1.21× [1.16, 1.24]** | **2.67 times less** |

At 320×240 the mean is 1.07× [1.05, 1.09], at 4000×3000 1.24× [1.23, 1.32] over 11. The machine was noisy in this series. Another one, with an earlier version that handled 04 and 07 worse, was quieter and agrees: 1.05×, 1.18×, 1.25×.

**The six kernels:** five compile to the same bytes. In the matrix product the loop that clears the result is now joined with the next one: 0.996× [0.912, 1.053] over four code placements, no measurable change.

**Compile time:** 7 to 32 ms for the program with nine stages; 30 Jacobi steps, 62 loops, 0.19 to 0.50 s.

## A case where it hurt

Two matrix products one after the other, joined row by row, took 1.4 times as long (0.70×): each turn goes through the whole of two matrices, which no longer fit the cache together. Stages whose turns go through more than 16 rows are not joined with each other now.

## Is it right?

- **`tests/fuse_fuzz.py`** is new: random stages against Python, without fusion, with it, and with the printed program built again. 3,000 programs on the last version but one and 6,000 on the last, no mismatch; 2,948 of the 6,000 have smaller arrays. Before that, 3,700 with fewer kinds of stage, also none.
- **`tests/fuzz.py`:** 6,000 on the unchanged compiler, 6,000 on the last version but one and 2,000 on the last, no mismatch. **`prove_fuzz.py`:** 0 of 184,637 false statements accepted in two sets.
- **Faults:** 22 in `fuse.rs`, all caught, 7 of them by the fuzzer alone. Five were missed at first: three needed a directed test ([fuse_conditions.opt](../../tests/run/fuse_conditions.opt)), one a larger image, and one was taken out because the check of the joined program refuses its effect anyway. The older faults were not run again; their texts still apply.
- **Once, a WebAssembly program did not end in 20 s** during the first run of the new fuzzer (about 375 such programs). The fuzzer did not note which. The same 1,500 programs passed in a second run; 4,500 more runs of them took 0.08 s at most, and the compiler wrote the same bytes each time. It has not come back in about 2,550 later programs. This container is stopped and resumed at times, which may be the reason, but **the cause is not known**. The fuzzer now reports the seed.

## Also changed: constants can be computed

10 of the 12 first drafts were rejected for a line like `const N: i64 = W * H;`: a constant had to be a literal, and the guide did not say so. Now `+ - * / %` of integers and earlier constants are computed by the compiler, exactly. With that, 11 of the 12 first drafts are accepted as they were written; the other one used `bits` on an `f32`, which SPEC.md did not rule out clearly and now does.

## Limits

- Stages with another number of rows (07, half size) are not joined where the size changes.
- An array allocated outside the block, for example before a loop over frames, keeps its size.
- The 12 programs are by one agent of the same family as the author, and were used to improve the pass: they show what it does for common code, not what it does for code it has not seen.
- One shared host. Halide was not measured; `pip download halide` works in this container.

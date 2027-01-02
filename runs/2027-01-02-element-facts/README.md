---
title: Should a condition on an array element teach the proof something?
date: 2027-01-02 02:25
verdict: failed
milestone: 0
summary: We believed that agents often write a condition on an array element and then lose a correct program because the compiler learns nothing from it. An AI that had read only our guide wrote 24 programs of exactly the kind where this should happen, and all 24 were accepted and printed the right result. We dropped the change before writing it.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: none
result: 0 of 24 first drafts rejected for this reason; 24 of 24 accepted and correct
baseline: the compiler at b4126e0, unchanged
closes: [learning from a condition on an array element]
cost: 80,427 tokens for the agent that wrote the programs; the rest not captured
how: If a program asks whether a[i] is small enough and then uses a[i] as a position, the compiler does not connect the two, because the array could have changed in between. We planned to follow the state of each array so that it would. First we checked whether anyone needs it.
compared_with: The planned change was to be measured against today's compiler. Today's compiler left nothing to improve.
faster_where: Nothing was built, so nothing got faster or slower. The agent gave the element a name first, as people do in C and Rust, and that already works.
title_es: ¿Debe enseñar algo a la demostración una condición sobre un elemento de una lista?
result_es: No hizo falta. 24 de 24 programas escritos por una IA que solo había leído la guía funcionaron a la primera, sin el cambio que íbamos a hacer.
how_es: Si un programa pregunta si a[i] es lo bastante pequeño y luego usa a[i] como posición, el compilador no relaciona las dos cosas, porque la lista podría haber cambiado entre medias. Pensábamos seguir el estado de cada lista para que lo hiciera. Antes comprobamos si alguien lo necesita.
compared_with_es: El cambio previsto se iba a medir frente al compilador actual, que no dejó nada que mejorar.
faster_where_es: No se construyó nada, así que nada fue más rápido ni más lento. La IA dio primero un nombre al elemento, como se suele hacer en C y Rust, y eso ya funciona.
---

# Should a condition on an array element teach the proof something?

`if a[i] < n { b[a[i]] = 1; }` is rejected: the two `a[i]` are separate reads. `ROADMAP.md` and the brief called it the commonest mistake so far. That count came from the author of the compiler writing tests, who was looking for limits.

## Written first, in the claim

- **Hypothesis:** naming each element by the state of its array and its index lets such programs be proved.
- **Measure:** programs a fresh agent writes from the documentation alone, accepted before and after.
- **Drop it if** under half of the correct programs rejected for this reason become accepted, if a program takes over 1.5× as long to check, or if the design makes a false statement provable.

## Result

A fresh agent got copies of `SPEC.md` and the guide **without the sentences that say to name an element**, and 24 tasks where untrusted data in an array decides where to read or write next: linked lists, union-find, hash table, graph search, an interpreter, sparse product and so on. It never ran a compiler. All [24 first drafts](programs/) are accepted and print what they announce ([output](programs/result.txt), [script](try_all.py)).

It gave an element a name (`let v = a[i];`) 21 times. It used `a[i]` directly in conditions 20 or so times, always where nothing had to be learned from it. The 24 programs of the [previous sample](../2027-01-01-facts-after-branches/README.md), written from a guide without the advice, show no case either. So 0 of 48.

There was nothing to gain, so the change (about 300 lines in the trusted part of the compiler, estimated) was not written.

## Limits of this result

- One agent and one draft per task. The tasks were chosen by the author to provoke the problem, which makes a zero stronger, not weaker.
- The copy of the specification still said that conditions are followed for "sums and products of integer variables and constants". That may have helped.
- **What it did cost:** the agent reported that in tasks 5, 6 and 11 (graph search, counting sort, topological sort) it tested again keys, targets or positions that cannot be wrong by then, because nothing lets a loop that validated an array say so to a later loop. The programs are right, but the second test is work that C would not do. What that costs in time was not measured. This is the question worth asking next on this subject.

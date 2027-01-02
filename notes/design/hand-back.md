---
author: agent:claude
date: 2027-01-02
status: decided
---

# Loops that run once, in an engine

WebAssembly only. `compiler/src/handback.rs`.

## The problem

An engine such as V8 compiles each function quickly and badly first, and again, well, once it has used some time.
It cannot replace a function that is running: the good code is used from the next call on. A loop in `main` is
never called again, so it stays in the bad code to its end. The same happens to any function that is called once.

18 of the 24 programs that a fresh agent wrote for [another run](../../runs/2027-01-02-element-facts/README.md) have
loops directly in `main`, so telling people not to do it is no answer.

## Hypothesis and kill test (written first, in the claim)

Such a loop can move to a function of its own that hands back its state after 1, 2, 4, ... turns, so that the
engine swaps in its good code between two calls. Programs should then run within 1.3 times the time of the good
code. Drop it if single loops stay over 1.5 times, if the kernels get over 2% slower, or if results differ for a
reason the pass cannot fix.

`good` below is the same module run with only the good compiler (`node --no-liftoff`), which a page cannot ask for.

## Designs compared

All but the last are measured with `bench/once.py`; the numbers are in the [run](../../runs/2027-01-02-hand-back/README.md).

| Design | Result |
|---|---|
| Nothing: tell people to write functions | the loops take about twice the time; a function called once has the problem too |
| **Innermost loops become functions** | the loop around them stays in bad code: nothing gained when inner loops are short |
| **Outermost loops hand back** | good, but too late when the outer loop has few turns and the inner one many |
| **Both, chosen while running** (used) | the nearest to the good code on average |
| Ask the engine | no standard way; not measured |

### When to hand back

- **After a fixed time or number of turns:** too short costs calls, too long comes late, and the right number depends on
  the body and the machine.
- **After 1, 2, 4, ... turns (chosen).** The number of calls is the logarithm of the turns. When the good code is
  ready, the call that is running has at most about as many turns left as were done before, so the time in bad
  code is at most about twice what the engine needs. No number has to be right. A loop without others inside starts
  with 1,024, which is a few microseconds.

### How to stop after that many turns

- **A counter of turns** costs a subtraction and a branch in each, and an exit that the vectoriser does not accept.
- **A nearer bound (chosen where possible).** A loop that goes on while `i + step < bound` goes on while
  `i + step < stop` instead, with `stop` between the two. Nothing is added to the loop, and it is vectorised as
  before. After it, the old condition is asked once: if it holds, the fuel ended; if not, the loop did. So **any `stop`
  not beyond the bound gives the right result**, and a wrong estimate only costs time. The step can be a variable,
  and the loop can count down.
- Other loops (`while x != 1`) do count turns.

### Which level of a nest

Nobody knows at compile time which level has the many turns. The pass writes both forms:

- *Stepping:* the outer loop stays where it was and its inner loops hand back.
- *Whole:* the nest is one function that hands back after turns of the outer loop.

The program begins by stepping. An inner loop that hands back after 65,536 turns or more (64 if it has loops inside
itself) sets a flag. After a turn of the outer loop without a flag, the rest is done whole. The cost is code: a
nest of three levels exists three times.

What it does not handle: a nest whose inner loops are short at first and very long later, all at once. It has then
changed to *whole*, and the long loop runs to its end in whatever code it began.

## Which functions

`main`, and functions called at most 4 times in all, outside loops. Anything called more often gets its good code between
two calls. Loops known to do 1,024 turns or fewer, with those inside, stay in place, and so do loops that make a
system call in every turn, such as the one in `print`.

## State

The values that the next turn needs, or what is read after the loop, go through a few words at a fixed address. They are
written just before the function returns and read just after, so one place serves all loops. Arrays are passed from
their beginning: two parameters of a function stand for arrays that do not overlap, and an address inside an array passed
beside the array itself would break that. Cheap values from before the loop are computed again in the new
function, so the optimiser still knows their ranges.

## What has to be trusted

The pass is one more optimisation that nothing re-checks. Attacks on it: `--hand-back=N` makes every loop hand back from
the first turn on and calls a loop long after N; three quarters of the fuzzer's WebAssembly builds use it, because
its loops are too short to hand back otherwise; all tests run with three paces; `tests/mutants.py` has faults
named `hand-back:`.

One bug got through 1,500 fuzzed programs and was found by a time that made no sense: the way out of one loop into the next
passed one value too many, which could overwrite a value read after the loop. Now the way in keeps its arguments and an
assertion counts them.

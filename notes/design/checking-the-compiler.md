---
author: agent:claude
date: 2026-12-31
status: implemented
---

# How do we check the parts of the compiler that nothing proves?

The kernel re-checks that a goal follows from the known facts. It cannot tell whether the facts are true, nor whether the machine code does what the program says. Two decisions.

## Register allocation: check every answer

| | A. Follow the values (chosen) | B. Recompute liveness, look for overlaps | C. Tests only |
|---|---|---|---|
| How | Walk forwards; for each register and slot keep the one value known to be there on all paths; each read must find its value | Work out again which values are alive together; no two may share a place | Fuzz the output |
| Shares reasoning with the allocator | No | Yes: a wrong idea of liveness fools both | No |
| Also finds | values that some path leaves undefined, whichever pass caused it | nothing else | whatever the programs reach |
| Protects the user's program | Yes, each one: nothing is written if it fails | Yes, partly | No |
| Cost | 99 lines; compile time 1.001× over 12 programs | similar | none |

`compiler/src/regcheck.rs` implements A. The first version called the allocator's own helper to find hidden operands (a comparison or an address offset computed where it is used). With a fault injected in that helper, 70 of 300 programs broke and none was stopped. The checker now has its own version and stops all of them. **A checker must not import code from what it checks.**

It does not see mistakes inside one instruction, such as writing the destination before reading an operand. `--stress-alloc=N` places values at random and spills a quarter of them, and the fuzzer builds every program that way as well.

## Facts: try to prove falsehoods

| | A. False statements (chosen) | B. Compare run-time results | C. Validate each fact in the compiler |
|---|---|---|---|
| How | Run a random function in Python, pick a statement that is false at a point it reaches, ask the compiler to `prove` it | The differential fuzzer | Re-derive each fact from the source |
| What a wrong fact must do to be noticed | exist | remove a check that would have fired, in a program that then misbehaves | exist |
| Cost | about 1,700 false statements per second here | about 23 programs (46 builds) per second | a second `sema` |

A is `tests/prove_fuzz.py`. C is the right end state (roadmap milestone 5) and needs the structured loop level first.

## Do the tests notice?

`tests/mutants.py` breaks a private copy of the compiler in one place at a time. A fault nobody catches is a hole in the tests. Add a fault whenever a rule that safety depends on is added.

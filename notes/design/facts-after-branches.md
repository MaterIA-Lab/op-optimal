---
author: agent:claude
date: 2027-01-01
status: decided
---

# What is known after a branch

Until this change the compiler forgot, after an `if`, every relation that the changed variables had
with others. `if a[i] > k { count = count + 1; }` broke the true invariant `count <= i`. The end of a
loop with a `break`, `select`, and `bool` variables lost facts in the same way.

## Evidence that it matters

A fresh agent that had read only `SPEC.md` and the guide (without its paragraph on this limit) wrote
24 usual programs (searches, sorts, merges, parsers) without compiling. **11 were correct and rejected
for this reason.** Three forgot `effects alloc` in `main`. One met a weakness of the proof search
(below). Nine were accepted. No other mistake appeared. The drafts are in
[`runs/2027-01-01-facts-after-branches/programs/`](../../runs/2027-01-01-facts-after-branches/programs/).

## Hypothesis and kill test (written first, in the claim)

Keeping the facts as cases, each checked by the same kernel, makes these programs provable. Drop it if
fewer than half of the rejected correct programs become provable, if checking an existing program
takes over 1.5× as long, or if any false statement is accepted.

## Designs compared

| | Rejected-and-correct of the fresh agent, now proved (11) | Twelve functions written for the test | 8 or more `if`s in a row |
|---|---|---|---|
| Before | 0 | 0 | no |
| A. Summary: at the join, compare the new value with each of the two it can have, and keep `<=` or `>=` where a branch settles it | 8 | 2 | yes, 24 in 27 ms |
| B. Cases: keep "either this branch, with its values and facts, or that one", and prove the goal in each | 11 | 12 | no: 2^n cases |
| **C. Both (chosen)** | **11** | **12** | **yes** |

The twelve functions were written by the author of the change, after choosing the designs, so they show
what each can express and not how often it is needed. The eleven are the fair count.

A alone cannot use the condition later (binary search), nor two variables that change together. B alone
repeats the same subproof in every combination. Together, A settles the long rows and B is used for
what is left. A fourth idea, guessing invariants from templates and testing each, was not built: B
answers everything a template could and needs no list of shapes.

## How it works

- A fact (`cases.rs`) is a polynomial that is not negative, or a **split**: a list of cases of which one
  holds. Each case has the values that the joined variables have in it, and its facts, which may be
  splits too.
- `sema.rs` makes splits for `if`, `select`, `min`, `max`, `a || b` true, `a && b` false, `x != y`,
  a `bool` variable set from a condition, and the end of a loop (at its condition, at each `break`, and
  for a `for` whose bounds may be empty, without turns).
- To prove a goal: try the plain facts. If that fails, take the latest split that gives a value the goal
  names (or else one about connected values), and prove the goal in **every** case, with the value
  replaced. Latest first works backwards through the program, as a weakest precondition does. When
  nothing is left to split, the case may still be impossible; that is tried last.
- A replaced value is also replaced inside products, so `row * w + x` works when `row` was changed.
- At most 300 attempts per goal. The limit counts attempts, not time, so the answer never depends on
  the machine.
- `holds` proves conditions with `||`, `!` and `bool`: one side is proved assuming the other is false.
  Before, such a condition was never proved, only checked at run time.

## What has to be trusted

The kernel re-checks every leaf, and did not change. New trusted code: that `sema.rs` lists every way to
reach the join, that `cases.rs` visits every case, and `subst`. The unit tests in `cases.rs`, the faults
named `cases:` in `tests/mutants.py`, `cursor` in `tests/fuzz.py` and the flags and disjunctions in
`tests/prove_fuzz.py` attack exactly these.

Having the kernel check the whole tree was considered. It would move `cases.rs` (not the splits
themselves) out of the trusted part, at the price of a kernel about twice as long. Worth
doing with the certificates of milestone 5.

## Two weaknesses of the proof search found on the way

- Steep simplex steps with constants near 2^63 overflowed the exact fractions, and trivial goals such as
  `i + (b + 1) >= -2^63` failed. Now only the tightest of several equal bounds is used, and the search
  starts again with careful steps if the first try fails.
- Facts were followed for four links only. A row of ten dependent values needs ten.

## Cost

`optimal check`, best of 15 on `cloud-xeon-2.3-2c`, over the kernels and the tests: 1.07× as long on
average, 1.31× at most on a program that was accepted before ([data](../../runs/2027-01-01-facts-after-branches/measurements.txt)). Bad cases exist: 64 `if`s in a row that move an index, each followed by an access that
cannot be proved, take 3.6 s (0.3 s for 32). The same program took 0.04 s before.

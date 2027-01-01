---
author: agent:claude
date: 2027-01-01
status: decided
---

# Jumping over the work that no element of a vector needs

`if a[i] < k { ...much work... }` stayed scalar when the work was more than computing it for every element could
pay for. gcc tests each vector and was up to 6.7 times as fast ([run on `if`](../../runs/2027-01-01-if-conversion/README.md)).

## Hypothesis and kill test (written first, in the claim)

Testing once per vector whether any element needs the work, and jumping over it if none does, makes loops with rare,
heavy conditions at least 0.9× the best of gcc, clang and Rust (before: 0.15× to 0.93×), and lets more loops be
vectorised. Drop it if a loop gets over 1.1× slower than before at any frequency of the condition and no general cost
rule avoids it, or if the work cannot be told apart from the rest by a rule that is easy to check. Measurements:
[run](../../runs/2027-01-01-skip-empty-vectors/README.md).

## Designs compared, by hand in C first

[`designs.c`](../../runs/2027-01-01-skip-empty-vectors/designs.c), ns per 1,000 elements
([all](../../runs/2027-01-01-skip-empty-vectors/designs.txt)):

@@DESIGNS@@

- **A. A test in the vector loop, work in vectors** (chosen). Best with integer work at nearly every frequency.
- **B. A vector scan that hands a group with work to the scalar loop.** As good when the condition is rare, and better
  for square roots and divisions of `f64`, where a vector of four costs twice what one element costs. Poor when the
  condition is common. It does not need the work to be something a vector can do, so it could also serve loops that we
  cannot vectorise today. Not built: it is a second mechanism, for other loops. The next step here.
- **C. Visiting only the set bits of the mask:** as B, and slower with cheap work.
- **Only skipping the store**, which older compilers do, saves none of the work. Not measured.

## What may be skipped

Two ways to find the work were considered. *By source*: remember which instructions came from behind which `if`. It
breaks when value numbering shares an instruction between both sides or an optimisation moves it, and says nothing about
loops written with `select`. *By need* (chosen): work it out from the finished body, backwards. Nothing has to be
remembered, so no other pass can make it wrong.

- Every value gets a **need**: a condition that holds in each lane where the value is read. `c ? x : y` reads `x` where
  `c` holds and `y` elsewhere. Needs are "any of these cases, each all of these comparisons". Longer than six, they
  count as "always", which is safe.
- A store or a term of a reduction gets a **change**: where it does more than write back the old element, or combine the
  value that changes nothing.
- For a condition `when`, everything is left out whose change implies `when`, or whose readers are all left out or read it
  only where `when` holds.

The body becomes three parts. *Head* always runs and finds `when`. *Work* runs if `when` holds in some lane. *Tail* always
runs, after it. What Tail reads of Work has a known other value (the side of the choice that is left, or the partial
result as it was), or is read only in lanes where `when` holds, of which there are none if Work was skipped. The second is
checked again at the end (`sound`), and the split is refused if it fails. Accesses to one array keep their order.

**What went wrong at first.** A partial result for a maximum started at the lowest number of its *lanes*. If every vector
is skipped it ends there too, and a maximum over `u64` in 16-bit lanes came out as -32,768 read without its sign. Before,
each vector joined at least the neutral value of the *type*. Now the partial result starts with that. The fuzzer found it
in its first 6,000 programs.

## Which condition, and whether it pays

Candidates are all needs and changes in the body, and all of them together. The estimate of `flatten.rs` gives the cycles
of Work and of the rest. A wrong guess of the jump costs about 16 cycles. Nothing in the program says how often a
condition holds, so nine shares from 0 to 100% are tried, and the candidate with the best mean is taken.

- **A loop that was a vector loop anyway** gets the jump only if Work costs at least those 16 cycles. Then it cannot lose by
  more than the test, however often the condition holds. gcc always jumps. With 8 cycles of work and answers the processor
  has not seen, that made it up to 1.6 times as *slow* as our loop without a jump (`chain_f32` at 250,000 elements, 10%),
  but 2 to 4 times as fast at 0 and 1%. We prefer not to lose.
- **A loop that would otherwise stay scalar** becomes a vector loop with a jump if the estimate is at most 1.5× that of its
  branches at each of the nine shares, with the guesses right or wrong.

**The 1.5 is a choice, and it breaks the 1.1× of the kill test in one situation**: the processor has learnt the answers,
because the same data comes again and again or follows a short pattern. Then branches cost nothing, and a vector with one
element that needs the work pays for all. A limit of 1.1 was tried and avoids most of it, but leaves `heavy_f64` and every
square root of `f64` scalar, which lose 1.2 to 4.8 times on new data. See the tables of the run.

**Arrays of 1,000 elements that are processed thousands of times are learnt**, also if their contents are random. This
misled the earlier run on `if`, which said otherwise. Measure with 1,000 *and* with 250,000 elements.

## Not done

- Design B.
- More than one jump in a body: two conditions with work of their own share one (`when` is then "either"), and work inside
  work is skipped with the outer one.
- Repeating such a body four times. gcc does not either.
- Long rows of steps that wait for each other stay scalar. Ours is slower there by the estimate; B would take them.

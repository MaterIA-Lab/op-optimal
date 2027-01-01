---
author: agent:claude
date: 2027-01-01
status: decided
---

# An `if` inside a loop

`if a[i] > k { c = c + 1; }` took eight times as long as the same count with `select`, because the
vectoriser refuses loops with more than one block. Agents write the `if`.

## Hypothesis and kill test (written first, in the claim)

Turning the branches of an innermost loop into selections, only when the loop is vectorised afterwards, gives
loops with `if` the speed of `select`, and at least 1.0× the fastest of gcc, clang and Rust on most of a set of
common loops. Drop it if counting with `if` stays over 1.2× the time of `select`, if a loop gets over 1.1×
slower than before at any probability of the branch and no general cost rule avoids it, or if an unsafe read is
found that the proof rule cannot exclude. Measurements: [run](../../runs/2027-01-01-if-conversion/README.md).

## Designs compared

### When an access may leave its condition

`if a[i] > 0 { s = s + b[i]; }` must read `b[i]` also where `a[i]` is not positive. That is safe only if the index
is inside `b` there too.

| | A. A proof that does not use the condition (chosen) | B. Masked loads and stores (`vpmaskmov`) | C. Assume it if `a[i]` is read at the same index |
|---|---|---|---|
| Elements of 8 and 16 bits | yes | no such instruction in AVX2 | yes |
| What is left over | one scalar loop, without branches | needs the loop with branches as well | as A |
| Index that is valid only behind the condition | keeps its branch | works | **wrong**: two arrays have two lengths |
| New trusted code | the rule that says what the proof may use | none | |
| Cost of a store | load, choose, store | slow on some AMD processors | as A |

B is what gcc and clang must do, because in C nothing says how long `b` is. They do not vectorise the loop at all
on bytes. This is a case where a fact that the language has and C has not makes the code faster. The indices that
only B handles nearly always depend on the data or test the counter, and our vectoriser takes neither.

**The rule.** At the outermost `if` of a turn, `sema.rs` puts a `Here` in the code and remembers how many facts and
values existed. For each access behind it, the index is proved again with only those, by the same prover and
kernel, within 20 attempts. If that works, the access is paired with the `Here` and may be done anywhere that
`Here` dominates. Being an instruction, `Here` survives inlining, copying and merging of blocks without any pass
knowing about it; if it is lost, or ends up behind another branch, the access stays where it is. A count of
branches ("may cross two") was rejected: after a constant condition disappears, or after inlining, the count
would say more than is true.

**What the proof must not trust.** A value computed behind the condition can owe its range to it: `x + 1` fits an
`i32` because `x < k` was tested. So an index qualifies only if the machine computes it exactly whatever its
operands hold: 64-bit sums, differences and products of values from before the `Here` (`exact`).

### Where to choose

| | On the graph, before the vectoriser (chosen) | Inside the vectoriser, with a mask for each block |
|---|---|---|
| Reductions, ranges, lanes, stores | as they are: the loop has one block | each must learn about masks |
| `a && b` | one selection inside another | one mask, an `and` |

### Which loops

Always flattening makes predictable branches slow, and scalar loops with work behind a rare condition many
times slower. So a trial flattens a copy of the loop, and the copy replaces the loop only if the vectoriser
accepts it **and** its estimated cycles for an element are at most 1.1× those of the shortest way through the
branches (always the cheap side, always predicted). The model counts instructions: three vector or four scalar
ones per cycle, with the real cost of divisions, roots, 32-bit products and blends. It was compared with
measured break-even points of chains of 1 to 48 steps behind a branch taken 0, 1, 10 and 50% of the time
([data](../../runs/2027-01-01-if-conversion/break_even.txt)). The first model missed one thing: long chains in
8-bit and 16-bit lanes ran at 0.57× ([data](../../runs/2027-01-01-if-conversion/break_even_before_window.txt)),
because each step waits for the one before and the processor only holds about 140 waiting instructions. With
that second limit the worst case is 0.92×.

The price: a loop with much work behind a condition that is usually true is left scalar, although it would gain.
Nothing in the program says how often a condition holds.

## Details that matter

- **Sums.** `s = c ? s + x : s` is rewritten as `s + (c ? x : 0)`, with the value that changes nothing for each
  operation (-0.0 for `+~`, the smallest number for `max`), through nested and repeated conditions and with
  terms of both signs. A reduction then needs no new case.
- **Stores.** Load the old element, choose, store. Stores that the same turn overwrites are dropped.
- **`||` and `continue`** lead to one block from several places. The block is copied for each, up to 48 instructions.
- **What is left over.** At most seven turns run one by one. If the flattened body is much longer than the short way,
  these would cost more than the branches did, so the loop is split: a multiple of eight (or four) turns without
  branches, then a copy of the original loop. Splitting always was tried: it saves at most 1.5 ns in loops of up to
  5 elements whose condition almost never holds, and is slower from 7 elements on, by up to 19 ns if the
  condition is hard to predict ([data](../../runs/2027-01-01-if-conversion/short.txt)).
- **The trial** works on the loop alone, in a function of its own, so its cost depends on the loop and not on the
  function around it.
- **Comparisons** are now masks that several selections share. Floats, and unsigned numbers that fill their lane
  (by inverting the top bit), can be compared too. `a < b ? a : b` uses the instruction for the smaller value.
- `select` works on floats. The scalar loops need it.

## Not done

- Skipping a vector when its mask is all false (`vptest`). gcc does it, and is 2.3 to 6.7 times as fast as our scalar
  loop on a long computation behind a condition. It would also remove the guess about how often a condition holds.
  **The best next step here.**
- The position of the largest element (`if a[i] > m { m = a[i]; at = i; }`), and any condition on the counter.
- `break`, checks (`effects trap`), and divisions by a variable behind a condition.
- Telling the compiler how often a condition holds.

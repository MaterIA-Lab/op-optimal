# Optimal: language specification (v0, what stage 0 implements)

Optimal gives the compiler enough mathematics to decide which checks are needed and which transformations are valid. It is written by machines, so it prefers being explicit over being short. This document describes what works today. Planned features are only in [ROADMAP.md](ROADMAP.md).

## Program

```
const N: i64 = 1024;

fn sum(n: i64{0..1000000}, a: &[i32; n]) -> i64 {
    var s: i64 = 0;
    for i in 0..n { s = s +% i64(a[i]); }
    return s;
}

fn main() -> i32 effects io, alloc {
    region { let a = alloc [i32; N]; print_i64(sum(_, &a)); newline(); }
    return 0;
}
```

A constant is a number, a `bool`, or `+`, `-`, `*`, `/` and `%` of integers and of integer constants defined before it. The value is exact and must fit the type (`E-CONST`).

There are no implicit conversions, no shadowing, no global mutable state, no undefined behaviour in accepted programs (see "Trust" for what that claim rests on), and no `unsafe`.

## Types

| Type | Meaning |
|---|---|
| `i8 i16 i32 i64 u8 u16 u32 u64` | integers of exact width |
| `f32 f64` | IEEE 754, evaluated strictly in the order written, never fused. Only `+~` and `*~` give up the order |
| `bool` | `true` or `false` |
| `T{lo..hi}` | integer with `lo <= x < hi`; either side may be missing; the bounds may name earlier parameters. No space before `{` |
| `&[T; n]`, `&mut [T; n]` | array parameter whose length is the expression `n`; shared or exclusive |

Arrays exist only as region allocations and parameters. They cannot be stored or returned, so nothing can outlive its region. Elements may be refined: `[i32{0..n}; n]` is an array whose values are valid indices of an array of length `n`.

## Operations

| Written | Meaning |
|---|---|
| `+ - *` on integers | the exact result; that it fits the type must be proved, or it is checked |
| `+% -% *%` | wrap modulo 2^width, always |
| `/ %` on integers | truncate toward zero; the divisor must not be 0, and `MIN / -1` is not allowed |
| `<< >>` | the amount must be in `0..width`; `<<` discards high bits; `>>` keeps the sign on signed types |
| `+ - * /` on floats | IEEE 754, round to nearest |
| `+~ *~` on floats | the same sum or product, in an order the compiler chooses (below) |
| `i32(x)` | conversion that must preserve the value (float to integer truncates and must be in range) |
| `i32%(x)` | wrapping conversion between integers |
| `&& \|\| !` | booleans, short-circuit |

Comparisons do not chain.

`x +~ y +~ z` adds its operands in any order and grouping, and so does a loop that repeats `s = s +~ x`. Each operand is computed as written and used exactly once. A program gives the same result every time it runs, but another version of the compiler may choose another order, which can change the last digits, and can change whether a partial result overflows. If every partial result is exact, for example with whole numbers below 2^24 (`f32`) or 2^53 (`f64`), all orders agree. `*~` is the same for products. On integers they are an error (`E-TYPE`): `+` and `+%` never depend on the order.

`select(c, a, b)` computes both `a` and `b` and gives one of them, on integers, floats and `bool`. An `if` computes only the side it takes, as far as a program can tell (see "Compiler").

On floats `min(a, b)` and `max(a, b)` give `b` if either is a NaN or both are zeros; otherwise the smaller or the larger. They are therefore not commutative.

Built in: `sqrt`, `min`, `max`, `select(c, a, b)`, `bits` (`f64` to `u64`), `from_bits` (`u64` to `f64`), `clock_ns`, `sys_read(fd, &mut buf, from, count)`, `sys_write(fd, &buf, from, count)`.

## Proof obligations

Every index, exact operation, conversion, division, shift, range type, call precondition and postcondition creates an obligation. Three things can happen:

1. **Proved.** No code is generated for it.
2. **Not proved, and the function declares `effects trap`.** It is checked at run time.
3. **Not proved, and it does not.** The program is rejected with `E-PROOF`, listing the inequality needed and the facts known.

`optimal check` reports how many of each a function has. Facts come from range types, conditions, `for` bounds, and:

- `requires e` / `ensures e` (with `result`): function contract.
- `invariant e` after a `while` or `for` header: must hold on entry and after every iteration.
- `check e;`: a run-time check that becomes a fact. Needs `trap`.
- `prove e;`: must be proved at compile time. Never generates code.

**After a branch.** What is known after an `if` is what holds on every path that reaches that point. The proof looks at each path by itself, with the values and the facts it left ([how](notes/design/facts-after-branches.md)). The same goes for:

- `select`, `min` and `max`: the result is one of the two values, under the condition that chooses it.
- The end of a loop: the condition is false (or a `for` reached its upper bound, or had no turns) and the invariants hold; or the loop ended at one of its `break`s, with what was known there.
- `a || b` known to be true, `a && b` known to be false, and `x != y`.
- A `bool` variable: testing it later teaches what the condition stored in it said about the values of that moment.

Contracts, invariants and `prove` may use `&&`, `||`, `!` and `bool` variables. Conditions are followed when they compare sums and products of integer variables and constants; for anything else, such as an array element, give the value a name with `let` first. A proof may try 300 combinations of cases; one that needs more is reported as not proved, and the message says so.

An argument written `_` is inferred when it is the length of an array argument. A function has at most 255 parameters.

## Effects

`io`, `alloc` and `trap`. A function must declare the ones it uses or inherits from calls. A function without `alloc` allocates nothing; one without `trap` can never stop the program with a failed check.

## Memory

`region { ... }` opens an arena. `let a = alloc [T; n];` allocates in the innermost one, zeroed (so 0 must belong to the element range). Everything is freed when the region closes, with no other bookkeeping.

An array passed as `&mut` cannot be passed a second time in the same call (`E-ALIAS`). Two array parameters therefore never overlap when one is mutable, and the optimiser relies on it.

## Traps

A failed check prints `trap: <what> failed at <file>:<line>:<column>` to standard error and exits with code 101. A check may run earlier than written, for example before the loop that contains it, but never before an input or output operation that precedes it, nor before a loop that precedes it and might not end. If more than one check would fail, which one is reported may depend on that.

A loop is not required to end.

Running out of arena memory also stops the program with a trap, with or without the `trap` effect.

## Errors

`E-LEX E-PARSE E-NAME E-TYPE E-PROOF E-EFFECT E-MUT E-ALIAS E-REGION E-RANGE E-CONST E-DEAD E-INFER E-MAIN`, and `E-INTERNAL` when the compiler rejects its own output (a compiler bug; no program is written). With `--json`, errors and proof reports are machine-readable.

The notes of `E-PROOF` give the inequality needed, the case in which it fails (for example "the `if` at 5:9 is taken"), what it becomes in that case, and the facts known there. A plain name is the value at the point of the error. `count@1` is an earlier value of `count`, and a note says which.

## Compiler

`parse → sema (types, obligations, SSA) → fuse (joins loops over rows, then sema again) → opt (inline, value numbering, loop-invariant motion, flatten branches, vectorise, keep carried values, reorder chains) → x64 (registers, check of the registers, encoding) → elf`. It writes machine code and the ELF file itself: no LLVM, C compiler, assembler, linker or libc. Stage 0 is written in Rust with no dependencies.

There are two targets. Both start from the same optimised SSA, so they run the same loops in the same order, and a program prints the same on both, but for the differences below.

- **x86-64** (the default): Linux on x86-64-v3 (AVX2, BMI2).
- **WebAssembly** (`--target=wasm32`): `wasm.rs` takes the place of `x64` and `elf` and writes a module with 128-bit SIMD ([how](notes/design/webassembly.md)). It imports only what it uses of `fd_write`, `fd_read`, `clock_time_get` and `proc_exit` from WASI preview 1. [`web/optimal.mjs`](web/optimal.mjs) provides them in a browser or in Node.

For WebAssembly, loops in `main` and in functions that are called at most 4 times become functions of their own, which hand back their state after 1, 2, 4, ... turns and are called again ([why and how](notes/design/hand-back.md)). An engine can only change to its better code between two calls. This changes speed and size, never a value.

What differs in WebAssembly: all memory together stays under 4 GiB (64 GiB on x86-64); beyond that the program stops with the same `out of memory` trap. A failed system call gives a negative number on both, but not the same one. The bits of a NaN depend on the processor and the engine. An engine may refuse to run a program, or stop it, for limits of its own, such as the size of its stack.

Loops over rows that follow each other, in one block or in functions called there, become one loop if they share an array ([how and when](notes/design/stage-fusion.md)). Each keeps its order, and may run up to 16 turns behind the one that it reads from. A loop over all elements counts as one over rows. An array allocated in that block and used only in the joined loop keeps the last 1, 2, 4, ... rows that are needed. This changes speed and memory, never a value. `optimal fuse` prints the program that results, which is itself a valid program, with each statement that was proved; `--no-fuse` turns it off.

- The stages write only arrays and variables, end by themselves (no `while`), and use indices that are sums of products, with a row that stays near the turn for an array to get smaller.
- The order is right because of `prove` statements, which the same checker decides in a copy of the function: for every pair of accesses of which one writes, no turn that changes places touches the same element.
- The joined program is checked again from the beginning, so every index in it is proved like those you write.

The vectoriser computes innermost loops in lanes of 8, 16, 32 or 64 bits, the narrowest in which every result is identical to the one the written types give ([how](notes/design/narrow-lanes.md)). This changes speed, never a value. A small vector body is repeated four times between two tests of the counter ([why](notes/design/unrolling.md)).

A value that one turn of a loop loads or stores, and one of the next four turns would load again, stays in a register if nothing else in the loop can write there ([when](notes/design/carried-values.md)).

An innermost loop may also carry reductions: variables that every turn combines with new values by `+`, `+%`, `-`, `-%`, `*`, `*%`, `&`, `|`, `^`, `min` or `max` on integers, or `+~` or `*~` on floats, and that nothing else in the loop reads. Each vector keeps a partial result, and they are joined after the loop ([how](notes/design/reductions.md)). For integers the result is identical.

The body of an innermost loop may contain `if`, `else`, `&&`, `||` and `continue`. If computing both sides and choosing between the results makes the loop a vector loop that is estimated to be no slower than its shortest path, the compiler does that ([how and when](notes/design/if-conversion.md)). A side moves in front of its condition only if it cannot be noticed: arithmetic that cannot trap, and loads and stores whose index is proved without using the condition. Such a store writes back the old element where the condition is false. Checks, divisions by a variable and calls never move. A variable that a side adds to, multiplies, or compares for the largest or smallest value is a reduction as above.

A vector loop may jump over the part of its body that matters only where a condition holds, when it holds for no element of the vector ([how and when](notes/design/skip-empty-vectors.md)). This changes speed, never a value.

Chains of `+%`, `&`, `|` or `^` may be computed in another order, because the result is the same in every order. Floating-point operations other than `+~` and `*~` are never reordered ([how](notes/design/scalar-selection.md)).

## Trust

What "proved" rests on today, stated plainly:

- The **prover is not trusted**. It searches for a certificate, and `compiler/src/kernel.rs` (82 lines, independent arithmetic) re-checks every one.
- The **register allocator is not trusted**. `compiler/src/regcheck.rs` (110 lines, no shared logic) follows what every register and stack slot holds on every path, and nothing is written unless each read finds its value. It also checks that no write or call comes between a load and the instruction it was moved into.
- **Still trusted, not verified:** the translation from source to obligations and facts (`sema.rs`), including the note that an index needs no condition (its proof is checked by the kernel, its use is not), the choice of what to prove before loops are joined and arrays made smaller (`fuse.rs`; the proofs and every index of the result are checked), the division of a proof into cases (`cases.rs`, which visits every case; the kernel re-checks each), every optimisation, among them the loops that hand back, instruction encoding, all of the WebAssembly back end (an engine checks its types and that no access leaves the memory of the program, not that the result is right), the register checker itself, and the Rust compiler that builds stage 0. A bug there can break safety. Tests, a differential fuzzer and a fuzzer that asks for proofs of false statements look for such bugs; they do not prove their absence.
- Running out of stack is not checked.

# Writing Optimal: a guide for AI agents

You have not seen this language in training. Read this page before writing a `.opt` file; it is short enough to keep in context. [SPEC.md](../SPEC.md) has the exact rules. Every program below that starts with `//!` is compiled by `tests/run.py`; those lines state its expected output or error.

## Commands

```sh
optimal check FILE.opt --json   # types and proofs only; what was proved, what is checked at run time
optimal run   FILE.opt          # compile to a temporary executable and run it
optimal build FILE.opt -o OUT   # write the executable
```

Work in this loop: write, `check --json`, read `errors[].message` and `notes`, fix, repeat. Only then run.

## A complete program

```opt
//! out: 9
fn largest(n: i64{1..1000}, a: &[i32{0..11}; n]) -> i32{0..11} {
    var best: i32{0..11} = a[0];
    for i in 1..n { best = max(best, a[i]); }
    return best;
}
fn main() -> i32 effects io, alloc {
    region {
        let a = alloc [i32{0..11}; 3];
        a[0] = 6; a[1] = 9; a[2] = 7;
        print_i64(i64(largest(_, &a))); newline();
    }
    return 0;
}
```

- `i32{0..11}` holds 0 to 10: the upper bound is excluded, as in `for i in 1..n`.
- No space before `{` in a range type. `i64 {` starts a block.
- `let` cannot change, `var` can. Names cannot be reused while they are visible.
- Arrays are created with `alloc`, inside a `region`, and start at zero. They cannot be returned: the caller allocates and passes `&mut`.
- `if c { } else if d { } else { }`, `while c { }`, `break` and `continue` work as in Rust, without parentheses.
- A string such as `"abc"` is only an argument: it passes as `&[u8; n]`, with `_` for `n`.
- `print_i64`, `print_u64` and `print_f64` need `effects io, alloc` (the last one also `trap`); `print` and `newline` only `io`.
- `_` as an argument means "the length of the array I am passing".

## Coming from C or Rust

| You may write | In Optimal |
|---|---|
| `i += 1` | `i = i + 1;` |
| `x as i64` | `i64(x)`: keeps the value, or it is an error |
| `x as u8` to cut bits | `u8%(x)` |
| `a.wrapping_add(b)`, unsigned `a + b` in C | `a +% b`, also `-%` and `*%` |
| `a + b` | exact: you must prove that it does not overflow |
| `-ffast-math` for one sum | `a +~ b`, `a *~ b` on floats: any order. Everything else stays strict |
| `let c = if p { x } else { y }` | `select(p, x, y)` evaluates both; or a `var` and an `if` |
| `a.len()` | the parameter that names the length: `n` in `&[T; n]` |
| `println!` | `print(_, "text")`, `print_i64`, `print_u64`, `print_f64`, `newline()` |
| structs, enums, closures, threads, slices, modules | not available yet |

## When a proof fails

`E-PROOF` means that the compiler does not know enough, or that the program is wrong. Check the second first. This one is wrong at `i = n - 1`:

```opt
//! error: E-PROOF
//! says: cannot prove index into `a` is below its length
fn shift(n: i64, a: &mut [i32; n]) { for i in 0..n { a[i] = a[i + 1]; } }
fn main() -> i32 { return 0; }
```

If it is right, state the missing fact. In order of preference:

1. **A range type** on the parameter or variable: `var at: i64{0..n} = 0;`
2. **`requires`**, when it relates several parameters. The caller must prove it.
3. **`invariant`**, for what stays true in every iteration of a loop. A variable that the loop changes is otherwise known only by its range type.
4. **`check`**, when only the run can tell, for example with input. The function must declare `effects trap`.

```opt
//! out: 40 2
// 2: the relation between the parameters is part of the contract.
fn sum_range(n: i64, a: &[i64; n], lo: i64, hi: i64) -> i64 requires 0 <= lo, hi <= n {
    var s: i64 = 0;
    for i in lo..hi { s = s +% a[i]; }
    return s;
}
// 3: `count` never passes `i`, so the exact addition cannot overflow.
fn count_over(n: i64{0..1000}, a: &[i64; n], limit: i64) -> i64 {
    var count: i64 = 0;
    for i in 0..n invariant 0 <= count && count <= i {
        if a[i] > limit { count = count + 1; }
    }
    return count;
}
fn main() -> i32 effects io, alloc {
    region {
        let a = alloc [i64; 4];
        for i in 0..4 { a[i] = i * 10 + 5; }
        print_i64(sum_range(_, &a, 1, 3)); print(_, " ");
        print_i64(count_over(_, &a, 20)); newline();
    }
    return 0;
}
```

4, with a value the compiler knows nothing about:

```opt
//! exit: 101
//! out: 
//! err: trap: check failed
fn pick(n: i64, a: &[i32; n], i: i64) -> i32 effects trap {
    check 0 <= i && i < n;
    return a[i];
}
fn main() -> i32 effects alloc, trap {
    region { let a = alloc [i32; 4]; return pick(_, &a, 9); }
}
```

### What is known after a branch or a loop

Write the `if`, the flag or the `break` you would write anyway. After it, the compiler knows what holds on every path, and proves each path by itself.

```opt
//! out: 2 7 -1
// Binary search: each branch moves one end, and the invariant holds after both.
fn lower_bound(n: i64, a: &[i64; n], key: i64) -> i64 ensures 0 <= result, result <= n {
    var lo: i64 = 0;
    var hi: i64 = n;
    while lo < hi invariant 0 <= lo && lo <= hi && hi <= n {
        let mid = lo + (hi - lo) / 2;
        if a[mid] < key { lo = mid + 1; } else { hi = mid; }
    }
    return lo;
}
// A flag: `at` is an index whenever `found` is true. `||` says so in the invariant.
fn last_equal(n: i64, a: &[i64; n], key: i64) -> i64 {
    var found: bool = false;
    var at: i64 = 0;
    for i in 0..n invariant !found || (0 <= at && at < n) {
        if a[i] == key { found = true; at = i; }
    }
    if found { return a[at]; }
    return -1;
}
// A `break`: the loop ended there or at its condition, and `i < n` tells which.
fn first_above(n: i64, a: &[i64; n], limit: i64) -> i64 {
    var i: i64 = 0;
    while i < n invariant 0 <= i {
        if a[i] > limit { break; }
        i = i + 1;
    }
    if i < n { return a[i]; }
    return -1;
}
fn main() -> i32 effects io, alloc {
    region {
        let a = alloc [i64; 4];
        a[0] = 1; a[1] = 3; a[2] = 7; a[3] = 9;
        print_i64(lower_bound(_, &a, 5)); print(_, " ");
        print_i64(last_equal(_, &a, 7)); print(_, " ");
        print_i64(first_above(_, &a, 20)); newline();
    }
    return 0;
}
```

When one path fails, the notes name it. Here the count grows by 2, so `count <= i` breaks when the `if` is taken. `count@2` is the value of `count` before the `if`:

```opt
//! error: E-PROOF
//! says: cannot prove loop invariant after an iteration
//! note: not proved when: the `if` at 7:9 is taken
fn twice(n: i64, a: &[i64; n]) -> i64 {
    var count: i64 = 0;
    for i in 0..n invariant 0 <= count && count <= i {
        if a[i] > 0 { count = count + 2; }
    }
    return count;
}
fn main() -> i32 { return 0; }
```

Two habits help:

- A condition on an array element teaches nothing about the element, because the array may change. Name it: `let v = a[i]; if 0 <= v && v < n { b[v] = 1; }`.
- `select(c, x, y)` computes both `x` and `y`, so `select(y != 0, x / y, 0)` is an error: use an `if`.

## Writing fast code

- Prefer facts to checks: `optimal check` should report nothing "checked at run time" in hot functions.
- Give elements a range when they are indices. `&[i32{0..n}; n]` lets you write `a[a[i]]` with no check.
- Innermost loops of the form `for i in lo..hi` that read and write `a[i]`, `a[i + 1]` and similar are vectorised. A body with `if` or a call is not, today; use `select`, `min` and `max` instead of `if`.
- A loop that adds up, counts, or finds the largest or smallest element is vectorised too: `s = s +% i64(a[i])`, `n = n +% select(a[i] > k, 1, 0)`, `m = max(m, a[i])`, also `-%`, `*%`, `&`, `|`, `^`, and several in one loop. Nothing else in the loop may read the variable. Choose its type for the result you need: adding bytes into an `i64` costs no more than into an `i32`.
- For floats, `+` keeps the written order, so a sum runs one element at a time. `s = s +~ x` lets the compiler choose the order, which is 5 to 20 times as fast from 100 elements on, while the data fits in the caches. The last digits may differ from those of `+`, and may change with the compiler. Use it when that is acceptable. `*~` is the same for products.
- Arrays passed as `&mut` never overlap another argument, so there is nothing to annotate.
- Keep arrays in the smallest element type that fits. A vector instruction handles 32 bytes, so the compiler computes in 8 or 16 bits when the results are sure to be identical, and you write the arithmetic in `i32` or `u32` as usual. It works out each size from the element types, the constants and the operations; `requires`, range types and conditions do not help here yet.
- For fixed-point arithmetic write `(x * k) >> 16` with `x` and `k` from 16-bit (or smaller) data or constants: it becomes one instruction on 16 values.
- A right shift or a comparison of a value that may need more than 16 bits, or a product of such values followed by a shift, is computed 32 bits at a time. `& 255` or a smaller element type on the input brings it back.

```opt
//! out: 254 127
// Both loops work on 16 bytes at a time: the sum of three bytes fits 16 bits.
fn main() -> i32 effects io, alloc {
    region {
        let n: i64 = 100;
        let a = alloc [u8; n];
        let d = alloc [u8; n];
        for i in 0..n { a[i] = 255; }
        // 3 * 255 * 21845 >> 16 is an exact division by 3, rounded down.
        for i in 0..n { d[i] = u8(((i32(a[i]) * 3) * 21845) >> 16); }
        print_i64(i64(d[99])); print(_, " ");
        for i in 0..n { d[i] = u8((i32(a[i]) + i32(a[i])) >> 2); }
        print_i64(i64(d[99])); newline();
    }
    return 0;
}
```

```opt
//! out: 32640 255 128 5050
// Sums and extremes of an array. The float sum is exact here, so its order cannot be seen.
fn main() -> i32 effects io, alloc {
    region {
        let n: i64 = 256;
        let a = alloc [u8; n];
        let x = alloc [f64; 100];
        for i in 0..n { a[i] = u8(i); }
        for i in 0..100 { x[i] = f64(i + 1); }
        var sum: i64 = 0; var most: u8 = 0; var over: i64 = 0;
        for i in 0..n {
            sum = sum +% i64(a[i]);
            most = max(most, a[i]);
            over = over +% select(a[i] > 127, 1, 0);
        }
        var total: f64 = 0.0;
        for i in 0..100 { total = total +~ x[i]; }
        print_i64(sum); print(_, " "); print_u64(u64(most)); print(_, " "); print_i64(over); print(_, " ");
        if total == 5050.0 { print_i64(5050); } newline();
    }
    return 0;
}
```

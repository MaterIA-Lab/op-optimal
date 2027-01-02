# Writing Optimal: a guide for AI agents

You have not seen this language in training. Read this page before writing a `.opt` file; it is short enough to keep in context. [SPEC.md](../SPEC.md) has the exact rules. Every program below that starts with `//!` is compiled by `tests/run.py`; those lines state its expected output or error.

## Commands

```sh
optimal check FILE.opt --json   # types and proofs only; what was proved, what is checked at run time
optimal run   FILE.opt          # compile to a temporary executable and run it
optimal build FILE.opt -o OUT   # write the executable
optimal build FILE.opt --target=wasm32 -o OUT.wasm   # the same program for a browser or any WASI host
node web/run.mjs OUT.wasm       # run it in Node
optimal fuse  FILE.opt [--json] # which loops over rows were joined, what was proved for it, and why others were not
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
- `const N: i64 = W * H;` at the top of the file: a number, `true`, `false`, or `+ - * / %` of integers and constants defined before it.
- `let` cannot change, `var` can. Names cannot be reused while they are visible.
- Arrays are created with `alloc`, inside a `region`, and start at zero. They cannot be returned: the caller allocates and passes `&mut`.
- `if c { } else if d { } else { }`, `while c { }`, `break` and `continue` work as in Rust, without parentheses.
- A string such as `"abc"` is only an argument: it passes as `&[u8; n]`, with `_` for `n`.
- `sys_read(fd, &mut buf, from, count)` and `sys_write(fd, &buf, from, count)` work on `[u8]` and give the number of bytes, 0 at the end of the input, or a negative number.
- `print_i64`, `print_u64` and `print_f64` need `effects io, alloc` (the last one also `trap`); `print` and `newline` only `io`.
- `_` as an argument means "the length of the array I am passing".

### The same program in a browser

Nothing in the source changes. The page reads the module and runs it with [`web/optimal.mjs`](../web/optimal.mjs), a file without dependencies. What the program reads from file 0 is `input`; what it writes to file 1 is `output`. Bytes are bytes: an image can go in and out this way.

```js
import { run } from "./optimal.mjs";
const module = await WebAssembly.compileStreaming(fetch("program.wasm"));
const { code, output, error } = run(module, { input: bytes });   // code 101: a check failed, and `error` says which
```

`run` returns when the program ends, so long work belongs in a Web Worker. Loops can be anywhere, also directly in `main`: the compiler makes sure that the engine's better code reaches them while they run. This program reads bytes, changes them and writes them, in a browser as in Linux:

```opt
//! out: ok
fn invert(n: i64, a: &mut [u8; n]) { for i in 0..n { a[i] = 255 - a[i]; } }
fn main() -> i32 effects io, alloc {
    region {
        let a = alloc [u8; 65536];
        var n: i64{..65537} = 1;
        while n > 0 {
            n = sys_read(0, &mut a, 0, 65536);
            if n > 0 { invert(_, &mut a); let w = sys_write(1, &a, 0, n); if w < n { return 1; } }
        }
        print(_, "ok"); newline();
    }
    return 0;
}
```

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
- Innermost loops of the form `for i in lo..hi` that read and write `a[i]`, `a[i + 1]` and similar are vectorised. A body with a call that is not inlined, a check, an inner loop or a `break` is not.
- Write the `if` you would write anyway: `if a[i] > k { count = count +% 1; }` costs the same as with `select`. Both sides are computed for many elements at once when that pays, also with `else`, `&&`, `||`, nested `if`s and `continue`. Two things prevent it: a side that divides an integer by a variable or has a check, and an index that is only inside the array because of the condition.
- Much work behind a condition is fine too: 4, 8, 16 or 32 neighbouring elements share one test, and if the condition holds for none of them, all their work is skipped. So keep the condition cheap, put all the expensive work behind it, and let elements that need the work be neighbours if you choose the order. What stays one element at a time is a long row of steps in which each waits for the one before: from about 13 products of `i32`, or 11 products and sums of `f64`.
- A loop that adds up, counts, or finds the largest or smallest element is vectorised too: `s = s +% i64(a[i])`, `if a[i] > k { n = n +% 1; }`, `m = max(m, a[i])`, also `-%`, `*%`, `&`, `|`, `^`, and several in one loop. Nothing else in the loop may read the variable. Choose its type for the result you need: adding bytes into an `i64` costs no more than into an `i32`.
- For floats, `+` keeps the written order, so a sum runs one element at a time. `s = s +~ x` lets the compiler choose the order, which is 5 to 20 times as fast from 100 elements on, while the data fits in the caches. The last digits may differ from those of `+`, and may change with the compiler. Use it when that is acceptable. `*~` is the same for products.
- Write an image or grid program as a row of simple passes, each a function with its loops, with whole arrays between them. Passes that follow each other and share an array become one loop that does a few rows of each, and an array used only between them keeps only those rows. `optimal fuse` shows the result as a program, with the reasons. What helps it:
  - index as `y * w + x`, with the outer loop over `y`; `let p = y * w + x` and then `src[p - w]` is the same. Neighbour rows by a loop (`for dy in -1..2`) or held at the border (`max(y - 1, 0) * w + x`) are understood;
  - `alloc` the arrays between the passes next to the calls, and do not use them afterwards;
  - put nothing that prints, and no `while`, between the passes. A value computed from a whole array, such as its largest element, splits the row in two;
  - a pass whose output has another number of rows than its input is not joined with it yet.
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
//! out: 64 8964
//! fuse: `soft` keeps 2 rows of 64 instead of h * w
// Two passes. `soft` is written as a whole image and takes 128 bytes.
fn smooth(w: i64{3..4096}, h: i64{3..4096}, src: &[u8; h * w], dst: &mut [u8; h * w]) {
    for y in 0..h { for x in 0..w {
        let up = i32(src[max(y - 1, 0) * w + x]); let down = i32(src[min(y + 1, h - 1) * w + x]);
        dst[y * w + x] = u8((up + 2 * i32(src[y * w + x]) + down) >> 2);
    } }
}
fn slope(w: i64{3..4096}, h: i64{3..4096}, src: &[u8; h * w], dst: &mut [u8; h * w]) {
    for y in 1..h { for x in 0..w {
        let d = i32(src[y * w + x]) - i32(src[(y - 1) * w + x]);
        dst[y * w + x] = u8(max(d, -d));
    } }
}
fn main() -> i32 effects io, alloc {
    region {
        let w: i64 = 64; let h: i64 = 48;
        let src = alloc [u8; h * w]; let soft = alloc [u8; h * w]; let out = alloc [u8; h * w];
        for i in 0..h * w { src[i] = u8((i / 64 * 3 + i % 7) % 256); }
        smooth(w, h, &src, &mut soft);
        slope(w, h, &soft, &mut out);
        var sum: i64 = 0;
        for i in 0..h * w { sum = sum +% i64(out[i]); }
        print_i64(w); print(_, " "); print_i64(sum); newline();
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

```opt
//! out: 20
// Rare, expensive work: most groups of 8 elements need none of it and skip it.
fn main() -> i32 effects io, alloc {
    region {
        let n: i64 = 2000;
        let a = alloc [f32; n]; let d = alloc [f32; n];
        for i in 0..n { a[i] = f32(i % 100); }
        for i in 0..n {
            if a[i] == 99.0 { d[i] = sqrt(sqrt(a[i] * a[i] * a[i] + 1.0) / (a[i] + 2.0)) + sqrt(a[i] + 1.0) * 2.0; }
        }
        var done: i64 = 0;
        for i in 0..n { if d[i] > 23.0 { done = done +% 1; } }
        print_i64(done); newline();
    }
    return 0;
}
```

```opt
//! out: 3 127 1 0 100 -4
// An `if` in each loop, and all four are computed many elements at a time.
fn main() -> i32 effects io, alloc {
    region {
        let n: i64 = 1000;
        let a = alloc [i32; n]; let price = alloc [f64; n]; let text = alloc [u8; n]; let d = alloc [i32; n];
        for i in 0..n { a[i] = i32(i % 200) - 100; price[i] = f64(i % 4) * 0.5; text[i] = u8(i % 128); }
        // Count bytes: spaces, and the largest that is not a letter of the alphabet in lower case.
        var spaces: i64 = 0; var top: u8 = 0;
        for i in 0..100 {
            if text[i] == 32 || text[i] == 9 || text[i] == 10 { spaces = spaces +% 1; }
            if !(text[i] >= 97 && text[i] <= 122) { top = max(top, text[i]); }
        }
        for i in 100..n { if text[i] > top { top = text[i]; } }
        // Add only some elements; the order of a float sum must be free, hence `+~`.
        var total: f64 = 0.0;
        for i in 0..n { if price[i] > 0.75 { total = total +~ price[i]; } }
        // Store only some: the other elements of `d` keep what they had.
        for i in 0..n { if a[i] < 0 { continue; } d[i] = a[i]; }
        // `continue` and two variables.
        var low: i32 = 0; var below: i64 = 0;
        for i in 0..n { let x = a[i]; if x >= -96 { continue; } below = below +% 1; low = min(low, x + 96); }
        print_i64(spaces); print(_, " "); print_u64(u64(top)); print(_, " ");
        if total == 625.0 { print_i64(1); } print(_, " "); print_i64(i64(d[5])); print(_, " "); print_i64(i64(d[200]) + 100); print(_, " "); print_i64(i64(low)); newline();
    }
    return 0;
}
```

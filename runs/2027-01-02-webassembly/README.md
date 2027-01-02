---
title: The same program in the browser
date: 2027-01-02 03:20
verdict: promising
milestone: 2
summary: The compiler now also writes WebAssembly, the format that browsers run, from the same internal program as the Linux version. The six test programs give identical results in both, and in Node they run at 1.41 times the speed of what the C compiler clang produces for the browser. Without the image blur, which weighs most, it is 1.09 times.
model: claude-opus-5-6 (configured id; the serving model may differ)
agent: claude
host: cloud-xeon-2.3-2c
result: 1.41× [1.40, 1.41] clang's WebAssembly over six kernels, 0.96× to 4.94× per kernel, 1.09× without blur; 1.26× the time of the native programs; 8,000 random programs built three ways with no mismatch
baseline: clang 18.1 --target=wasm32 -O3 -msimd128, the faster of 32-bit and 64-bit indices, in the same Node 22
closes: [WebAssembly back end, order of float sums across targets]
opens: [loops written directly in main stay in the slow code of an engine, functions that a page can call]
cost: not captured
speedup: 1.41
how: Programs for Linux and for the browser share every step but the last. That last step now has a second version that writes WebAssembly. Each group of 32 bytes that the Linux program handles at once becomes two groups of 16, the size browsers offer, so both versions do the same work in the same order.
compared_with: The same algorithms in C, translated to WebAssembly by clang with full optimisation and run in the same program (Node 22, which uses the engine of Chrome). C was built with 32-bit and with 64-bit positions and the faster one counts. Rust could not be installed for WebAssembly on this machine.
faster_where: 4.9× on the image blur, 1.37× on the matrix product, 1.15× on SHA-256 and 1.05× on the prime sieve; 0.99× on following pointers and 0.96× on the sparse product, so slightly slower there. All on one shared machine. Against our own Linux programs it takes between 1.04 and 1.72 times as long. Loops written directly in the main function are not measured and stay slow.
title_es: El mismo programa en el navegador
result_es: Mismos resultados en Linux y en el navegador, y 1,41 veces la velocidad del C de clang para el navegador, de media en seis pruebas (1,09 sin el desenfoque de imagen).
how_es: Los programas para Linux y para el navegador comparten todos los pasos menos el último. Ese último paso tiene ahora una segunda versión que escribe WebAssembly, el formato que ejecutan los navegadores. Cada grupo de 32 bytes que el programa de Linux trata de una vez se convierte en dos de 16, el tamaño que ofrecen los navegadores, así que las dos versiones hacen el mismo trabajo en el mismo orden.
compared_with_es: Los mismos algoritmos en C, traducidos a WebAssembly por clang con toda la optimización y ejecutados en el mismo programa (Node 22, que usa el motor de Chrome). C se compiló con posiciones de 32 y de 64 bits y cuenta la versión más rápida. Rust no se pudo instalar para WebAssembly en esta máquina.
faster_where_es: 4,9× en el desenfoque de imagen, 1,37× en el producto de matrices, 1,15× en SHA-256 y 1,05× en la criba de primos; 0,99× al seguir punteros y 0,96× en el producto disperso, donde es algo más lento. Todo en una sola máquina compartida. Frente a nuestros propios programas de Linux tarda entre 1,04 y 1,72 veces más. Los bucles escritos directamente en la función principal no se han medido y siguen siendo lentos.
---

# The same program in the browser

`optimal build FILE.opt --target=wasm32` writes a WebAssembly module. The [design note](../../notes/design/webassembly.md) has the alternatives and why each choice won.

## Written first, in the claim

- **Hypothesis:** the optimised SSA can be written as WebAssembly with SIMD without a second optimiser, print the same bytes as the native program, and run at least as fast as clang in the same engine.
- **Drop it if** results differ for a reason the back end cannot fix, or the geometric mean is under 0.8× clang because of this design.

## Speed

`ROUNDS=21 python3 bench/wasm.py`, medians over 21 interleaved processes, best repetition of each ([data](measurements.json)). Every program prints the same checksum.

| Kernel | Optimal | clang, 64-bit indices | clang, 32-bit indices | Native Optimal | clang / Optimal (95%) | Optimal / native |
|---|---|---|---|---|---|---|
| blur | 0.644 ms | 3.179 | 3.182 | 0.374 | 4.94× [4.92, 4.94] | 1.72× |
| matmul | 3.185 ms | 4.358 | 4.467 | 2.012 | 1.37× [1.36, 1.37] | 1.58× |
| sha256 | 0.851 ms | 0.996 | 0.979 | 0.753 | 1.15× [1.14, 1.16] | 1.13× |
| sieve | 5.118 ms | 19.682 | 5.369 | 4.773 | 1.05× [1.04, 1.06] | 1.07× |
| chase | 7.430 ms | 7.327 | 7.345 | 6.261 | 0.99× [0.98, 0.99] | 1.19× |
| spmv | 0.203 ms | 0.198 | 0.196 | 0.196 | 0.96× [0.94, 0.97] | 1.04× |
| **geometric mean** | | | | | **1.41× [1.40, 1.41]** | 1.26× |

Without blur the mean is 1.09×. The intervals cover the variation inside this run, on one shared host and one engine.

**The first figure was wrong.** It said 1.55× ([data](first-reference.json)), with the sieve at 3.8×: our C reference counted with 64-bit numbers, which slows clang down on a target with 32-bit addresses. Now both forms are built and the faster one counts. Six forms of the blur in C were tried (rows as pointers, 16-bit sums, each with both index types); the original is the fastest.

**A measured improvement:** letting the engine add constant offsets took the matrix product from about 3.55 to 3.20 ms and left the others as they were.

**An unexpected one:** in the first version SHA-256 took 4.4 ms. V8 compiles each function quickly first and well later, but cannot replace one that is running, and we had inlined the kernels into `main`. Functions with loops are no longer inlined into code that runs once. Loops written directly in `main` still have the problem.

## Is it right?

- **Differential fuzzer:** every program now has a third build, run in Node. The first version failed in 25 of 1,500 programs, all from one cause: a shift by more than the width of a vector lane. After the fix, 2,000, then 6,000 and 2,000 more programs without a mismatch. The first 2,000 ran before constant offsets were added, the other 8,000 after.
- **Tests:** all 100 pass. Those that run and the programs in the guide also run as WebAssembly, with and without every branch flattened, in our own host and in Node's.
- **Faults:** 25 faults in `wasm.rs`, all caught, three of them only after writing a test. Two more that we tried cannot be seen or need an array that ends at 4 GiB to the byte; `tests/mutants.py` says so.
- **Other engines:** wasmtime runs 59 of 60 tests ([script](wasmtime_check.py)); it refuses the exit code 255 of the other. Chromium 159 prints the six right checksums ([script](browser_check.cjs)).
- **Native programs:** 48 of 48 compile to the same bytes as before.

## Not done

- No reference in Rust: its WebAssembly library could not be downloaded on this machine.
- One engine timed (V8), on one host.
- A page can only run the whole program, with bytes in and bytes out.

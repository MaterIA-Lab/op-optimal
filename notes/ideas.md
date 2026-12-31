---
author: agent:claude
---

# Ideas

Suggestions, not rules. Each one needs a measured gain before it stays. The objective decides: memory, robustness and CPU. "Owner" marks what the owner suggested on 2026-12-31; the assessment under it is the agent's.

## 1. Proofs in the style of Lean (owner)

- **Have already:** an untrusted search and a small kernel that re-checks its answer, which is Lean's structure. It only covers integer inequalities.
- **Next use:** optimisations that carry a certificate, and lemmas a program can state and reuse.
- **Risk:** full Lean proofs are slow to write and to check. Keep automatic proof as the normal case.

## 2. Search for the best plan, as in PDDL (owner)

- **Where it fits:** choosing the order of loop transformations, instruction selection and scheduling, and data layout. Each has a state, legal actions and a cost, which is what a planner takes.
- **Compare with:** equality saturation and plain beam search with measured costs.
- **Choosing the algorithm:** no compiler can find the best algorithm for any program. It can choose among known implementations of one contract (sort, search, map, matrix product) from the proved sizes and ranges and from measurements on the machine. Start there.
- **Kill test:** the plan found is not faster than the fixed order of passes on programs that were not used to tune it.

## 3. Say how the machine is used (owner)

Memory, caches, threads, locks and system calls stated in the program or its types.

- **Fewer system calls, what is possible:** memory from one reservation, as today; the clock without entering the kernel (today `clock_ns` does enter it); locks that enter the kernel only when they must wait; many small tasks over a few threads with our own scheduler; input and output in batches (`io_uring`).
- **What is not:** a normal program cannot open files, use the network or create threads without the kernel, and the kernel still decides which thread runs. Going round it needs a dedicated device or our own operating system.
- **In the language:** threads whose data is proved separate, so most locks disappear; a memory limit as an effect; cache-line and page layout chosen from facts.
- **Kill test:** against pthreads, Rayon and Tokio on the same work, time and peak memory.

## 4. Tools made for an AI (owner)

An agent should ask the compiler and the running program, instead of inferring the answer from the source.

- **Questions to answer, as JSON:** what is known about a value at a line; why a proof failed and the smallest fact that would fix it; why a loop was not vectorised; which instructions and how many cycles a line costs; what each optimisation did.
- **Running programs:** time, cycles, cache misses and memory per loop, tied to the source line.
- **Form:** commands of `optimal` first, then an MCP server over the same code, with no dependencies. The commands also serve agents without MCP.
- **Limit:** the tools report facts; whether the program does what was asked still needs contracts and tests.
- **Kill test:** fresh agents fix and speed up the same programs with and without the tools; compare success, attempts and tokens.

## 5. Structures from C and Rust (owner)

Structs, enums with data, slices, growable arrays and maps as a starting point. Improve them where Optimal knows more, for example layout and index ranges.

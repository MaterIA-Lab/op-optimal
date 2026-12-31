#!/usr/bin/env python3
"""Interleaved times of several builds of each kernel. Usage: ablation.py DIR ROUNDS; DIR holds NAME-VARIANT files.
The variants were built by a private copy of the compiler with one rule switched off by an environment variable."""
import collections, glob, os, random, statistics as st, subprocess, sys
d, rounds = sys.argv[1], int(sys.argv[2]); t = collections.defaultdict(list)
by = collections.defaultdict(list)
for f in glob.glob(d + "/a-*"): _, k, v = os.path.basename(f).split("-"); by[k].append(v)
random.seed(1)
for k, vs in sorted(by.items()):
    for _ in range(rounds):
        random.shuffle(vs)
        for v in vs: t[k, v].append(int(subprocess.run(["taskset", "-c", "1", f"{d}/a-{k}-{v}"], capture_output=True, text=True, check=True).stdout.split()[0]))
    base = st.median(t[k, "none"])
    print(f"{k:8}" + "".join(f" {v} {st.median(t[k, v]) / base:.3f}" for v in sorted(vs, key=lambda v: st.median(t[k, v]))))

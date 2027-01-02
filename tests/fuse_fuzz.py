#!/usr/bin/env python3
"""Fuzzer for stage fusion: random rows of loops over images, with and without fusion, against Python.

Each program has loops over rows that read and write shared arrays in many ways: shifted rows, borders that
nobody writes, stores behind a condition, several stores in a turn, rows in reverse or by columns, sums that
go through all rows, in one function or in several. Every program must print what the evaluator says when built as
usual, with --no-fuse, and after `optimal fuse` has printed it as a program; some also as WebAssembly.
Usage: fuse_fuzz.py [count] [first-seed]
"""
import json, os, random, re, subprocess, sys, tempfile
ROOT = os.path.dirname(os.path.abspath(__file__))
OPT = os.environ.get("OPTIMAL") or os.path.join(ROOT, "../compiler/target/release/optimal")
WASM = os.environ.get("WASM") != "0"
def i32(v): v &= 0xffffffff; return v - (1 << 32) if v >> 31 else v
KEEP = {"i32": lambda v: v, "u8": lambda v: v & 255, "i64": lambda v: v}

class Gen:
    """Every piece of the program is made twice: as Optimal and as a Python statement."""
    def __init__(s, seed):
        s.r = r = random.Random(seed); s.n = 0
        s.w = r.randint(6, 11); s.h = r.choice([6, 6, 7, 8, 9, 12, 20, 33])
        s.num = r.random() < .3            # the width is a number in the source
        s.types = {}; s.sums = []; s.reading = False
    def name(s, p="v"): s.n += 1; return f"{p}{s.n}"
    def col(s, x, lo, hi):
        """A place in a row: from x, whose loop runs lo..w-hi, or fixed, or looked up."""
        r = s.r; k = r.random()
        if x and k < .8: c = r.randint(-lo, hi); return (f"{x} {'+' if c >= 0 else '-'} {abs(c)}",) * 2 if c else (x, x)
        if k < .87: return s.W, "w"  # never valid alone; replaced below
        if k < .95: c = r.randint(0, 5); return str(c), str(c)
        return (f"col[{x}]", f"col[{x}]") if x else ("0", "0")
    def at(s, y, x, a, b, lo, hi):
        """An index, for a turn y in a..h-b."""
        r = s.r; c = r.choice([0, 0, 0, 0, -1, 1, 2, -2, r.randint(-a, b)]); c = max(-a, min(b, c))
        row = f"({y} {'+' if c >= 0 else '-'} {abs(c)})" if c else y
        rq = row
        if r.random() < .12 and s.reading:  # stops at the border instead of leaving the image
            k = r.choice([-3, -2, -1, 1, 2, 3]); row, rq = (f"max({y} - {-k}, 0)", f"max({y} - {-k}, 0)") if k < 0 else (f"min({y} + {k}, {s.H} - 1)", f"min({y} + {k}, h - 1)")
        if r.random() < .04: row = rq = f"({s.H} - 1 - {y})"
        o, p = s.col(x, lo, hi)
        t = f"{row} * {s.W} + {o}" if r.random() < .85 else f"{o} + {s.W} * {row}"
        q = f"{rq} * w + {p}"
        if o == s.W: t, q = f"{row} * {s.W} + {s.W} - 1", f"{rq} * w + w - 1"
        return t, q
    def value(s, *a, **k):
        s.reading = True; v = s.values(*a, **k); s.reading = False; return v
    def values(s, arrays, y, x, a, b, lo, hi, d=3):
        r = s.r; o, p = str(c := r.randint(1, 99)), str(c)
        for _ in range(r.randint(1, d)):
            n = r.choice(arrays); i, j = s.at(y, x, a, b, lo, hi); k = r.randint(1, 9)
            load = {"i32": f"{n}[{i}]", "u8": f"i32({n}[{i}])", "i64": f"i32%({n}[{i}])"}[s.types[n]]
            o, p = f"{o} +% {load} *% {k}", f"{p} + i32({n}[{j}]) * {k}"
        if r.random() < .3: o, p = f"{o} +% i32({y}) *% 3", f"{p} + {y} * 3"
        return o, f"i32({p})"
    def store(s, n, i, j, v, w):
        t = s.types[n]; return f"{n}[{i}] = {v if t == 'i32' else f'u8%({v})' if t == 'u8' else f'i64({v})'};", f"{n}[{j}] = KEEP['{t}']({w})"
    def stage(s, reads, writes, sums):
        """One loop over rows. Gives its lines in both languages."""
        r = s.r; y, x = s.name("y"), s.name("x"); a, b = r.choice([0, 1, 1, 2, 3]), r.choice([0, 1, 1, 2, 3]); lo, hi = r.choice([0, 0, 1, 2]), r.choice([0, 0, 1, 2])
        n = r.choice(writes); O, Q = [], []
        def put(d, o, q): O.append("    " * d + o); Q.append("    " * d + q)
        if r.random() < .05:
            # By columns: each turn touches every row.
            m = r.choice(reads)
            put(0, f"for {y} in 0..{s.W} {{", f"for {y} in range(0, w):"); put(1, f"for {x} in 0..{s.H} {{", f"for {x} in range(0, h):")
            load = {"i32": f"{m}[{x} * {s.W} + {y}]", "u8": f"i32({m}[{x} * {s.W} + {y}])", "i64": f"i32%({m}[{x} * {s.W} + {y}])"}[s.types[m]]
            put(2, *s.store(n, f"{x} * {s.W} + {y}", f"{x} * w + {y}", f"{load} +% 1", f"i32({m}[{x} * w + {y}] + 1)")); O += ["    }", "}"]
            return O, Q
        if r.random() < .2:
            # Over all elements, often as the ground for a stage that only writes the inside.
            m = r.choice(reads); c = r.randint(1, 9); i = s.name("at")
            put(0, f"for {i} in 0..h * {s.W} {{", f"for {i} in range(0, h * w):")
            load = lambda m, i: {"i32": f"{m}[{i}]", "u8": f"i32({m}[{i}])", "i64": f"i32%({m}[{i}])"}[s.types[m]]
            k = r.random()
            if k < .15: put(1, f"if {load(m, i)} % 3 == 0 {{ continue; }}", f"if {m}[{i}] % 3 == 0: continue")
            put(1, *s.store(n, i, i, f"{load(m, i)} *% {c}", f"i32({m}[{i}] * {c})")); O.append("}")
            if r.random() < .5: return O, Q
            reads = [m, m, *reads]
        put(0, f"for {y} in {a}..{s.H}{f' - {b}' if b else ''} {{", f"for {y} in range({a}, h - {b}):")
        own = r.random() < .25             # the written place is given a name first
        if r.random() < .15:               # a border, outside the inner loop
            i, j = s.at(y, None, a, b, 0, 0); put(1, *s.store(n, i, j, *s.value(reads, y, None, a, b, 0, 0, 1)))
        to = f"{s.W} - {hi}" if hi else s.W; bound = f"range({lo}, w - {hi})"
        if r.random() < .08: to, bound = f"min({to}, {y} + {lo})", f"range({lo}, min(w - {hi}, {y} + {lo}))"
        put(1, f"for {x} in {lo}..{to} {{", f"for {x} in {bound}:")
        if r.random() < .08: put(2, f"if {x} == {lo + 1} {{ {'continue' if r.random() < .6 else 'break'}; }}", ""); stop = "continue" if "continue" in O[-1] else "break"; Q[-1] = f"        if {x} == {lo + 1}: {stop}"
        d = 2
        if r.random() < .12 and lo >= 1 and hi >= 1 and a >= 1 and b >= 1:
            z, m = s.name("step"), r.choice(reads); g, e = s.value(reads, y, x, a, b, lo, hi, 1)
            put(2, f"var {z}: i64{{1..{s.W} + 2}} = 1;", f"{z} = 1"); put(2, f"if ({g}) & 1 == 0 {{ {z} = {s.W} + 1; }}", f"if ({e}) & 1 == 0: {z} = w + 1")
            sign = r.choice("+-"); load = {"i32": "{}", "u8": "i32({})", "i64": "i32%({})"}[s.types[m]].format(f"{m}[{y} * {s.W} + {x} {sign} {z}]")
            put(2, *s.store(n, f"{y} * {s.W} + {x}", f"{y} * w + {x}", load, f"i32({m}[{y} * w + {x} {sign} {z}])"))
        if r.random() < .15:
            # The sum of a few rows, by a loop over them.
            m, v, dy = r.choice(reads), s.name("v"), s.name("dy"); up, dn = r.randint(0, a), r.randint(0, b)
            put(2, f"var {v}: i32 = 0;", f"{v} = 0"); put(2, f"for {dy} in {-up}..{dn + 1} {{", f"for {dy} in range({-up}, {dn + 1}):")
            load = {"i32": "{}", "u8": "i32({})", "i64": "i32%({})"}[s.types[m]].format(f"{m}[{y} * {s.W} + {x} + {dy} * {s.W}]")
            put(3, f"{v} = {v} *% 3 +% {load};", f"{v} = i32({v} * 3 + i32({m}[({y} + {dy}) * w + {x}]))"); O.append("        }")
            put(2, *s.store(n, f"{y} * {s.W} + {x}", f"{y} * w + {x}", v, v))
        for _ in range(1 if r.random() < .8 else 2):
            o, q = s.value(reads, y, x, a, b, lo, hi); k = r.random()
            if r.random() < .6: i = (f"{y} * {s.W} + {x}", f"{y} * w + {x}")
            else: i = s.at(y, x, a, b, lo, hi)
            if own: v = s.name("at"); put(d, f"let {v} = {i[0]};", f"{v} = {i[1]}"); i = (v, v)
            if k < .2:
                c, e = s.value(reads, y, x, a, b, lo, hi, 1); put(d, f"if ({c}) & 1 == 0 {{", f"if ({e}) & 1 == 0:"); put(d + 1, *s.store(n, *i, o, q))
                if r.random() < .4: put(d, "} else {", "else:"); put(d + 1, *s.store(n, *i, "7", "7"))
                O.append("    " * d + "}")
            else: put(d, *s.store(n, *i, o, q))
        if sums and r.random() < .25: put(2, f"{sums[0]} = {sums[0]} *% 31 +% {o};", f"{sums[0]} = i32({sums[0]} * 31 + {q})")
        elif sums and r.random() < .1: put(2, *s.store(n, *i, sums[0], sums[0]))
        O += ["    }", "}"]
        return O, Q
    def program(s):
        r = s.r; s.W, s.H = (str(s.w) if s.num else "w"), "h"
        arrays = ["src"]; s.types["src"] = r.choice(["i32", "u8"]); fns, body, run = [], [], []
        count = r.randint(2, 5); temps = [s.name("t") for _ in range(count)]
        for t in temps: s.types[t] = r.choice(["i32", "u8", "u8", "i64"])
        size = lambda: r.choice([f"h * {s.W}", f"{s.W} * h", "size"])
        body.append(f"let size = h * {s.W};")
        late = set()
        for t in temps:
            if r.random() < .2: late.add(t)
            else: body.append(f"let {t} = alloc [{s.types[t]}; {size()}];")
            run.append(f"{t} = [0] * (h * w)")
        sums = []
        if r.random() < .3: sums = [s.name("s")]; body.append(f"var {sums[0]}: i32 = 1;"); run.append(f"{sums[0]} = 1")
        written = []
        for k in range(count):
            # Usually the next array, sometimes one that exists already.
            new = temps[k] if r.random() < .85 else r.choice(temps[:k + 1])
            for t in temps[:k + 1]:
                if t in late: late.discard(t); body.append(f"let {t} = alloc [{s.types[t]}; {size()}];")
            reads = (written[-1:] * 3 + written + ["src"]) if r.random() < .93 else ["src", new]
            if r.random() < .08: reads = reads + [new]
            o, q = s.stage(reads, [new], sums); text = "\n".join(o)
            if r.random() < .5 and not (sums and sums[0] in text) and "col[" not in text:
                # As a function of its own, which sometimes holds the next stage too.
                f = s.name("part"); used = sorted({n for n in reads + [new] if re.search(rf"\b{n}\b", text)}); wr = {new}
                if r.random() < .3:
                    o2, q2 = s.stage([new, *[u for u in used if u != new]], [new], []); t2 = "\n".join(o2)
                    if "col[" not in t2: text += "\n" + t2; q = q + q2
                used = [u for u in used]
                ps = ", ".join(f"{u}: &{'mut ' if u in wr else ''}[{s.types[u]}; h * {s.W}]" for u in used)
                fns.append(f"fn {f}(w: i64{{6..1000}}, h: i64{{6..1000}}, {ps}) {{\n{text}\n}}\n")
                body.append(f"{f}(w, h, {', '.join(('&mut ' if u in wr else '&') + u for u in used)});")
            else: body += text.split("\n")
            if r.random() < .1: v = s.name("k"); body.append(f"let {v} = h + {k};")
            run += q; written.append(new)
        shown = [written[-1]] + [t for t in temps if t in written[:-1] and r.random() < .25]
        for t in dict.fromkeys(shown):
            body.append(f"for z in 0..h * {s.W} {{ print_i64(i64({t}[z])); print(_, \" \"); }} newline();"); run.append(f"out.append(''.join(f'{{v}} ' for v in {t}) + '\\n')")
        for v in sums: body.append(f"print_i64(i64({v})); newline();"); run.append(f"out.append(f'{{{v}}}\\n')")
        frames = r.choice([1, 1, 1, 2]); inner = "\n".join("        " + l for l in "\n".join(body).split("\n"))
        known = r.random() < .2
        work = f"region {{\n{inner}\n    }}"
        src = "".join(fns) + f"fn work(w: i64{{6..1000}}, h: i64{{6..1000}}, src: &[{s.types['src']}; h * {s.W}], col: &[i64{{0..{s.W}}}; w]) effects io, alloc{f' requires w == {s.W}' if s.num else ''} {{\n    {work}\n}}\n"
        src += (f"fn main() -> i32 effects io, alloc {{\n    region {{\n        let w: i64 = {s.w}; let h: i64 = {s.h};\n        let src = alloc [{s.types['src']}; h * w]; let col = alloc [i64{{0..w}}; w];\n"
                f"        for i in 0..h * w {{ src[i] = {s.types['src']}((i * 37 + 11) % 251); }}\n        for i in 0..w {{ col[i] = (i * 5 + 2) % w; }}\n"
                f"        for frame in 0..{frames} {{ work(w, h, &src, &col); }}\n    }}\n    return 0;\n}}\n")
        if s.num: src = src.replace(f"let w: i64 = {s.w};", f"let w: i64 = {s.w};")
        out = []; env = {"w": s.w, "h": s.h, "i32": i32, "KEEP": KEEP, "out": out, "src": [(i * 37 + 11) % 251 for i in range(s.h * s.w)], "col": [(i * 5 + 2) % s.w for i in range(s.w)]}
        for _ in range(frames): exec("\n".join(run), env)
        return src, "".join(out)

def one(seed):
    """Returns (seed, error or None, loops joined, arrays made smaller)."""
    src, want = Gen(seed).program()
    with tempfile.TemporaryDirectory() as d:
        def go(f, *extra):
            exe = f"{d}/x{len(os.listdir(d))}"; c = subprocess.run([OPT, "build", f, "-o", exe, *extra], capture_output=True, text=True, timeout=60)
            if c.returncode: return "compiler: " + c.stderr[:900]
            try: p = subprocess.run((["node", f"{ROOT}/../web/run.mjs"] if "--target=wasm32" in extra else []) + [exe], capture_output=True, text=True, timeout=20)
            except subprocess.TimeoutExpired: return "does not end"
            return None if (p.returncode, p.stdout) == (0, want) else f"rc={p.returncode} {p.stderr[:200]}\n wanted {want[:300]}\n got    {p.stdout[:300]}"
        f = f"{d}/f.opt"; open(f, "w").write(src)
        plan = subprocess.run([OPT, "fuse", f, "--json"], capture_output=True, text=True, timeout=60)
        if plan.returncode: return seed, "fuse: " + plan.stdout[:600] + plan.stderr[:600], 0, 0
        plan = json.loads(plan.stdout); g = f"{d}/g.opt"; open(g, "w").write(plan["program"])
        for how, file, extra in [("--no-fuse", f, ["--no-fuse"]), ("as usual", f, []), ("as printed by `optimal fuse`", g, ["--no-fuse", "--all-branches"]), *([("wasm32", f, ["--target=wasm32"])] if WASM and seed % 4 == 0 else [])]:
            e = go(file, *extra)
            if e: return seed, f"{how}: {e}", 0, 0
        notes = [n for l in plan["loops"] if l["joined"] for n in l["notes"]]
        return seed, None, sum(n.startswith("joined") for n in notes), sum(" instead of " in n for n in notes)
if __name__ == "__main__":
    from multiprocessing import Pool
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 1000; first = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    with Pool(os.cpu_count()) as pool: res = pool.map(one, range(first, first + n), chunksize=8)
    bad = [r for r in res if r[1]]
    for r in bad[:5]: print(f"--- seed {r[0]}: {r[1]}")
    print(f"{n} programs, {sum(r[2] > 0 for r in res)} with joined loops, {sum(r[3] > 0 for r in res)} with smaller arrays, {len(bad)} mismatches"); sys.exit(bool(bad))

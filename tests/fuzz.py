#!/usr/bin/env python3
"""Differential fuzzer: random Optimal programs against an independent evaluator in Python.

The generator builds a random program and, separately, computes what it must print using exact
Python integers and the rules in SPEC.md. The compiled program must print the same, or trap
exactly when the specification says so, on x86-64 and as WebAssembly. Usage: fuzz.py [count] [first-seed]
"""
import math, os, random, struct, subprocess, sys, tempfile
ROOT = os.path.dirname(os.path.abspath(__file__))
OPT = os.environ.get("OPTIMAL") or os.path.join(ROOT, "../compiler/target/release/optimal")
# Every program is also built for WebAssembly and run in Node. WASM=0 leaves that out, for a compiler without it.
WASM = os.environ.get("WASM") != "0"
NODE = ["node", os.path.join(ROOT, "../web/run.mjs")]
T = {f"{s}{b}": ((-(1 << b - 1), (1 << b - 1) - 1) if s == "i" else (0, (1 << b) - 1)) for s in "iu" for b in (8, 16, 32, 64)}

class Trap(Exception): pass
class Brk(Exception): pass
class Cont(Exception): pass
class Hang(Exception): pass
def wrap(v, t):
    b = int(t[1:]); v &= (1 << b) - 1
    return v - (1 << b) if t[0] == "i" and v >> (b - 1) else v
def fit(v, t):
    if not T[t][0] <= v <= T[t][1]: raise Trap()
    return v
def rnd(x, t):
    """Round a double to type t. For + - * / of two f32 values this is exactly f32 arithmetic."""
    if t == "f64": return x
    try: return struct.unpack("f", struct.pack("f", x))[0]
    except OverflowError: return math.copysign(math.inf, x)
def fop(o, x, y, t):
    if o == "/" and y == 0: r = math.nan if x == 0 or x != x else math.copysign(math.inf, x) * math.copysign(1.0, y)
    elif o == "min": return x if x < y else y      # NaN or two zeros: the second operand
    elif o == "max": return x if x > y else y
    else: r = {"+": lambda: x + y, "-": lambda: x - y, "*": lambda: x * y, "/": lambda: x / y}[o]()
    return rnd(r, t)
def fbits(x): return "nan" if x != x else str(struct.unpack("Q", struct.pack("d", x))[0])

class Gen:
    def __init__(s, seed):
        s.r = random.Random(seed); s.n = 0; s.vars = {}; s.mut = set(); s.arr = {}; s.loop = 0; s.flags = {}
        s.base = []; s.floats = {}; s.fns = []; s.nest = 0
    def name(s): s.n += 1; return f"v{s.n}"
    def lit(s, t):
        lo, hi = T[t]; r = s.r
        c = r.choice([0, 1, 2, 3, 7, 10, 100, hi, hi - 1, lo, lo + 1, r.randint(lo, hi), r.randint(max(lo, -50), min(hi, 50))])
        c = max(lo, min(hi, c)); return (f"{t}({c})", lambda e, c=c: c)
    def expr(s, t, d):
        r = s.r
        if d == 0 or r.random() < .15:
            vs = [v for v, u in s.vars.items() if u == t]
            if vs and r.random() < .75: v = r.choice(vs); return (v, lambda e, v=v: e[v])
            return s.lit(t)
        k = r.random()
        if k < .62:
            op = r.choice(["+", "-", "*"] * (r.random() < .15) + ["/", "%"] * (r.random() < .3) + ["+%", "-%", "*%", "&", "|", "^", "<<", ">>"])
            a, fa = s.expr(t, d - 1)
            if op in ("<<", ">>"): c = r.randrange(int(t[1:])); b, fb = (f"{t}({c})", lambda e, c=c: c) if r.random() < .6 else (lambda x: (f"({x[0]} & {t}({min(int(t[1:]) - 1, T[t][1])}))", lambda e: x[1](e) & (int(t[1:]) - 1)))(s.expr(t, d - 1))
            else: b, fb = s.expr(t, d - 1)
            def f(e):
                x, y = fa(e), fb(e)
                if op == "+": return fit(x + y, t)
                if op == "-": return fit(x - y, t)
                if op == "*": return fit(x * y, t)
                if op == "+%": return wrap(x + y, t)
                if op == "-%": return wrap(x - y, t)
                if op == "*%": return wrap(x * y, t)
                if op in "/%":
                    if y == 0 or (x == T[t][0] and y == -1 and t[0] == "i"): raise Trap()
                    q = abs(x) // abs(y) * (1 if (x < 0) == (y < 0) else -1)
                    return q if op == "/" else x - q * y
                if op == "<<": return wrap(x << y, t)
                if op == ">>": return x >> y
                return {"&": x & y, "|": x | y, "^": x ^ y}[op]
            return (f"({a} {op} {b})", f)
        if k < .72:
            u = r.choice(list(T)); a, fa = s.expr(u, d - 1)
            return (f"{t}%({a})", lambda e: wrap(fa(e), t)) if r.random() < .95 else (f"{t}({a})", lambda e: fit(fa(e), t))
        if k < .82:
            a, fa = s.expr(t, d - 1); b, fb = s.expr(t, d - 1); m = r.choice(["min", "max"])
            return (f"{m}({a}, {b})", lambda e: (min if m == "min" else max)(fa(e), fb(e)))
        if k < .92:
            c, fc = s.cond(d - 1); a, fa = s.expr(t, d - 1); b, fb = s.expr(t, d - 1)
            def f(e): c, x, y = fc(e), fa(e), fb(e); return x if c else y
            return (f"select({c}, {a}, {b})", f)
        As = [(n, u, k) for n, (u, k) in s.arr.items() if u == t]
        if As:
            n, _, L = r.choice(As); i, fi = s.idx(L)
            return (f"{n}[{i}]", lambda e: e[n][fi(e)])
        return s.lit(t)
    def idx(s, L):
        a, fa = s.expr("i64", 1)
        if s.r.random() < .97: return (f"({a} & {L - 1})", lambda e: fa(e) & (L - 1))
        def f(e):
            v = fa(e)
            if not 0 <= v < L: raise Trap()
            return v
        return (a, f)
    def cond(s, d):
        r = s.r
        if d > 0 and r.random() < .3:
            a, fa = s.cond(d - 1); b, fb = s.cond(d - 1); o = r.choice(["&&", "||"])
            return (f"({a} {o} {b})", (lambda e: fa(e) and fb(e)) if o == "&&" else (lambda e: fa(e) or fb(e)))
        if d > 0 and r.random() < .1: a, fa = s.cond(d - 1); return (f"!({a})", lambda e: not fa(e))
        if s.flags and r.random() < .15: v = r.choice(sorted(s.flags)); return v, lambda e: e[v]
        t = r.choice(list(T)); a, fa = s.expr(t, d); b, fb = s.expr(t, d); o = r.choice(["<", "<=", ">", ">=", "==", "!="])
        import operator as O
        g = {"<": O.lt, "<=": O.le, ">": O.gt, ">=": O.ge, "==": O.eq, "!=": O.ne}[o]
        return (f"({a} {o} {b})", lambda e: g(fa(e), fb(e)))
    def block(s, n, d, ind):
        keep, flags = dict(s.vars), dict(s.flags); src, fs = [], []
        for _ in range(n): a, f = s.stmt(d, ind); src.append(a); fs.append(f)
        s.vars, s.flags = keep, flags
        def run(e):
            for f in fs: f(e)
        return "\n".join(src), run
    def cursor(s, ind):
        """A position moved by branches, `select`, `min`, loops that stop early and kept conditions, then
        used as an index without a mask. Whether it is inside the array needs what every branch left."""
        r = s.r; p = "    " * ind; v, ok, z = s.name(), s.name(), s.name(); A = r.choice(sorted(s.arr)); t, L = s.arr[A]
        import operator as O
        ops = {"<": O.lt, "<=": O.le, ">": O.gt, ">=": O.ge, "==": O.eq, "!=": O.ne}
        near = lambda: r.choice([0, 0, 1, 2, L - 2, L - 1, L - 1, L, -1, r.randrange(L)])
        def test():
            if r.random() < .3: return s.cond(1)
            o, c = r.choice(list(ops)), near(); return f"{v} {o} {c}", lambda e: ops[o](e[v], c)
        def value():
            k, c = r.random(), near(); d = r.choice([1, 1, 2, -1, -1, -2])
            if k < .6: return f"{v} + {d}" if d > 0 else f"{v} - {-d}", lambda e: e[v] + d
            if k < .75: return f"min({v}, {c})", lambda e: min(e[v], c)
            if k < .9: return f"max({v}, {c})", lambda e: max(e[v], c)
            return f"{c}", lambda e: c
        def inside():
            lo, hi = r.choice([0, 0, 0, 1, -1]), r.choice([L, L, L, L - 1, L + 1])
            if r.random() < .8: return f"{lo} <= {v} && {v} < {hi}", lambda e: lo <= e[v] < hi
            return f"!({v} < {lo} || {v} >= {hi})", lambda e: lo <= e[v] < hi
        at = r.randrange(L); start = r.random() < .5; lines, fs = [f"{p}var {v}: i64 = {at};", f"{p}var {ok}: bool = {str(start).lower()};"], []
        for _ in range(r.randint(2, 5)):
            k = r.random(); (c, fc), (a, fa), (b, fb) = test(), value(), value()
            if k < .35:
                lines.append(f"{p}if {c} {{ {v} = {a}; }}"); fs.append(lambda e, fc=fc, fa=fa: e.__setitem__(v, fa(e)) if fc(e) else None)
            elif k < .55:
                lines.append(f"{p}if {c} {{ {v} = {a}; }} else {{ {v} = {b}; }}"); fs.append(lambda e, fc=fc, fa=fa, fb=fb: e.__setitem__(v, fa(e) if fc(e) else fb(e)))
            elif k < .65:
                lines.append(f"{p}{v} = select({c}, {a}, {b});"); fs.append(lambda e, fc=fc, fa=fa, fb=fb: e.__setitem__(v, fa(e) if fc(e) else fb(e)))
            elif k < .85:
                # The loop may end at its bound, by `break`, or have no turns.
                lo, hi = r.randint(-2, 3), r.randint(-2, 6); i = s.name(); first = r.random() < .5; w = f"if {c} {{ break; }}"; u = f"{v} = {a};"
                if r.random() < .5: lines.append(f"{p}for {i} in {lo}..{hi} {{ {w if first else u} {u if first else w} }}")
                else: lines.append(f"{p}var {i}: i64 = {lo};\n{p}while {i} < {hi} invariant {i} >= {lo} {{ {i} = {i} + 1; {w if first else u} {u if first else w} }}")
                def g(e, lo=lo, hi=hi, first=first, fc=fc, fa=fa):
                    for _ in range(lo, hi):
                        if first and fc(e): break
                        e[v] = fa(e)
                        if not first and fc(e): break
                fs.append(g)
            else:
                c, fc = inside(); lines.append(f"{p}{ok} = {c};"); fs.append(lambda e, fc=fc: e.__setitem__(ok, fc(e)))
        x, fx = s.expr(t, 1); k = r.random(); how = f"{A}[{v}] = {x};"
        def use(e):
            if not 0 <= e[v] < L: raise Trap()
            e[A][e[v]] = fx(e)
        c, fc = (ok, lambda e: e[ok]) if k < .3 else inside() if k < .6 else (None, None)
        lines.append(f"{p}if {c} {{ {how} }}" if c else p + how); lines.append(f"{p}print_i64({v}); newline();")
        def run(e):
            e[v], e[ok] = at, start
            for f in fs: f(e)
            if not fc or fc(e): use(e)
            e["out"].append(str(e[v]))
        return "\n".join(lines), run
    def stmt(s, d, ind):
        r = s.r; p = "    " * ind; k = r.random()
        if r.random() < .05:
            # A bool that keeps what a condition said.
            old = [v for v in s.flags if s.flags[v]]; c, f = s.cond(1); n = r.choice(old) if old and r.random() < .6 else s.name(); new = n not in s.flags; w = r.choice(["let", "var", "var"])
            if new: s.flags[n] = w == "var"
            def g(e): e[n] = f(e)
            return f"{p}{w + ' ' if new else ''}{n}{': bool' if new else ''} = {c};", g
        if s.arr and r.random() < .06: return s.cursor(ind)
        if k < .3 or not s.mut:
            t = r.choice(list(T)); a, f = s.expr(t, 3); n = s.name(); s.vars[n] = t; w = "let"
            if r.random() < .7: w = "var"; s.mut.add(n)
            def g(e): e[n] = f(e)
            return f"{p}{w} {n}: {t} = {a};", g
        live = [v for v in s.vars if v in s.mut]
        if k < .62 and live:
            n = r.choice(live); a, f = s.expr(s.vars[n], 3)
            def g(e): e[n] = f(e)
            return f"{p}{n} = {a};", g
        if k < .74 and s.arr:
            n = r.choice(list(s.arr)); t, L = s.arr[n]; i, fi = s.idx(L); a, f = s.expr(t, 2)
            def g(e): j = fi(e); e[n][j] = f(e)
            return f"{p}{n}[{i}] = {a};", g
        if s.arr and k < .82:
            q = r.random()
            if r.random() < .15: return s.narrow(ind)
            if r.random() < .15: return s.recur(ind)
            if r.random() < .2: return s.total(ind)
            if r.random() < .2: return s.branchy(ind)
            if r.random() < .2: return s.late(ind) if r.random() < .5 else s.mixer(ind)
            if r.random() < .2: return s.chain(ind)
            if q < .12: return s.fixed(ind)
            if q < .16: return s.waits(ind)
            if q < .2: return s.link(ind)
            if q < .3: return s.vloop(ind)
            if q < .65: return s.counted(ind)
            if q < .78: return s.floop(ind)
            if q < .9 and s.nest < 2 and d > 0: return s.region(d, ind)
            return s.call(ind)
        if d > 0 and k < .88:
            c, fc = s.cond(2); a, fa = s.block(r.randint(1, 3), d - 1, ind + 1); b, fb = s.block(r.randint(0, 3), d - 1, ind + 1)
            live = [v for v in s.vars if v in s.mut]
            if live and r.random() < .3:
                # Both branches end by giving a variable the same value.
                x = r.choice(live); y, fy = s.expr(s.vars[x], 0); a += f"\n{p}    {x} = {y};"; b += f"\n{p}    {x} = {y};"
                def both(e):
                    (fa if fc(e) else fb)(e); e[x] = fy(e)
                return f"{p}if {c} {{\n{a}\n{p}}} else {{\n{b}\n{p}}}", both
            return f"{p}if {c} {{\n{a}\n{p}}} else {{\n{b}\n{p}}}", lambda e: fa(e) if fc(e) else fb(e)
        if d > 0 and k < .96:
            n = s.name(); lo, hi = r.randint(-3, 3), r.randint(-3, 12); t = "i64"; s.loop += 1
            if r.random() < .4:
                # Counters of every type, up to the last value the type has.
                t = r.choice(list(T)); a, b = T[t]; lo = r.choice([a, 0, b - 6, max(a, -4)]); hi = max(a, min(b, lo + r.randint(-3, 12)))
            s.vars[n] = t
            a, fa = s.block(r.randint(1, 4), d - 1, ind + 1); s.loop -= 1; del s.vars[n]
            def g(e):
                for i in range(lo, hi):
                    e[n] = i
                    try: fa(e)
                    except Cont: continue
                    except Brk: break
            return f"{p}for {n} in {t}({lo})..{t}({hi}) {{\n{a}\n{p}}}", g
        if s.loop:
            c, fc = s.cond(1); w = r.choice(["break", "continue"])
            def g(e):
                if fc(e): raise Brk() if w == "break" else Cont()
            return f"{p}if {c} {{ {w}; }}", g
        t = r.choice(list(T)); a, f = s.expr(t, 2); q = "print_u64(u64" if t[0] == "u" else "print_i64(i64"
        return f"{p}{q}({a})); newline();", lambda e: e["out"].append(str(f(e)))
    def lane(s, t, v, d):
        """Element-wise expression over arrays at position v (vectorisable shapes)."""
        r = s.r; As = [n for n, (u, _) in s.arr.items() if u == t]
        if d == 0 or r.random() < .1:
            if As and r.random() < .8:
                n = r.choice(As); c = r.choice([0, 0, 0, 1, 2, -1]); return (f"{n}[{v} + {c}]" if c >= 0 else f"{n}[{v} - 1]", lambda e: e[n][e[v] + c])
            return s.lit(t)
        k = r.random()
        if k < .2:
            u = r.choice([x for x in ("u8", "i32", "u32") if x != t] or ["i64"]); a, f = s.lane(u, v, d - 1); return f"{t}%({a})", lambda e: wrap(f(e), t)
        a, fa = s.lane(t, v, d - 1)
        if k < .35: c = r.randrange(int(t[1:])); L = r.random() < .5; return f"({a} {'<<' if L else '>>'} {t}({c}))", lambda e: wrap(fa(e) << c, t) if L else fa(e) >> c
        if k < .45:
            m = s.mixed(t, v, d, a, fa)
            if m: return m
        b, fb = s.lane(t, v, d - 1)
        if k < .5: m = r.choice(["min", "max"]); return f"{m}({a}, {b})", lambda e: (min if m == "min" else max)(fa(e), fb(e))
        if k < .6:
            import operator as O
            o, g = r.choice([("<", O.lt), ("<=", O.le), (">", O.gt), (">=", O.ge), ("==", O.eq), ("!=", O.ne)]); x, fx = s.lane(t, v, d - 1)
            def h(e): p, q, w = fa(e), fb(e), fx(e); return w if g(p, q) else p
            return f"select({a} {o} {b}, {x}, {a})", h
        o = r.choice(["+%", "-%", "*%", "&", "|", "^"])
        def f(e):
            x, y = fa(e), fb(e); return wrap({"+%": x + y, "-%": x - y, "*%": x * y, "&": x & y, "|": x | y, "^": x ^ y}[o], t)
        return f"({a} {o} {b})", f
    def mixed(s, t, v, d, a, fa):
        """Two element types compared after widening, against another array or a wide number."""
        import operator as O
        r = s.r; of = lambda ts: [n for n, (u, _) in s.arr.items() if u in ts]
        left = of(("i32", "u8", "i8")) or of(("i64", "u32", "i16", "u16"))
        if not left: return None
        q = r.choice(left); x, fx = s.lane(t, v, d - 1)
        o, g = r.choice([("<", O.lt), ("<=", O.le), (">", O.gt), (">=", O.ge), ("==", O.eq), ("!=", O.ne)])
        right = of(("u32",) if r.random() < .7 else ("i32", "u8", "i8", "u16", "i64"))
        if right and r.random() < .6: n = r.choice(right); z, fz = f"i64({n}[{v}])", lambda e: e[n][e[v]]
        else: c = r.choice([5, -5, 1 << 31, (1 << 31) - 1, 1 << 32, 1 << 40, -(1 << 31), -(1 << 33), (1 << 32) + 5]); z, fz = f"i64({c})", lambda e: c
        return f"select(i64({q}[{v}]) {o} {z}, {x}, {a})", lambda e: fx(e) if g(e[q][e[v]], fz(e)) else fa(e)
    def far(s):
        """An index no loop changes: often valid, sometimes far outside every array."""
        a, f = s.knob(); c = s.r.choice([1, 1, 1000003, 1 << 33]); return f"{a} * {c}", lambda e: f(e) * c
    def fixed(s, ind):
        """Reads at an index the loop does not change, behind a guard, beside stores and calls."""
        r = s.r; p = "    " * ind; k, v, x = s.name(), s.name(), s.name(); K, fk = s.far(); lo, hi = s.bounds()
        n = r.choice(list(s.arr)); t = s.arr[n][0]; m = r.choice([n, r.choice(list(s.arr))]); a, f = s.lane(s.arr[m][0], v, 1)
        steps = [(f"if {k} < 64 {{ {x} = {x} +% {n}[{k}]; }}", lambda e: e.__setitem__(x, wrap(e[x] + e[n][e[k]], t)) if e[k] < 64 else None)]
        if r.random() < .3: steps[0] = (f"{x} = {x} +% {n}[{k} & 63];", lambda e: e.__setitem__(x, wrap(e[x] + e[n][e[k] & 63], t)))
        if r.random() < .6: steps.append((f"{m}[{v}] = {a};", lambda e: e[m].__setitem__(e[v], f(e))))
        if r.random() < .4: steps.append(s.recursive())
        if r.random() < .5: steps.append(steps[0])
        r.shuffle(steps); q = "print_u64(u64" if t[0] == "u" else "print_i64(i64"
        def g(e):
            e[k] = fk(e); e[x] = 0
            for i in range(lo[1](e), hi[1](e)):
                e[v] = i
                for _, h in steps: h(e)
            e["out"].append(str(e[x]))
        body = "\n".join(f"{p}    {a}" for a, _ in steps)
        return f"{p}let {k}: i64 = {K};\n{p}var {x}: {t} = 0;\n{p}for {v} in {lo[0]}..{hi[0]} {{\n{body}\n{p}}}\n{p}{q}({x})); newline();", g
    def late(s, ind):
        """Reads elements, may change their arrays, and only then uses what it read, once each:
        the shape in which an instruction could read memory by itself, too late."""
        import operator as O
        r = s.r; p = "    " * ind; t = r.choice([u for u, _ in s.arr.values() if u in ("u32", "i64", "u64")] or ["u32"]) if r.random() < .7 else r.choice(list(T)); As = [n for n, (u, _) in s.arr.items() if u == t] or s.base
        t = s.arr[As[0]][0]; As = [n for n in As if s.arr[n][0] == t]; W = r.choice([t, t, "i64" if t[0] == "i" else "u64"])
        src, fs, xs, at = [], [], [], []
        for _ in range(r.randint(1, 3)):
            n = r.choice(As); x = s.name(); i, fi = s.idx(64) if r.random() < .5 else s.knob(); xs.append(x); at.append((n, i, fi))
            src.append(f"{p}let {x}: {t} = {n}[{i}];"); fs.append(lambda e, n=n, x=x, fi=fi: e.__setitem__(x, e[n][fi(e)]))
        for _ in range(r.choice([0, 1, 1, 2])):
            if r.random() < .2: a, f = s.recursive(); src.append(p + a); fs.append(f); continue
            n = r.choice(As + list(s.arr)); i, fi = s.knob()
            if r.random() < .5: n, i, fi = r.choice(at)  # exactly what was read
            a, f = s.expr(s.arr[n][0], 1)
            src.append(f"{p}{n}[{i}] = {a};"); fs.append(lambda e, n=n, fi=fi, f=f: e[n].__setitem__(fi(e), f(e)))
        text, val = s.expr(W, 1)
        for x in xs:
            o = r.choice(["+%", "+%", "-%", "-%", "*%", "&", "|", "^"]); up = f"{W}({x})" if W != t else x; back = r.random() < .5
            def g(e, v=val, o=o, x=x, back=back):
                a, b = v(e), e[x]; a, b = (a, b) if back else (b, a)
                return wrap({"+%": a + b, "-%": a - b, "*%": a * b, "&": a & b, "|": a | b, "^": a ^ b}[o], W)
            text, val = (f"({text} {o} {up})" if back else f"({up} {o} {text})"), g
        if r.random() < .5:
            # The last element read decides a branch instead.
            n = r.choice(As); i, fi = s.knob(); o, c = r.choice([("<", O.lt), ("<=", O.le), (">", O.gt), (">=", O.ge), ("==", O.eq), ("!=", O.ne)]); x = s.name()
            y, fy = s.lit(t) if r.random() < .5 else (lambda a: (a[0], a[1]))(s.expr(t, 1)); src.append(f"{p}let {x}: {t} = {n}[{i}];"); fs.append(lambda e, n=n, x=x, fi=fi: e.__setitem__(x, e[n][fi(e)]))
            a, b, swap = x, y, r.random() < .5
            if t not in ("i64", "u64") and r.random() < .3:
                # Against a number that the element type may not have.
                z = r.choice([-1, 128, 255, 256, 300, -129, -300, 1 << 16, (1 << 31) - 1, 1 << 31, -(1 << 31) - 1, (1 << 32) - 1, 1 << 32, (1 << 32) + 5]); a, b, fy = f"i64({x})", f"i64({z})", lambda e, z=z: z
            k = f"{b} {o} {a}" if swap else f"{a} {o} {b}"; z, fz = s.expr(W, 1); inner = (text, val); m = s.name()
            src.append(f"{p}var {m}: {W} = {z};\n{p}if {k} {{ {m} = {text}; }}")
            def h(e): u, w = e[x], fy(e); e[m] = fz(e); e[m] = inner[1](e) if (c(w, u) if swap else c(u, w)) else e[m]
            fs.append(h); text, val = m, lambda e: e[m]
        q = "print_u64(u64" if W[0] == "u" else "print_i64(i64"
        def g(e):
            for f in fs: f(e)
            e["out"].append(str(val(e)))
        return "\n".join(src) + f"\n{p}{q}({text})); newline();", g
    def mixer(s, ind):
        """A loop that carries a few values and mixes them with long chains, `not` and shared
        factors, as hash functions do."""
        r = s.r; p = "    " * ind; t = r.choice(["u32", "u32", "u64", "i32", "i64", "u8"]); b = int(t[1:]); vs = [s.name() for _ in range(r.randint(2, 7))]; i = s.name(); n = r.randint(1, 9)
        init = [s.lit(t) for _ in vs]; ones = f"{t}({T[t][1]})" if t[0] == "u" else f"{t}(-1)"; As = [a for a, (u, _) in s.arr.items() if u == t]
        def leaf():
            k = r.random()
            if As and k < .25: a = r.choice(As); return f"{a}[{i}]", lambda e: e[a][e[i]]
            if k < .35: return s.lit(t)
            v = r.choice(vs)
            if k < .55 and b >= 32: c = r.randrange(1, b); return f"(({v} >> {c}) | ({v} << {b - c}))" if t[0] == "u" else f"({v} >> {c})", lambda e: (e[v] >> c | e[v] << b - c) & T[t][1] if t[0] == "u" else e[v] >> c
            return v, lambda e: e[v]
        def bitmix():
            (x, fx), (y, fy), (z, fz) = leaf(), leaf(), leaf(); k = r.randrange(4)
            if k == 0: return f"(({x} & {y}) ^ (({x} ^ {ones}) & {z}))", lambda e: wrap((fx(e) & fy(e)) ^ (~fx(e) & fz(e)), t)
            if k == 1: return f"(({x} & {y}) ^ ({z} & {x}))", lambda e: wrap((fx(e) & fy(e)) ^ (fz(e) & fx(e)), t)
            if k == 2: return f"(({x} & {y}) | ({x} & {z}))", lambda e: wrap((fx(e) & fy(e)) | (fx(e) & fz(e)), t)
            return f"({z} & ({ones} ^ {x}))", lambda e: wrap(fz(e) & ~fx(e), t)
        def chain():
            o = r.choice(["+%", "+%", "^", "*%", "&", "|", "-%"]); xs = [bitmix() if r.random() < .3 else leaf() for _ in range(r.randint(2, 7))]; text = xs[0][0]
            turn = [r.random() < .2 for _ in xs]
            for x, w in zip(xs[1:], turn[1:]): text = f"({x[0]} {o} {text})" if w else f"({text} {o} {x[0]})"
            def g(e):
                a = xs[0][1](e)
                for (_, f), w in zip(xs[1:], turn[1:]): c = f(e); a = wrap({"-%": c - a if w else a - c, "+%": a + c, "^": a ^ c, "*%": a * c, "&": a & c, "|": a | c}[o], t)
                return a
            return text, g
        steps = []
        for _ in range(r.randint(1, 4)): steps.append((r.choice(vs), chain() if r.random() < .6 else leaf()))
        if As and r.random() < .4: a = r.choice(As); steps.insert(r.randrange(len(steps) + 1), ((a, i), chain()))
        name = lambda x: f"{x[0]}[{x[1]}]" if isinstance(x, tuple) else x
        q = "print_u64(u64" if t[0] == "u" else "print_i64(i64"; body = "".join(f"{p}    {name(x)} = {a};\n" for x, (a, _) in steps)
        text = "".join(f"{p}var {v}: {t} = {a};\n" for v, (a, _) in zip(vs, init)) + f"{p}for {i} in 0..{n} {{\n{body}{p}}}\n" + "\n".join(f"{p}{q}({v})); newline();" for v in vs)
        def g(e):
            for v, (_, f) in zip(vs, init): e[v] = f(e)
            for j in range(n):
                e[i] = j
                for x, (_, f) in steps:
                    y = f(e)
                    if isinstance(x, tuple): e[x[0]][j] = y
                    else: e[x] = y
            e["out"].extend(str(e[v]) for v in vs)
        return text, g
    def recursive(s):
        """A call the compiler cannot inline, which changes an array."""
        r = s.r; n = r.choice(s.base); t = s.arr[n][0]; d = r.randint(0, 3); name = f"rec_{n}"
        if not any(x[0] == name for x in s.defs): s.defs.append((name, f"fn {name}(d: i64{{0..4}}, a: &mut [{t}; 64]) {{\n    if d > 0 {{ {name}(d - 1, &mut a); }}\n    a[d] = a[d] +% 3;\n}}\n", []))
        def g(e):
            for i in range(d + 1): e[n][i] = wrap(e[n][i] + 3, t)
        return f"{name}({d}, &mut {n});", g
    def link(s, ind):
        """Stores into an array of valid indices, then uses an element as an index with no check."""
        r = s.r; p = "    " * ind; i, fi = s.expr("i64", 1); a, f = s.expr("i64", 2); j, fj = s.expr("i64", 1); n = r.choice(list(s.arr)); t = s.arr[n][0]
        q = "print_u64(u64" if t[0] == "u" else "print_i64(i64"
        def g(e): x = fi(e) & 63; e["knob"][x] = f(e) & 63; e["out"].append(str(e[n][e["knob"][fj(e) & 63]]))
        return f"{p}knob[{i} & 63] = {a} & 63;\n{p}{q}({n}[knob[{j} & 63]])); newline();", g
    def waits(s, ind):
        """A loop that ends only when the read behind it is valid; otherwise the program hangs."""
        r = s.r; p = "    " * ind; k, j, w, x = s.name(), s.name(), s.name(), s.name(); K, fk = s.far(); n = r.choice(list(s.arr)); t = s.arr[n][0]
        c = f" % {r.choice([4, 5, 8])}" if r.random() < .8 else ""; m = int(c[3:]) if c else 0
        q = "print_u64(u64" if t[0] == "u" else "print_i64(i64"
        def g(e):
            e[k] = fk(e) % m if m else fk(e)
            if e[k] >= 4: raise Hang()
            e["out"].append(str(e[n][e[k]]))
        return (f"{p}let {k}: i64 = {K}{c};\n{p}var {x}: {t} = 0;\n{p}for {j} in 0..2 {{\n{p}    var {w}: i64{{0..5}} = 0;\n"
                f"{p}    while {w} <= {k} {{ if {w} < 4 {{ {w} = {w} + 1; }} }}\n{p}    {x} = {n}[{k}];\n{p}}}\n{p}{q}({x})); newline();"), g
    def vloop(s, ind):
        r = s.r; p = "    " * ind; v = s.name(); n = r.choice(list(s.arr)); t, L = s.arr[n]; lo, hi = r.randint(1, 9), r.randint(5, L - 2); a, f = s.lane(t, v, r.randint(0, 3))
        def g(e):
            for i in range(lo, hi): e[v] = i; e[n][i] = f(e)
        c = r.choice(["i64", "i64", *T])
        return f"{p}for {v} in {c}({lo})..{c}({hi}) {{ {n}[{v}] = {a}; }}", g
    def knob(s):
        """A number the program only knows at run time, in 0..64."""
        j = s.r.randrange(64); return f"knob[{j}]", lambda e, j=j: e["knob"][j]
    def bounds(s):
        """First index in 1..9 and limit in 0..62, so the limit may be at or below the start."""
        r = s.r; out = []
        for lo, mod, lit in ((1, 8, r.randint(1, 8)), (0, 62, r.choice([0, 1, 5, 16, 33, 40, 48, 61, r.randint(0, 61)]))):
            if r.random() < .5: out.append((str(lit), lambda e, c=lit: c))
            else: a, f = s.knob(); out.append((f"{lo} + {a} % {mod}", lambda e, f=f, lo=lo, mod=mod: lo + f(e) % mod))
        return out
    def body(s, v, ind, arrays):
        """Loop body at position v: element stores, and maybe a value that outlives the loop."""
        r = s.r; p = "    " * ind; src, fs, live = [], [], None
        for _ in range(r.choice([1, 1, 1, 2, 3])):
            n = r.choice(arrays); t = s.arr[n][0]; a, f = s.lane(t, v, r.randint(0, 3))
            src.append(f"{p}{n}[{v}] = {a};")
            fs.append(lambda e, n=n, f=f: e[n].__setitem__(e[v], f(e)))
        if r.random() < .4:
            n = r.choice(arrays); t = s.arr[n][0]; x = s.name(); live = (x, t)
            c = r.choice([0, 0, 1]); src.insert(r.randrange(len(src) + 1), f"{p}{x} = {n}[{v} + {c}];")
            at = next(i for i, l in enumerate(src) if l.startswith(f"{p}{x} ="))
            fs.insert(at, lambda e, x=x, n=n, c=c: e.__setitem__(x, e[n][e[v] + c]))
        def run(e):
            for f in fs: f(e)
        return "\n".join(src), run, live
    def cloop(s, ind, lo, hi, arrays):
        """A counted loop as `for`, top-tested `while` or bottom-tested `while true`."""
        r = s.r; p = "    " * ind; v = s.name(); shape = r.choice(["for", "while", "bottom"])
        body, run, live = s.body(v, ind + 1, arrays)
        head, tail, out = "", "", []
        if live: head += f"{p}var {live[0]}: {live[1]} = {live[1]}(1);\n"; out.append(live)
        if shape != "for" and r.random() < .5: out.append((v, "i64"))
        for x, t in out:
            q = "print_u64(u64" if t[0] == "u" else "print_i64(i64"; tail += f"\n{p}{q}({x})); newline();"
        if shape == "for": text = f"{p}for {v} in {lo[0]}..{hi[0]} {{\n{body}\n{p}}}"
        elif shape == "while": text = f"{p}var {v}: i64 = {lo[0]};\n{p}while {v} < {hi[0]} invariant {v} >= 1 && {v} <= 62 {{\n{body}\n{p}    {v} = {v} + 1;\n{p}}}"
        else: text = f"{p}var {v}: i64 = {lo[0]};\n{p}while true invariant {v} >= 1 && {v} <= 61 {{\n{body}\n{p}    {v} = {v} + 1;\n{p}    if !({v} < {hi[0]}) {{ break; }}\n{p}}}"
        def g(e):
            i, end = lo[1](e), hi[1](e)
            if live: e[live[0]] = 1
            if shape == "bottom" or i < end:
                while True:
                    e[v] = i; run(e); i += 1
                    if not i < end: break
            e[v] = i
            for x, _ in out: e["out"].append(str(e[x]))
        return head + text + tail, g
    def counted(s, ind):
        lo, hi = s.bounds()
        return s.cloop(ind, lo, hi, list(s.arr))
    def fexpr(s, t, v, d):
        r = s.r; same = [n for n, u in s.floats.items() if u == t]
        if d == 0 or r.random() < .2:
            if r.random() < .75:
                n = r.choice(same); c = r.choice([0, 0, 0, 1, -1])
                return f"{n}[{v} {'+' if c >= 0 else '-'} {abs(c)}]", lambda e, n=n, c=c: e[n][e[v] + c]
            c = r.choice([0.0, -0.0, 0.5, 3.0, 0.1, 1000000.0, 16777217.0]); x = rnd(c, t)
            return (f"(-{abs(c)!r})" if math.copysign(1, c) < 0 else repr(c)) if t == "f64" else f"f32({'-' if math.copysign(1, c) < 0 else ''}{abs(c)!r})", lambda e, x=x: x
        a, fa = s.fexpr(t, v, d - 1)
        if r.random() < .08: return f"sqrt({a})", lambda e: rnd(math.sqrt(fa(e)) if fa(e) >= 0 else math.nan, t)
        b, fb = s.fexpr(t, v, d - 1); o = r.choice(["+", "-", "*", "/", "min", "max"])
        text = f"{o}({a}, {b})" if o in ("min", "max") else f"({a} {o} {b})"
        return text, lambda e: fop(o, fa(e), fb(e), t)
    def floop(s, ind):
        r = s.r; p = "    " * ind; v = s.name(); n = r.choice(list(s.floats)); t = s.floats[n]
        lo, hi = s.bounds(); a, f = s.fexpr(t, v, r.randint(1, 3))
        def g(e):
            for i in range(lo[1](e), hi[1](e)): e[v] = i; e[n][i] = f(e)
        return f"{p}for {v} in {lo[0]}..{hi[0]} {{ {n}[{v}] = {a}; }}", g
    def narrow_expr(s, W, v, d, arrays, ks):
        """A sum, product or shift over narrow arrays, computed in type W. Returns the text, the
        function of the position, and the interval of the value, so that exact operators are used
        exactly where the compiler can prove them."""
        r = s.r; lim = T[W]
        def lit(c): return f"{W}({c})", lambda i, c=c: c, (c, c)
        def edge():
            c = r.choice([0, 1, 2, 3, 7, 9, 15, 127, 128, 255, 256, 257, 7282, 32767, 32768, 65535, 65536, -1, -128, -32768, -32769, r.randint(-70000, 70000)])
            return min(max(c, lim[0]), lim[1])
        def leaf():
            if ks and r.random() < .15: return ks[0]
            if r.random() < .2: return lit(edge())
            n, t, data = r.choice(arrays); o = r.choice([0, 0, 0, 1, 2]); at = f"{v} + {o}" if o else v
            if lim[0] <= T[t][0] and T[t][1] <= lim[1]: return f"{W}({n}[{at}])", lambda i, data=data, o=o: data[i + o], T[t]
            return f"{W}%({n}[{at}])", lambda i, data=data, o=o: wrap(data[i + o], W), lim
        def binary(o, x, y):
            (a, fa, ia), (b, fb, ib) = x, y
            if o in ("+", "-", "*"):
                c = [p + q if o == "+" else p - q if o == "-" else p * q for p in ia for q in ib]
                op = {"+": lambda p, q: p + q, "-": lambda p, q: p - q, "*": lambda p, q: p * q}[o]
                if lim[0] <= min(c) and max(c) <= lim[1] and r.random() < .8:
                    return f"({a} {o} {b})", lambda i: op(fa(i), fb(i)), (min(c), max(c))
                return f"({a} {o}% {b})", lambda i: wrap(op(fa(i), fb(i)), W), lim
            op = {"&": lambda p, q: p & q, "|": lambda p, q: p | q, "^": lambda p, q: p ^ q}[o]
            return f"({a} {o} {b})", lambda i: wrap(op(fa(i), fb(i)), W), (0, min(ia[1], ib[1])) if o == "&" and ia[0] >= 0 and ib[0] >= 0 else lim
        def shift(x, k, left):
            a, fa, (lo, hi) = x
            if left: return f"({a} << {W}({k}))", lambda i: wrap(fa(i) << k, W), lim
            return f"({a} >> {W}({k}))", lambda i: fa(i) >> k, (lo >> k, hi >> k)
        if d == 0: return leaf()
        x = s.narrow_expr(W, v, d - 1, arrays, ks); k = r.random(); bits = int(W[1:])
        if k < .2: return shift(x, r.randrange(bits), r.random() < .3)
        if k < .4:
            # A product followed by a shift near 16: the shape of fixed-point arithmetic.
            m = binary("*", x, lit(edge()) if r.random() < .7 else s.narrow_expr(W, v, d - 1, arrays, ks))
            return shift(m, min(bits - 1, r.choice([8, 14, 15, 16, 16, 16, 17, 20, 24, 31])), False)
        y = s.narrow_expr(W, v, d - 1, arrays, ks)
        if k < .48:
            n = r.choice(["min", "max"]); f = min if n == "min" else max
            return f"{n}({x[0]}, {y[0]})", lambda i: f(x[1](i), y[1](i)), (f(x[2][0], y[2][0]), f(x[2][1], y[2][1]))
        if k < .58:
            import operator as O
            n, g = r.choice([("<", O.lt), ("<=", O.le), (">", O.gt), (">=", O.ge), ("==", O.eq), ("!=", O.ne)])
            z = s.narrow_expr(W, v, d - 1, arrays, ks)
            return (f"select({x[0]} {n} {y[0]}, {z[0]}, {x[0]})", lambda i: z[1](i) if g(x[1](i), y[1](i)) else x[1](i),
                    (min(x[2][0], z[2][0]), max(x[2][1], z[2][1])))
        return binary(r.choice(["+", "+", "+", "-", "*", "&", "|", "^"]), x, y)
    def high_half(s, W, v, arrays, a, f):
        """A product of two 16-bit numbers shifted by 16 or more, sometimes mixed with another
        expression: unsigned, signed, and pairs that fit neither."""
        r = s.r; n, t, data = r.choice(arrays); mix = int(W[1:]) >= 32
        if not mix: W = "i32"
        if W in ("i32", "i64") and t[0] == "u" and r.random() < .7: W = "u32" if W == "i32" else "u64"; mix = False
        bits = int(W[1:])
        same = [x for x in arrays if x[1][0] == t[0]]
        def leaf(n, t, data, o):
            conv = f"{W}(" if T[W][0] <= T[t][0] and T[t][1] <= T[W][1] else f"{W}%("
            return f"{conv}{n}[{v} + {o}])", lambda i: wrap(data[i + o], W)
        x, fx = leaf(n, t, data, 0)
        if r.random() < .5: y, fy = leaf(*r.choice(same if r.random() < .8 else arrays), 1)
        else:
            c = r.choice([3, 255, 7282, 32767, 32768, 65535, 65536] if t[0] == "u" or r.random() < .2 else [-32768, -7282, -1, 3, 32767, 32768])
            c = min(max(c, T[W][0]), T[W][1]); y, fy = f"{W}({c})", lambda i, c=c: c
        sh = min(bits - 1, r.choice([15, 16, 16, 17, 18, 24, 30, 31, 32]))
        text = f"(({x} *% {y}) >> {W}({sh}))"; g = lambda i: wrap(fx(i) * fy(i), W) >> sh
        if mix and r.random() < .4:
            o = r.choice(["+%", "^"]); return f"({text} {o} {a})", lambda i: wrap(g(i) + f(i) if o == "+%" else g(i) ^ f(i), W)
        return text, g
    def narrow(s, ind):
        """Loops over 8- and 16-bit arrays, long enough for two turns of four vectors of any lane."""
        r = s.r; p = "    " * ind; v = s.name(); z = s.name(); h = s.name(); N = 600
        names = [s.name() for _ in range(3)]; types = [r.choice(["u8", "u8", "i8", "u16", "i16"]) for _ in names]
        fills = []
        for t in types:
            mul, add, sh = r.randrange(1, 1 << 30) | 1, r.randrange(1 << 20), r.choice([0, 3, 7, 11])
            fills.append((mul, add, sh, [wrap((z_ * mul + add) >> sh, t) for z_ in range(N)]))
        data = [list(f[3]) for f in fills]
        arrays = [(names[1], types[1], data[1]), (names[2], types[2], data[2])]
        d, dt = names[0], types[0]; W = r.choice(["i16", "u16", "i32", "i32", "u32", "i64"])
        ks, j, now = [], 0, [0]  # `now`: the element of `knob` when the loop runs; `link` may have changed it
        if r.random() < .3:
            j = r.randrange(64); ks = [(f"{W}(knob[{j}])", lambda i: now[0], (0, 63))]
        a, f, _ = s.narrow_expr(W, v, r.randint(1, 4), arrays, ks)
        if r.random() < .3: a, f = s.high_half(W, v, arrays, a, f)
        lo, hi = r.randrange(0, 40), r.choice([N - 2, r.randrange(0, N - 2), r.randrange(0, 200), 33, 64, 65, 128, 256, 257])
        acc = "" if r.random() < .8 else f" {names[1]}[{v}] = {types[1]}%({a});"
        q = "print_u64(u64"
        head = "".join(f"{p}    let {n} = alloc [{t}; {N}];\n{p}    for {z} in 0..{N} {{ {n}[{z}] = {t}%(({z} * {m} + {ad}) >> {sh}); }}\n" for n, t, (m, ad, sh, _) in zip(names, types, fills))
        text = (f"{p}region {{\n{head}{p}    for {v} in {lo}..{hi} {{ {d}[{v}] = {dt}%({a});{acc} }}\n"
                f"{p}    var {h}: u64 = 0;\n{p}    for {z} in 0..{N} {{ {h} = {h} *% 1000003 +% u64%({d}[{z}]) +% u64%({names[1]}[{z}]) *% 31; }}\n"
                f"{p}    {q}({h})); newline();\n{p}}}")
        def g(e):
            out, second = list(fills[0][3]), data[1]; second[:] = fills[1][3]; now[0] = e["knob"][j]
            for i in range(lo, hi):
                out[i] = wrap(f(i), dt)
                if acc: second[i] = wrap(f(i), types[1])
            x = 0
            for i in range(N): x = (x * 1000003 + out[i] + second[i] * 31) % (1 << 64)
            e["out"].append(str(x))
        return text, g
    def total(s, ind):
        """Loops that carry sums, products, smallest and largest values and bit combinations, alone or
        several at once, beside stores; some also read a partial result, which fixes the order."""
        r = s.r; p = "    " * ind; v, z, h, limit = (s.name() for _ in range(4)); N = 600; q = p + "        "
        fl = r.random() < .25; kinds = ["f32", "f64"] if fl else list(T); ft = r.choice(kinds); arrays, head, cells = [], "", {}
        for _ in range(3):
            n = s.name(); t = ft if fl else r.choice(kinds if r.random() < .6 else ["u8", "i16", "i32"]); m, a, sh = r.randrange(1, 1 << 30) | 1, r.randrange(1 << 20), r.choice([0, 0, 3, 7, 11])
            if fl: text, data = f"{t}((z * {m % 97 + 1} + {a % 50}) % 41 - 20)", [float((k * (m % 97 + 1) + a % 50) % 41 - 20) for k in range(N)]
            else: text, data = f"{t}%((z * {m} + {a}) >> {sh})", [wrap((k * m + a) >> sh, t) for k in range(N)]
            head += f"{p}    let {n} = alloc [{t}; {N}];\n{p}    for z in 0..{N} {{ {n}[z] = {text}; }}\n"
            # The extremes, next to each other, are where a sum of pairs or a sign goes wrong.
            if not fl and r.random() < .5:
                at, c = r.randrange(0, 500), r.choice(T[t])
                for k in range(at, at + 20): data[k] = c
                head += f"{p}    for z in {at}..{at + 20} {{ {n}[z] = {c}; }}\n"
            arrays.append((n, t, data))
        # Every result is a whole number that even an f32 holds, so all orders give the same one.
        ones = s.name(); signs = [-1.0 if k % 5 == 2 or k % 7 == 3 else 1.0 for k in range(N)]
        if fl: head += f"{p}    let {ones} = alloc [{ft}; {N}];\n{p}    for z in 0..{N} {{ {ones}[z] = {ft}(1.0); if z % 5 == 2 || z % 7 == 3 {{ {ones}[z] = {ft}(-1.0); }} }}\n"
        steps, results = [], []
        def element():
            n, t, data = r.choice(arrays); o = r.choice([0, 0, 0, 1, 2]); return f"{n}[{v} + {o}]", lambda i: data[i + o]
        def reduction():
            x = s.name(); flip = r.random() < .3; two = r.random() < .25
            if fl:
                R = ft; o = r.choice(["+~", "+~", "+~", "*~"]); first = r.choice([0.0, 3.0, -7.0]) if o == "+~" else r.choice([1.0, -3.0])
                def term():
                    if o == "*~": k = r.choice([0, 1, 2]); return f"{ones}[{v} + {k}]", lambda i: signs[i + k]
                    (a, f), (b, g) = element(), element(); k = r.random()
                    return (a, f) if k < .4 else (f"{a} * {b}", lambda i: f(i) * g(i)) if k < .8 else (f"({a} +~ {b})", lambda i: f(i) + g(i))
                do = (lambda a, b: a + b) if o == "+~" else (lambda a, b: a * b); lit = f"{R}({'-' if first < 0 else ''}{abs(first)!r})"
            else:
                R = r.choice(["i32", "i64", "u64", "u32", r.choice(list(T))]); o = r.choice(["+%", "+%", "+%", "+%", "-%", "*%", "&", "|", "^", "min", "max", "max", "min"]); first = r.choice([0, 1, T[R][0], T[R][1], r.randint(*T[R])])
                if o == "-%": flip = False
                def term():
                    W = r.choice([R, R, "i32", "u32", "i64"]); a, f, (lo, hi) = s.narrow_expr(W, v, r.choice([0, 0, 1, 1, 2]), arrays, [])
                    if W == R: return a, f
                    return (f"{R}({a})", f) if T[R][0] <= lo and hi <= T[R][1] else (f"{R}%({a})", lambda i: wrap(f(i), R))
                do = {"+%": lambda a, b: wrap(a + b, R), "-%": lambda a, b: wrap(a - b, R), "*%": lambda a, b: wrap(a * b, R), "&": lambda a, b: a & b, "|": lambda a, b: a | b, "^": lambda a, b: a ^ b, "min": min, "max": max}[o]; lit = f"{R}({first})"
            put = lambda a, b: f"{o}({a}, {b})" if o in ("min", "max") else f"{a} {o} {b}"
            (a, f), (b, g) = term(), term(); text = put(f"({a})", x) if flip else put(x, f"({a})")
            if two: text = put(text, f"({b})")
            def step(i, x=x, f=f, g=g, do=do, two=two):
                cells[x] = do(cells[x], f(i))
                if two: cells[x] = do(cells[x], g(i))
            steps.append((f"{x} = {text};", step)); results.append((x, R, lit, first))
        for _ in range(r.choice([1, 1, 1, 2, 2, 3])): reduction()
        if r.random() < .35:
            # A store beside them, to the element that was read or to an array that nothing reads.
            n, t, data = r.choice(arrays); W = r.choice(["i32", "u32"])
            if fl: k = r.choice([0.5, 1.0, -1.0]); (a, f) = (f"{n}[{v}] * {t}({'-' if k < 0 else ''}{abs(k)!r})", lambda i, data=data, k=k: float(data[i] * k)) if k != 0.5 else (f"{t}(0.5)", lambda i: 0.5)
            else: a, f, _ = s.narrow_expr(W, v, 1, arrays, []); a, f = f"{t}%({a})", lambda i, f=f, t=t: wrap(f(i), t)
            def store(i, data=data, f=f): data[i] = f(i)
            # Halves are exact too, but a product of two would need more digits than the rest allows.
            if not (fl and k == 0.5): steps.insert(r.randrange(len(steps) + 1), (f"{n}[{v}] = {a};", store))
        if r.random() < .12:
            # A partial result is read, so this one cannot be split.
            x, R, *_ = r.choice(results); n, t, data = r.choice(arrays)
            if t == R:
                def peek(i, data=data, x=x): data[i] = cells[x]
                if not fl: steps.insert(r.randrange(len(steps) + 1), (f"{n}[{v}] = {x};", peek))
        j = r.randrange(64); k = r.choice([1, 1, 9, 10]); c = r.randrange(0, 40); lo = r.choice([0, 0, 1, r.randrange(0, 40)]); shape = r.choice(["for", "for", "while", "bottom"]); top = lambda e: (e["knob"][j] * k + c) % 598
        body = "\n".join(q + a for a, _ in steps); setup = "".join(f"{p}    var {x}: {R} = {lit};\n" for x, R, lit, _ in results)
        if shape == "for": loop = f"{p}    for {v} in {lo}..{limit} {{\n{body}\n{p}    }}"
        elif shape == "while": loop = f"{p}    var {v}: i64 = {lo};\n{p}    while {v} < {limit} invariant {v} >= 0 && {v} <= 598 {{\n{body}\n{q}{v} = {v} + 1;\n{p}    }}"
        else: loop = f"{p}    var {v}: i64 = {lo};\n{p}    while true invariant {v} >= 0 && {v} <= 597 {{\n{body}\n{q}{v} = {v} + 1;\n{q}if !({v} < {limit}) {{ break; }}\n{p}    }}"
        show = lambda x, R: f"print_u64(bits(f64({x})))" if fl else f"print_u64(u64({x}))" if R[0] == "u" else f"print_i64(i64({x}))"
        tail = "".join(f"{p}    {show(x, R)}; newline();\n" for x, R, *_ in results) + (f"{p}    print_i64({v}); newline();\n" if shape != "for" else "")
        look = lambda n: f"bits(f64({n}[z]))" if fl else f"u64%({n}[z])"
        tail += f"{p}    var {h}: u64 = 0;\n{p}    for z in 0..{N} {{ " + " ".join(f"{h} = {h} *% 1000003 +% {look(n)};" for n, *_ in arrays) + f" }}\n{p}    print_u64({h}); newline();\n"
        text = f"{p}region {{\n{head}{p}    let {limit}: i64{{0..598}} = (knob[{j}] * {k} + {c}) % 598;\n{setup}{loop}\n{tail}{p}}}"
        start = [list(a[2]) for a in arrays]
        def g(e):
            for (_, _, data), d in zip(arrays, start): data[:] = d
            for x, _, _, first in results: cells[x] = first
            i, end = lo, top(e)
            while i < end or (shape == "bottom" and i == lo):
                for _, f in steps: f(i)
                i += 1
            e["out"] += [fbits(cells[x]) if fl else str(cells[x]) for x, *_ in results] + ([str(i)] if shape != "for" else [])
            y = 0
            for k in range(N):
                for _, _, data in arrays: y = (y * 1000003 + (int(fbits(data[k])) if fl else data[k])) % (1 << 64)
            e["out"].append(str(y))
        return text, g
    def branchy(s, ind):
        """Loops whose body is a tree of `if`s: sums, counts, extremes and stores behind conditions joined with
        `&&`, `||` and `!`, kept in a `bool`, or the same in every turn; `continue`; values that only fit
        their type where the condition holds; comparisons with NaN. Both sides may be computed at once."""
        import operator as O
        r = s.r; p = "    " * ind; v, z, h, limit, fixed = (s.name() for _ in range(5)); N = 600; fl = r.random() < .3; cells = {}; arrays, head = [], ""
        ft = r.choice(["f32", "f64"]); nan = fl and r.random() < .4; few = r.choice([["u8"], ["i32"], ["u8", "i16", "i32"], list(T)])
        for _ in range(3):
            n = s.name(); t = ft if fl else r.choice(few); m, a, sh = r.randrange(1, 1 << 30) | 1, r.randrange(1 << 20), r.choice([0, 0, 3, 7, 11])
            if fl: text, data = f"{t}((z * {m % 97 + 1} + {a % 50}) % 41 - 20)", [float((k * (m % 97 + 1) + a % 50) % 41 - 20) for k in range(N)]
            else: text, data = f"{t}%((z * {m} + {a}) >> {sh})", [wrap((k * m + a) >> sh, t) for k in range(N)]
            head += f"{p}    let {n} = alloc [{t}; {N}];\n{p}    for z in 0..{N} {{ {n}[z] = {text}; }}\n"
            if nan:
                at = r.randrange(0, 90); head += f"{p}    for z in 0..50 {{ {n}[z * 10 + {at}] = {t}(0.0) / {t}(0.0); }}\n"
                for k in range(50): data[k * 10 + at] = math.nan
            elif not fl and r.random() < .5:
                # Long runs leave many vectors in which a condition holds nowhere, or everywhere.
                w = r.choice([20, 20, 150, 400]); at, c = r.randrange(0, N - w), r.choice(T[t])
                for k in range(at, at + w): data[k] = c
                head += f"{p}    for z in {at}..{at + w} {{ {n}[z] = {c}; }}\n"
            arrays.append((n, t, data))
        # Most loops write to an array that they do not read, as most real ones do: others often stay scalar.
        calm = r.random() < .7; reads, writes = (arrays[:2], arrays[2:]) if calm else (arrays, arrays)
        known, accs = [], []
        ops = {"<": O.lt, "<=": O.le, ">": O.gt, ">=": O.ge, "==": O.eq, "!=": O.ne}
        def value(d):
            """An expression of the element type of floats, or of some integer type."""
            if fl:
                n, t, data = r.choice(reads); o = r.choice([0, 0, 0, 0, 1, 2]); k = r.random(); a, f = f"{n}[{v} + {o}]", lambda i, data=data, o=o: data[i + o]
                if k < .7: return a, f, t
                if k < .8: c = r.choice([0.0, 1.0, 5.0]); return f"{t}({c})", lambda i, c=c: c, t
                return f"({a} * {t}(-1.0))", lambda i, f=f: f(i) * -1.0, t
            W = r.choice(["i32", "i32", "u32", "i64", r.choice(reads)[1]]); ks = [k[:3] for k in known if k[3] == W]; r.shuffle(ks)
            a, f, _ = s.narrow_expr(W, v, d, reads, ks); return a, f, W
        def cond(d):
            k = r.random()
            if d and k < .35:
                (a, f), (b, g) = cond(d - 1), cond(d - 1)
                return (f"({a} && {b})", lambda i: f(i) and g(i)) if r.random() < .5 else (f"({a} || {b})", lambda i: f(i) or g(i))
            if k < .42: a, f = cond(0); return f"!({a})", lambda i: not f(i)
            if k < .47: return fixed, lambda i: cells[fixed]
            if k < .50 and not calm: m = r.randint(2, 4); return f"{v} % {m} == 1", lambda i: i % m == 1
            o = r.choice(list(ops))
            if fl:
                (a, f, t), (b, g, _) = value(0), value(0); c = float(r.randint(-20, 20))
                if r.random() < .6: b, g = f"{t}({'-' if c < 0 else ''}{abs(c)!r})", lambda i: c
                return f"{a} {o} {b}", lambda i: ops[o](f(i), g(i))
            n, t, data = r.choice(reads); q = r.choice([0, 0, 0, 1]); a, f = f"{n}[{v} + {q}]", lambda i: data[i + q]; lo, hi = T[t]; c = r.choice([lo, hi, 0, 1, data[7], data[300], r.choice(data), r.choice(data)])
            if r.random() < .6: return f"{a} {o} {t}({c})", lambda i: ops[o](f(i), c)
            a, f, W = value(r.choice([0, 1])); w = r.choice(data); c = max(T[W][0], min(T[W][1], w)); return f"{a} {o} {W}({c})", lambda i: ops[o](f(i), c)
        def act():
            k = r.random()
            if k < .6:
                x, t, o, do = r.choice(accs); a, f, W = value(r.choice([0, 0, 1]))
                if not fl and W != t: a, f = f"{t}%({a})", lambda i, f=f: wrap(f(i), t)
                if r.random() < .25 and o in ("+%", "-%"): a, f = f"{t}(1)", lambda i: 1
                if o in ("min", "max") and r.random() < .5:
                    w = s.name(); c = "<" if o == "min" else ">"; text = f"let {w} = {a}; if {w} {c} {x} {{ {x} = {w}; }}"
                else: text = f"{x} = {o}({x}, {a});" if o in ("min", "max") else f"{x} = {x} {o} ({a});"
                def step(i): cells[x] = do(cells[x], f(i))
                return text, step
            n, t, data = r.choice(writes); a, f, W = value(r.choice([0, 1, 1])); q = 0 if calm or r.random() < .95 else 1
            if not fl and W != t: a, f = f"{t}%({a})", lambda i, f=f: wrap(f(i), t)
            def put(i): data[i + q] = f(i)
            return f"{n}[{v} + {q}] = {a};", put
        def tree(d):
            out, fs = [], []; old = len(known)
            for _ in range(r.choice([1, 1, 2, 2, 3])):
                k = r.random()
                if d and k < .6:
                    c, fc = cond(r.choice([0, 0, 1, 2]))
                    if r.random() < .15: b = s.name(); out.append(f"let {b} = {c};"); fs.append(lambda i, b=b, fc=fc: cells.__setitem__(b, fc(i))); c, fc = b, lambda i, b=b: cells[b]
                    a, fa = tree(d - 1); b, fb = tree(d - 1) if r.random() < .4 else ("", None); stop = not fb and r.random() < .15
                    out.append(f"if {c} {{ {a}{' continue;' if stop else ''} }}" + (f" else {{ {b} }}" if fb else ""))
                    def g(i, fc=fc, fa=fa, fb=fb, stop=stop):
                        if fc(i):
                            fa(i)
                            if stop: raise Cont()
                        elif fb: fb(i)
                    fs.append(g)
                elif d and k < .7 and not fl:
                    # `y` only fits its type because of the condition.
                    n, t, data = r.choice(reads); x, y = s.name(), s.name(); lo, hi = T[t]; c = r.randint(1, min(100, hi)); up = r.random() < .5
                    known.append((y, lambda i, y=y: cells[y], (lo + c, hi) if up else (lo, hi - c), t)); a, fa = tree(d - 1); known.pop()
                    out.append(f"let {x} = {n}[{v}]; if {x} {'<=' if up else '>='} {hi - c if up else lo + c} {{ let {y} = {x} {'+' if up else '-'} {c}; {a} }}")
                    def g(i, y=y, data=data, lo=lo, hi=hi, c=c, up=up, fa=fa):
                        x = data[i]
                        if x <= hi - c if up else x >= lo + c: cells[y] = x + c if up else x - c; fa(i)
                    fs.append(g)
                else: a, f = act(); out.append(a); fs.append(f)
            def run(i):
                for f in fs: f(i)
            return " ".join(out), run
        setup, tail = "", ""; show = lambda x, t: f"if {x} != {x} {{ print(_, \"nan\"); }} else {{ print_u64(bits(f64({x}))); }}" if fl else f"print_u64(u64({x}));" if t[0] == "u" else f"print_i64(i64({x}));"
        first = {}
        for _ in range(r.choice([1, 1, 2])):
            x = s.name(); t = ft if fl else r.choice(["i64", "i64", "u64", "i32", "u32", r.choice(arrays)[1]]); o = "+~" if fl else r.choice(["+%", "+%", "+%", "-%", "&", "|", "^", "*%", "max", "max", "min"]); c = r.choice([0.0, 3.0]) if fl else r.choice([0, 1, 3, T[t][0], T[t][1]])
            do = {"+~": O.add, "+%": lambda a, b, t=t: wrap(a + b, t), "-%": lambda a, b, t=t: wrap(a - b, t), "*%": lambda a, b, t=t: wrap(a * b, t), "&": O.and_, "|": O.or_, "^": O.xor, "max": max, "min": min}[o]
            accs.append((x, t, o, do)); first[x] = c; setup += f"{p}    var {x}: {t} = {t}({c});\n"; tail += f"{p}    {show(x, t)} newline();\n"
        j, k, c = r.randrange(64), r.choice([1, 1, 9, 10]), r.randrange(0, 40); lo = r.choice([0, 0, 1, r.randrange(0, 40)]); jj = r.randrange(64); C = r.choice(["i64", "i64", "i64", r.choice(["i32", "u32", "i16", "u16", "u64"])]); body, run = tree(r.choice([1, 2, 2]))
        look = lambda n: f"select({n}[z] != {n}[z], 0, bits(f64({n}[z])))" if fl else f"u64%({n}[z])"
        tail += f"{p}    var {h}: u64 = 0;\n{p}    for z in 0..{N} {{ " + " ".join(f"{h} = {h} *% 1000003 +% {look(n)};" for n, *_ in arrays) + f" }}\n{p}    print_u64({h}); newline();\n"
        text = (f"{p}region {{\n{head}{p}    let {limit}: i64{{0..598}} = (knob[{j}] * {k} + {c}) % 598;\n{p}    let {fixed} = knob[{jj}] > 31;\n{setup}"
                f"{p}    for {v} in {C}({lo})..{C}({limit}) {{ {body} }}\n{tail}{p}}}")
        start = [list(a[2]) for a in arrays]
        def g(e):
            for (_, _, data), d in zip(arrays, start): data[:] = d
            cells.update(first); cells[fixed] = e["knob"][jj] > 31
            for i in range(lo, (e["knob"][j] * k + c) % 598):
                try: run(i)
                except Cont: pass
            e["out"] += [("nan" if cells[x] != cells[x] else fbits(cells[x])) if fl else str(cells[x]) for x, *_ in accs]
            y = 0
            for q in range(N):
                for _, _, data in arrays: y = (y * 1000003 + ((0 if data[q] != data[q] else int(fbits(data[q]))) if fl else data[q])) % (1 << 64)
            e["out"].append(str(y))
        return text, g
    def recur(s, ind):
        """Loops that load what an earlier turn loaded or stored: several offsets of the same arrays,
        stores that run always, sometimes or twice, steps other than 1, and ways out half way."""
        r = s.r; p = "    " * ind; v = s.name(); z = s.name(); h = s.name(); acc = s.name(); N = 68; q = p + "        "
        fl = r.random() < .25; t = r.choice(["f64", "f32"]) if fl else r.choice(["i32", "i32", "u32", "i64", "u64", "u8", "i16", "i8", "u16"])
        names = [s.name() for _ in range(3)]; fills = [(r.randrange(1, 1 << 20) | 1, r.randrange(1 << 10)) for _ in names]
        fill = lambda m, a, k: rnd(rnd(float((k * m + a) % 97 - 40), t) * 0.125, t) if fl else wrap((k * m + a) >> 3, t)
        def lit():
            if fl: c = r.choice([0.5, 1.0, -0.25, 2.0, 0.0]); return f"{t}({'-' if c < 0 else ''}{abs(c)!r})", lambda e, c=c: c
            return s.lit(t)
        known = []  # values the body can use here
        def leaf():
            k = r.random()
            if known and k < .75: n = r.choice(known[-3:] if r.random() < .5 else known); return n, lambda e, n=n: e[n]
            if k < .85: return acc, lambda e: e[acc]
            if k < .92: return (f"{t}({v})", lambda e: float(e[v])) if fl else (f"{t}%({v})", lambda e: wrap(e[v], t))
            return lit()
        def value(d):
            if d == 0 or r.random() < .2: return leaf()
            (a, f), (b, g) = value(d - 1), value(d - 1); o = r.choice("+-*" if fl else ["+%", "-%", "^", "*%", "&", "|"])
            if fl: return f"({a} {o} {b})", lambda e: fop(o, f(e), g(e), t)
            do = {"+%": lambda x, y: x + y, "-%": lambda x, y: x - y, "^": lambda x, y: x ^ y, "*%": lambda x, y: x * y, "&": lambda x, y: x & y, "|": lambda x, y: x | y}[o]
            # Computed in a wider type, so the value stored is not of the element's type.
            if t not in ("i64", "u64") and r.random() < .3: return f"{t}%(i64({a}) {o} i64({b}))", lambda e: wrap(do(f(e), g(e)), t)
            return f"({a} {o} {b})", lambda e: wrap(do(f(e), g(e)), t)
        def when():
            if r.random() < .5: m, k = r.randint(2, 4), r.randint(0, 1); return f"{v} % {m} == {k}", lambda e: e[v] % m == k
            (a, f), (b, g) = leaf(), lit(); return f"{a} < {b}", lambda e: f(e) < g(e)
        at = lambda o: f"{v} {'-' if o < 0 else '+'} {abs(o)}"
        hot = r.choice(names); steps = []
        def load():
            n, a, o = s.name(), hot if r.random() < .7 else r.choice(names), r.randint(-4, 4); known.append(n)
            def g(e): e[n] = e[a][e[v] + o]
            return f"let {n} = {a}[{at(o)}];", g
        def store(simple=False):
            a, o = hot if r.random() < .6 else r.choice(names), r.choice([0, 0, 0, 1, 2, -1, -2, 4]); x, f = leaf() if simple else value(r.randint(0, 2))
            def g(e): e[a][e[v] + o] = f(e)
            return f"{a}[{at(o)}] = {x};", g
        for _ in range(r.randint(1, 4)): steps.append(load())
        for _ in range(r.choice([0, 1, 1, 1, 1, 2, 3])):
            k = r.random()
            if k < .65: steps.append(store())
            elif k < .8:
                (c, fc), (a, f) = when(), store()
                steps.append((f"if {c} {{ {a} }}", lambda e, fc=fc, f=f: f(e) if fc(e) else None))
            elif k < .87:
                (c, fc), a, o = when(), hot, r.randint(-4, 4); op = "+" if fl else "+%"
                def some(e, fc=fc, a=a, o=o):
                    if fc(e): x = e[a][e[v] + o]; e[acc] = fop("+", e[acc], x, t) if fl else wrap(e[acc] + x, t)
                steps.append((f"if {c} {{ {acc} = {acc} {op} {a}[{at(o)}]; }}", some))
            elif k < .93:
                w = s.name(); (a, f), m = store(True), r.randint(1, 3)
                def inner(e, f=f, m=m):
                    for _ in range(m): f(e)
                steps.append((f"for {w} in 0..{m} {{ {a} }}", inner))
            else: steps.append(load())
            if r.random() < .3: steps.append(load())
        if r.random() < .15:
            c, fc = when()
            def out(e, fc=fc):
                if fc(e): raise Brk()
            steps.insert(r.randint(0, len(steps)) if c.startswith(v) else len(steps), (f"if {c} {{ break; }}", out))
        x, fx = value(2)
        def total(e): e[acc] = fx(e)
        steps.append((f"{acc} = {x};", total))
        step = r.choice([1, 1, 1, 1, 1, 2, 3, -1]); lo = r.randint(4, 9); hi = r.choice([60, 60, r.randint(0, 60), lo + 1, lo + 2, lo + 3, lo + 4]); j = r.randrange(64); hidden = r.random() < .5
        # The limit is a constant, or a number only known when the program runs.
        limit = s.name(); top = lambda e: min(e["knob"][j], 60) if hidden else hi
        body = "\n".join(q + a for a, _ in steps)
        if step == 1: loop = f"{p}    for {v} in {lo}..{limit} {{\n{body}\n{p}    }}"
        elif step > 0: loop = f"{p}    var {v}: i64{{4..64}} = {lo};\n{p}    while {v} < {limit} {{\n{body}\n{q}{v} = {v} + {step};\n{p}    }}"
        else: loop = f"{p}    var {v}: i64{{3..61}} = max({limit}, 4);\n{p}    while {v} > {lo} {{\n{body}\n{q}{v} = {v} - 1;\n{p}    }}"
        inits = "".join(f"{p}    let {n} = alloc [{t}; {N}];\n{p}    for {z} in 0..{N} {{ {n}[{z}] = " + (f"{t}(({z} * {m} + {a}) % 97 - 40) * {t}(0.125)" if fl else f"{t}%(({z} * {m} + {a}) >> 3)") + "; }\n" for n, (m, a) in zip(names, fills))
        look = lambda x: f"select({x} != {x}, 0, bits(f64({x})))" if fl else f"u64%({x})"
        text = (f"{p}region {{\n{inits}{p}    let {limit}: i64 = {f'min(knob[{j}], 60)' if hidden else hi};\n{p}    var {acc}: {t} = {t}({'1.0' if fl else '1'});\n{loop}\n"
                f"{p}    var {h}: u64 = {look(acc)};\n{p}    for {z} in 0..{N} {{ " + " ".join(f"{h} = {h} *% 1000003 +% {look(f'{n}[{z}]')};" for n in names) + f" }}\n{p}    print_u64({h}); newline();\n{p}}}")
        def g(e):
            e = {**{n: [fill(m, a, k) for k in range(N)] for n, (m, a) in zip(names, fills)}, acc: 1.0 if fl else 1, "knob": e["knob"], "out": e["out"]}
            for i in range(lo, top(e), step) if step > 0 else range(max(top(e), 4), lo, -1):
                e[v] = i
                try:
                    for _, f in steps: f(e)
                except Brk: break
            see = lambda x: (0 if x != x else struct.unpack("Q", struct.pack("d", x))[0]) if fl else x % (1 << 64)
            x = see(e[acc])
            for k in range(N):
                for n in names: x = (x * 1000003 + see(e[n][k])) % (1 << 64)
            e["out"].append(str(x))
        return text, g
    def chain(s, ind):
        """A loop that carries several values and mixes them in long chains of one operation, as hash
        functions do, with stores, comparisons between elements and float sums in between."""
        import operator as O
        r = s.r; p = "    " * ind; v = s.name(); lo, hi = s.bounds(); As = list(s.arr); t = r.choice(["u32", "u32", "u64", s.arr[r.choice(As)][0], r.choice(list(T))])
        same = [n for n in As if s.arr[n][0] == t]; state = [s.name() for _ in range(r.randint(2, 6))]; ones = T[t][1] if t[0] == "u" else -1
        def element():
            if not same: return None
            n = r.choice(same); c = r.choice([0, 0, 1, 2, -1]); return f"{n}[{v} {'+' if c >= 0 else '-'} {abs(c)}]", lambda e: e[n][e[v] + c]
        # Elements read first and used later, maybe after a store to the same place.
        held = [(s.name(), element()) for _ in range(r.randint(0, 2)) if same]
        def leaf(d):
            k = r.random()
            if held and k > .93: n = r.choice(held)[0]; return n, lambda e: e[n]
            if d and k < .45: return tree(d - 1)
            if k < .6:
                x, f = leaf(0); m = ones if r.random() < .8 else r.choice([T[t][1] >> 1, min(255, T[t][1]), 1]); return f"({x} ^ {t}({m}))", lambda e: wrap(f(e) ^ m, t)
            if k < .7:
                x, f = leaf(0); c = r.randrange(int(t[1:])); return f"({x} >> {t}({c}))", lambda e: f(e) >> c
            if k < .85 and same: return element()
            if k < .9: return s.lit(t)
            n = r.choice(state); return n, lambda e: e[n]
        def tree(d):
            o = r.choice(["+%", "+%", "&", "|", "^", "^", "-%"]); g = {"+%": O.add, "-%": O.sub, "&": O.and_, "|": O.or_, "^": O.xor}[o]
            xs = [leaf(d) for _ in range(r.randint(2, 6))]
            if r.random() < .4:
                # Two operands that share a factor, in either position. Sums do not distribute.
                i = "&" if o != "&" else "|"; h = O.and_ if i == "&" else O.or_; k = leaf(0)
                for _ in range(2):
                    x = leaf(0); a, b = (k, x) if r.random() < .5 else (x, k)
                    xs.append((f"({a[0]} {i} {b[0]})", lambda e, a=a, b=b: h(a[1](e), b[1](e))))
                r.shuffle(xs)
            while len(xs) > 1:
                i = r.randrange(len(xs) - 1) if r.random() < .3 else 0; (a, fa), (b, fb) = xs[i], xs.pop(i + 1)
                xs[i] = f"({a} {o} {b})", lambda e, fa=fa, fb=fb: wrap(g(fa(e), fb(e)), t)
            return xs[0]
        steps, new, x = [], s.name(), s.name(); a, f = tree(2); ft = r.choice(["f32", "f64"])
        steps.append((f"let {new} = {a};", lambda e: e.__setitem__(new, f(e))))
        for _ in range(r.randint(0, 3)):
            k = r.random(); (y, fy), n = tree(1), r.choice(state); at = r.randint(0, len(steps))
            if k < .4 and same: m = r.choice(same); steps.insert(at, (f"{m}[{v}] = {y};", lambda e, m=m, fy=fy: e[m].__setitem__(e[v], fy(e))))
            elif k < .75:
                o, g = r.choice([("<", O.lt), ("<=", O.le), (">", O.gt), (">=", O.ge), ("==", O.eq), ("!=", O.ne)])
                (a, fa), (b, fb) = element() or leaf(0), (element() if r.random() < .5 else None) or leaf(0)
                steps.insert(at, (f"if {a} {o} {b} {{ {n} = {y}; }}", lambda e, g=g, fa=fa, fb=fb, n=n, fy=fy: e.__setitem__(n, fy(e)) if g(fa(e), fb(e)) else None))
            else:
                a, fa = s.fexpr(ft, v, 1); o, g = r.choice([("<", O.lt), ("<=", O.le), (">", O.gt), (">=", O.ge)])
                l, m, fl, fm = (a, x, fa, lambda e: e[x]) if r.random() < .5 else (x, a, lambda e: e[x], fa)
                steps.insert(at, (f"if {l} {o} {m} {{ {n} = {y}; }}", lambda e, g=g, fl=fl, fm=fm, n=n, fy=fy: e.__setitem__(n, fy(e)) if g(fl(e), fm(e)) else None))
        for n, (y, fy) in held: steps.insert(0, (f"let {n} = {y};", lambda e, n=n, fy=fy: e.__setitem__(n, fy(e))))
        a, fx = s.fexpr(ft, v, 1); o = r.choice(["+", "-", "*"]); steps.append((f"{x} = {x} {o} {a};", lambda e: e.__setitem__(x, fop(o, e[x], fx(e), ft))))
        for i in range(len(state) - 1, 0, -1): steps.append((f"{state[i]} = {state[i - 1]};", lambda e, i=i: e.__setitem__(state[i], e[state[i - 1]])))
        steps.append((f"{state[0]} = {new};", lambda e: e.__setitem__(state[0], e[new])))
        inits = [s.lit(t) for _ in state]; q = "print_u64(u64" if t[0] == "u" else "print_i64(i64"
        text = "".join(f"{p}var {n}: {t} = {c};\n" for n, (c, _) in zip(state, inits)) + f"{p}var {x}: {ft} = {ft}(1.0);\n{p}for {v} in {lo[0]}..{hi[0]} {{\n" + "".join(f"{p}    {a}\n" for a, _ in steps) + f"{p}}}"
        text += "".join(f"\n{p}{q}({n})); newline();" for n in state) + f"\n{p}if {x} != {x} {{ print(_, \"nan\"); }} else {{ print_u64(bits(f64({x}))); }} newline();"
        def g(e):
            for n, (_, c) in zip(state, inits): e[n] = c(e)
            e[x] = 1.0
            for i in range(lo[1](e), hi[1](e)):
                e[v] = i
                for _, h in steps: h(e)
            e["out"] += [str(e[n]) for n in state] + [fbits(e[x])]
        return text, g
    def region(s, d, ind):
        """A nested region with its own array, which must start zeroed even in reused memory."""
        r = s.r; p = "    " * ind; n = s.name(); t = r.choice(["i32", "u8", "u32", "i64"]); w = s.name()
        s.arr[n] = (t, 64); s.nest += 1
        body, run = s.block(r.randint(1, 4), d - 1, ind + 1)
        s.nest -= 1; del s.arr[n]
        q = "print_u64(u64" if t[0] == "u" else "print_i64(i64"; j = r.randrange(64)
        text = (f"{p}region {{\n{p}    let {n} = alloc [{t}; 64];\n{p}    {q}({n}[{j}])); newline();\n{body}\n"
                f"{p}    for {w} in 0..64 {{ {n}[{w}] = {t}(7); }}\n{p}}}")
        def g(e):
            e[n] = [0] * 64; e["out"].append("0"); run(e); e[n] = [7] * 64
        return text, g
    def call(s, ind):
        """Loops inside a function, over arrays it receives, with bounds it cannot know."""
        r = s.r; p = "    " * ind
        if s.fns and r.random() < .5: name, contract = r.choice(s.fns)
        else:
            name = s.name(); contract = r.random() < .3
            saved = s.vars, s.mut, s.arr; s.vars, s.mut = {}, set(); s.arr = {n: saved[2][n] for n in s.base}
            lo, hi = ("lo", lambda e: e["lo"]), ("hi", lambda e: e["hi"])
            loops = [s.cloop(1, lo, hi, s.base) for _ in range(r.randint(1, 3))]
            s.vars, s.mut, s.arr = saved
            params = ", ".join(f"{n}: &mut [{s.arr[n][0]}; 64]" for n in s.base)
            req = " requires lo <= hi" if contract else ""
            s.fns.append((name, contract))
            s.defs.append((name, f"fn {name}(lo: i64{{1..9}}, hi: i64{{0..62}}, {params}) effects io, alloc{req} {{\n" + "\n".join(t for t, _ in loops) + "\n}\n", [f for _, f in loops]))
        lo, hi = s.bounds(); fs = next(d[2] for d in s.defs if d[0] == name)
        def g(e):
            a, b = lo[1](e), hi[1](e)
            if contract and a > b: raise Trap()
            inner = {"lo": a, "hi": b, "out": e["out"], "knob": e["knob"], **{n: e[n] for n in s.base}}
            for f in fs: f(inner)
        args = ", ".join(f"&mut {n}" for n in s.base)
        return f"{p}{name}({lo[0]}, {hi[0]}, {args});", g
    def program(s):
        head = ""
        for _ in range(4): n = s.name(); t = s.r.choice(list(T) + ["i32", "u8", "u32", "i32", "u8"]); s.arr[n] = (t, 64); head += f"        let {n} = alloc [{t}; 64];\n"
        for n, (t, _) in list(s.arr.items()): head += f"        for z in 0..64 {{ {n}[z] = {t}%(z *% {len(s.arr) * 7 + 1} *% 2654435761 >> 7); }}\n"
        s.base = list(s.arr); s.defs = []
        head += "        let knob = alloc [i64{0..64}; 64];\n        for z in 0..64 { knob[z] = (z * 37 + 11) % 64; }\n"
        for t in ("f64", "f64", "f32", "f32"):
            n = s.name(); s.floats[n] = t
            head += f"        let {n} = alloc [{t}; 64];\n        for z in 0..64 {{ {n}[z] = {t}(z * {len(s.floats) * 5} - 90) * {t}(0.125); }}\n"
        body, run = s.block(s.r.randint(6, 16), 3, 2); tail = ""
        for n, (t, _) in s.arr.items(): q = "print_u64(u64" if t[0] == "u" else "print_i64(i64"; tail += f"        for z in 0..64 {{ {q}({n}[z])); newline(); }}\n"
        for n, t in s.floats.items():
            x = f"{n}[z]" if t == "f64" else f"f64({n}[z])"
            tail += f"        for z in 0..64 {{ if {x} != {x} {{ print(_, \"nan\"); }} else {{ print_u64(bits({x})); }} newline(); }}\n"
        src = "".join(d[1] for d in s.defs) + f"fn main() -> i32 effects io, alloc, trap {{\n    region {{\n{head}{body}\n{tail}    }}\n    return 0;\n}}\n"
        env = {"out": [], "knob": [(z * 37 + 11) % 64 for z in range(64)],
               **{n: [rnd(rnd(float(z * (i + 1) * 5 - 90), t) * 0.125, t) for z in range(64)] for i, (n, t) in enumerate(s.floats.items())},
               **{n: [wrap(wrap(z * 29 * 2654435761, 'i64') >> 7, t) for z in range(64)] for n, (t, _) in s.arr.items()}}
        try:
            run(env); [env["out"].extend(map(str, env[n])) for n in s.arr]; [env["out"].extend(map(fbits, env[n])) for n in s.floats]; rc = 0
        except Trap: rc = 101
        except Hang: rc = "hangs"
        return src, "".join(x + "\n" for x in env["out"]), rc

def one(seed):
    """Returns (seed, error or None, expected exit code)."""
    src, out, rc = Gen(seed).program()
    with tempfile.TemporaryDirectory() as d:
        f = os.path.join(d, "f.opt"); open(f, "w").write(src)
        # Second build: values placed at random, to reach register and spill combinations that ordinary
        # allocation rarely produces, and every branch of a loop flattened that can be.
        # Third build: WebAssembly, in Node, with one of the two ways to treat branches, and loops of `main` that
        # hand back as in a normal build, after every few turns (which the short loops here need), or rarely.
        builds = [[], [f"--stress-alloc={seed + 1}", "--all-branches"]] + ([["--target=wasm32", *["--all-branches"] * (seed % 2), *[[], ["--hand-back=1"], ["--hand-back=3"], ["--hand-back=20"]][seed // 2 % 4]]] if WASM else [])
        for k, extra in enumerate(builds):
            # Each build has a file of its own: Linux can refuse to write over a program that has just ended.
            exe = f"{f[:-4]}{k}"; how = " ".join(["", *extra]); run = [*NODE, exe] if "--target=wasm32" in extra else [exe]
            running = False
            try:
                c = subprocess.run([OPT, "build", f, "-o", exe, *extra], capture_output=True, text=True, timeout=60)
                if c.returncode: return seed, f"compiler{how}: " + c.stderr[:600], rc
                running = True; got = subprocess.run(run, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=(1.5 if len(run) > 1 else .7) if rc == "hangs" else 10)
            except subprocess.TimeoutExpired as x:
                # The output before the endless loop must be complete, and nothing may follow it.
                if rc == "hangs" and running and (x.stdout or b"").decode() == out: continue
                return seed, f"timeout{how}: {(x.stdout or b'')[-200:]!r}", rc
            p = got
            if (p.stdout, p.returncode) != (out, rc): return seed, f"{how} expected rc={rc} {out[-200:]!r}\n got rc={p.returncode} {p.stdout[-200:]!r} {p.stderr!r}", rc
    return seed, None, rc
if __name__ == "__main__":
    from multiprocessing import Pool
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 1000; first = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    with Pool(os.cpu_count()) as pool: res = pool.map(one, range(first, first + n), chunksize=16)
    bad = [r for r in res if r[1]]
    for s, e, _ in bad[:5]: print(f"--- seed {s}: {e}")
    print(f"{n} programs, {sum(r[2] == 101 for r in res)} must trap, {sum(r[2] == 'hangs' for r in res)} must hang, {len(bad)} mismatches"); sys.exit(bool(bad))

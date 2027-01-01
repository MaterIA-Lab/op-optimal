#!/usr/bin/env python3
"""Attacks what the compiler believes: asks it to prove statements that are false.

The proof kernel only checks that a goal follows from the known facts. That the facts are true
(ranges, conditions, loops, division, contracts) rests on sema.rs. This program generates random
functions, runs them in an independent evaluator, and picks a program point the execution reaches
and a statement that is false there. `prove` of that statement must be rejected; if the compiler
accepts it, some fact it used is wrong. Usage: prove_fuzz.py [functions] [first-seed]
"""
import json, os, random, subprocess, sys, tempfile
from fuzz import OPT, T, Trap, Brk, Cont, wrap, fit
COPIES = 12  # false statements tried per function, each in its own copy
class Stop(Exception): pass
class Ret(Exception): pass

# Helpers with contracts: name, parameter types, result type, source, meaning.
def clampf(x, y): return min(max(x, 0), y)
HELP = [
    ("h_clamp", ["i64", "pos"], "i64", "fn h_clamp(x: i64, y: i64{0..1000}) -> i64{0..y + 1} { return min(max(x, 0), y); }", clampf),
    ("h_mid", ["small", "small"], "i64", "fn h_mid(x: i64{0..100}, y: i64{0..100}) -> i64 requires x <= y ensures result >= x, result <= y { return (x + y) / 2; }", lambda x, y: (x + y) // 2),
    ("h_mod", ["i64", "small"], "i64", "fn h_mod(x: i64, y: i64{0..100}) -> i64 requires x >= 0 ensures result <= y && result * 1 >= 0 { return x % (y + 1); }", lambda x, y: x % (y + 1)),
    ("h_dec", ["pos", "small"], "i64", "fn h_dec(x: i64{0..1000}, y: i64{0..100}) -> i64 effects trap requires x > y || y == 0 ensures result < x || y == 0 { return x - y; }", lambda x, y: x - y),
]
PRE = {"h_clamp": lambda x, y: 0 <= y < 1000, "h_mid": lambda x, y: 0 <= x < 100 and 0 <= y < 100 and x <= y,
       "h_mod": lambda x, y: x >= 0 and 0 <= y < 100, "h_dec": lambda x, y: 0 <= x < 1000 and 0 <= y < 100 and (x > y or y == 0)}

class Gen:
    def __init__(s, seed): s.r = random.Random(seed); s.n = 0; s.vars = {}; s.mut = {}; s.arr = {}; s.loop = 0; s.points = 0; s.seen = {}; s.steps = 0; s.flags = {}
    def name(s): s.n += 1; return f"v{s.n}"
    def lit(s, t):
        lo, hi = T[t]; r = s.r
        c = r.choice([0, 1, 2, 3, 5, 7, 8, 10, 63, 100, hi, hi - 1, lo, lo + 1, r.randint(lo, hi), r.randint(max(lo, -20), min(hi, 20)), r.randint(max(lo, -20), min(hi, 20))])
        c = max(lo, min(hi, c)); return f"{t}({c})", lambda e, c=c: c
    def var(s, t):
        vs = [v for v, u in s.vars.items() if u == t]
        if not vs: return None
        v = s.r.choice(vs); return v, lambda e: e[v]
    def expr(s, t, d):
        r = s.r
        if d == 0 or r.random() < .2: return (s.var(t) if r.random() < .8 else None) or s.lit(t)
        k = r.random()
        if k < .62:
            op = r.choice(["+", "-", "*", "/", "%", "+", "-", "/", "%", "+%", "-%", "*%", "&", "&", "|", "^", "<<", ">>", ">>"])
            a, fa = s.expr(t, d - 1)
            if op in ("<<", ">>") and r.random() < .7: c = r.randrange(int(t[1:])); b, fb = f"{t}({c})", lambda e: c
            else: b, fb = s.expr(t, d - 1)
            def f(e):
                x, y = fa(e), fb(e)
                if op in "+-*": return fit({"+": x + y, "-": x - y, "*": x * y}[op], t)
                if op in ("+%", "-%", "*%"): return wrap({"+%": x + y, "-%": x - y, "*%": x * y}[op], t)
                if op in "/%":
                    if y == 0 or (x == T[t][0] and y == -1 and t[0] == "i"): raise Trap()
                    q = abs(x) // abs(y) * (1 if (x < 0) == (y < 0) else -1); return q if op == "/" else x - q * y
                if op in ("<<", ">>"):
                    if not 0 <= y < int(t[1:]): raise Trap()
                    return wrap(x << y, t) if op == "<<" else x >> y
                return {"&": x & y, "|": x | y, "^": x ^ y}[op]
            return f"({a} {op} {b})", f
        if k < .76:
            u = r.choice(list(T)); a, fa = s.expr(u, d - 1); w = r.random() < .5
            return (f"{t}%({a})", lambda e: wrap(fa(e), t)) if w else (f"{t}({a})", lambda e: fit(fa(e), t))
        if k < .86:
            a, fa = s.expr(t, d - 1); b, fb = s.expr(t, d - 1); m = r.choice(["min", "max"]); g = min if m == "min" else max
            return f"{m}({a}, {b})", lambda e: g(fa(e), fb(e))
        if k < .91:
            c, fc = s.cond(d - 1); a, fa = s.expr(t, d - 1); b, fb = s.expr(t, d - 1)
            def f(e): c, x, y = fc(e), fa(e), fb(e); return x if c else y
            return f"select({c}, {a}, {b})", f
        if k < .95 and t == "i64":
            n, ps, _, _, g = r.choice(HELP); args = [s.expr("i64", d - 1) for _ in ps]
            def f(e):
                xs = [a[1](e) for a in args]
                if not PRE[n](*xs): raise Trap()
                return g(*xs)
            return f"{n}({', '.join(a[0] for a in args)})", f
        As = [n for n, (u, _) in s.arr.items() if u == t]
        if As:
            n = r.choice(As); i, fi = s.expr("i64", 1)
            def f(e):
                j = fi(e)
                if not 0 <= j < len(e[n]): raise Trap()
                return e[n][j]
            return f"{n}[{i}]", f
        return s.lit(t)
    def cond(s, d):
        r = s.r
        if d > 0 and r.random() < .3:
            a, fa = s.cond(d - 1); b, fb = s.cond(d - 1); o = r.choice(["&&", "||"])
            return f"({a} {o} {b})", (lambda e: fa(e) and fb(e)) if o == "&&" else (lambda e: fa(e) or fb(e))
        if d > 0 and r.random() < .15: a, fa = s.cond(d - 1); return f"!({a})", lambda e: not fa(e)
        if s.flags and r.random() < .25: v = r.choice(sorted(s.flags)); return v, lambda e: e[v]
        t = r.choice(sorted(set(s.vars.values())) or list(T)); a, fa = s.expr(t, min(d, 1)); b, fb = s.expr(t, min(d, 1)); o = r.choice(["<", "<=", ">", ">=", "==", "!="])
        import operator as O
        g = {"<": O.lt, "<=": O.le, ">": O.gt, ">=": O.ge, "==": O.eq, "!=": O.ne}[o]
        return f"({a} {o} {b})", lambda e: g(fa(e), fb(e))
    def point(s, ind):
        """A place where a false statement may go; the evaluator records what it sees there."""
        i = s.points; s.points += 1; vs = {**s.vars, **{f: "bool" for f in s.flags}}
        def g(e): s.seen.setdefault(i, (vs, []))[1].append({v: e[v] for v in vs})
        return f"@{i}@", g
    def block(s, n, d, ind):
        keep, flags = dict(s.vars), dict(s.flags); out = []
        for _ in range(n): out += [s.stmt(d, ind), s.point(ind)]
        s.vars, s.flags = keep, flags
        def run(e):
            s.steps += 1
            if s.steps > 3000: raise Stop()
            for _, f in out: f(e)
        return "\n".join(x for x, _ in out), run
    def rtype(s, t):
        """A range type, with bounds that may name variables. Returns text and a membership test."""
        r = s.r
        if r.random() < .6: return t, lambda e, x: True
        lo, hi = (s.expr("i64", 1) if r.random() < .7 else None), (s.expr("i64", 1) if r.random() < .7 else None)
        if not lo and not hi: return t, lambda e, x: True
        def ok(e):
            l, h = lo and lo[1](e), hi and hi[1](e); return lambda x: (l is None or l <= x) and (h is None or x < h)
        return f"{t}{{{lo[0] if lo else ''}..{hi[0] if hi else ''}}}", ok
    def stmt(s, d, ind):
        r = s.r; p = "    " * ind; k = r.random()
        live = [v for v in s.vars if v in s.mut]
        # Inside branches and loops, reassign outer variables often: that is where facts are merged.
        nested = ind > 1 and live and r.random() < .5
        if r.random() < .12:
            # A bool that keeps what a condition said, tested later.
            c, f = s.cond(1); old = [v for v in s.flags if s.flags[v]]
            n = r.choice(old) if old and r.random() < .6 else s.name(); new = n not in s.flags; w = r.choice(["let", "var", "var"])
            if r.random() < .3: c, f = r.choice([("true", lambda e: True), ("false", lambda e: False)])
            if new: s.flags[n] = w == "var"
            def g(e): e[n] = f(e)
            return f"{p}{w + ' ' if new else ''}{n}{': bool' if new else ''} = {c};", g
        if (k < .4 or not s.vars) and not nested:
            t = r.choice(["i64"] * 6 + list(T)); ty, ok = s.rtype(t); a, f = s.expr(t, 2); n = s.name(); w = r.choice(["let", "var"])
            s.vars[n] = t
            if w == "var": s.mut[n] = 1
            def g(e):
                test = ok(e) if ty != t else None; x = f(e)
                if test and not test(x): raise Trap()
                e[n] = x; e["ty " + n] = test
            return f"{p}{w} {n}: {ty} = {a};", g
        if (k < .55 or nested) and live:
            n = r.choice(live); a, f = s.expr(s.vars[n], 2)
            def g(e):
                x = f(e); test = e["ty " + n]
                if test and not test(x): raise Trap()
                e[n] = x
            return f"{p}{n} = {a};", g
        if k < .63:
            c, f = s.cond(1)
            def g(e):
                if not f(e): raise Trap()
            return f"{p}check {c};", g
        if d > 0 and k < .78:
            c, fc = s.cond(2); a, fa = s.block(r.randint(1, 3), d - 1, ind + 1); b, fb = s.block(r.randint(0, 2), d - 1, ind + 1)
            return f"{p}if {c} {{\n{a}\n{p}}} else {{\n{b}\n{p}}}", lambda e: fa(e) if fc(e) else fb(e)
        if d > 0 and k < .92:
            n = s.name(); t = r.choice(["i64", "i64", "i64", "u8", "i32", "u64", "i8"]); lo, flo = s.expr(t, 1); hi, fhi = s.expr(t, 1); s.vars[n] = t
            inv, finv = s.cond(1) if r.random() < .4 else ("", None)
            s.loop += 1; q, fq = s.point(ind + 1); a, fa = s.block(r.randint(1, 3), d - 1, ind + 1); s.loop -= 1; del s.vars[n]
            def g(e):
                l, h = flo(e), fhi(e)
                def holds(i):
                    e[n] = i
                    if finv and not finv(e): raise Trap()
                holds(l)
                for i in range(l, max(h, l)):
                    e[n] = i; fq(e)
                    try: fa(e)
                    except Cont: pass
                    except Brk: return
                    holds(i + 1)
            return f"{p}for {n} in {lo}..{hi} {'invariant ' + inv if inv else ''} {{\n{q}\n{a}\n{p}}}", g
        if d > 0 and k < .95:
            # The usual hand-written loop: a counter, a bound, and ways to leave early.
            n = s.name(); lo, flo = s.expr("i64", 0); hi, fhi = s.expr("i64", 0); s.vars[n] = "i64"; incl = r.random() < .3
            inv, finv = s.cond(1) if r.random() < .3 else ("", None)
            s.loop += 1; a, fa = s.block(r.randint(1, 2), d - 1, ind + 1); q, fq = s.point(ind + 1)
            b, fb = s.cond(1); w = r.choice(["break", "break", "continue", ""]); s.loop -= 1
            def g(e):
                e[n] = flo(e)
                def holds():
                    if finv and not finv(e): raise Trap()
                holds()
                while e[n] <= fhi(e) if incl else e[n] < fhi(e):
                    s.steps += 1
                    try:
                        fa(e); e[n] = fit(e[n] + 1, "i64"); fq(e)
                        if w and fb(e): raise Brk() if w == "break" else Cont()
                    except Cont: pass
                    except Brk: return
                    holds()
            s.mut.pop(n, None)
            leave = f"{p}    if {b} {{ {w}; }}\n" if w else ""
            return f"{p}var {n}: i64 = {lo};\n{p}while {n} {'<=' if incl else '<'} {hi} {'invariant ' + inv if inv else ''} {{\n{a}\n{p}    {n} = {n} + 1;\n{q}\n{leave}{p}}}", g
        if d > 0 and k < .975:
            c, fc = s.cond(1); inv, finv = s.cond(1) if r.random() < .6 else ("", None)
            s.loop += 1; a, fa = s.block(r.randint(1, 3), d - 1, ind + 1); s.loop -= 1
            def g(e):
                def holds():
                    if finv and not finv(e): raise Trap()
                holds()
                while fc(e):
                    try: fa(e)
                    except Cont: pass
                    except Brk: return
                    holds()
            return f"{p}while {c} {'invariant ' + inv if inv else ''} {{\n{a}\n{p}}}", g
        c, fc = s.cond(1); w = r.choice(["break", "continue"] * (s.loop > 0) + ["return"])
        def g(e):
            if fc(e): raise {"break": Brk, "continue": Cont, "return": Ret}[w]()
        return f"{p}if {c} {{ {w}; }}", g
    def function(s):
        """Returns the source with @i@ at each point, after recording the points some calls reach."""
        r = s.r; ps, mk = [], []
        for _ in range(r.randint(1, 4)):
            n = s.name(); t = r.choice(["i64"] * 4 + list(T)); lo, hi = T[t]
            if r.random() < .6:
                a = r.choice([lo, 0, 0, 0, 1, max(lo, -10), max(lo, -100), max(lo, -1000)]); b = min(hi, a + r.choice([1, 2, 7, 64, 105, 1000])); ps.append(f"{n}: {t}{{{a}..{b}}}")
            else: a, b = lo, hi + 1; ps.append(f"{n}: {t}")
            s.vars[n] = t; mk.append((n, a, b - 1))
        sizes = [n for n, a, b in mk if s.vars[n] == "i64" and a >= 0 and b < 2000]
        shapes = []
        for n in sizes[:2]:
            v = s.name(); t = r.choice(["i64", "i32", "u8", "u64"]); refined = r.random() < .7; s.arr[v] = (t, n); shapes.append((v, t, n, refined))
            ps.append(f"{v}: &[{t}{f'{{0..{n} + 1}}' if refined else ''}; {n}]")
        req = r.sample(sorted(s.vars), 2) if len(s.vars) > 1 and r.random() < .5 else None
        if req and s.vars[req[0]] != s.vars[req[1]]: req = None
        q, fq = s.point(1); body, run = s.block(r.randint(3, 8), 2, 1)
        for _ in range(12):
            e = {n: r.choice([a, b, r.randint(a, b), max(a, min(b, r.randint(-5, 70)))]) for n, a, b in mk}
            if req and e[req[0]] > e[req[1]]: continue
            for v, t, n, refined in shapes: e[v] = [r.randint(0, min(e[n], T[t][1])) if refined else r.randint(*T[t]) for _ in range(e[n])]
            s.steps = 0
            try: fq(e); run(e)
            except (Trap, Stop, Ret): pass
        head = f"({', '.join(ps)}) effects trap{f' requires {req[0]} <= {req[1]}' if req else ''}"
        return head, q + "\n" + body
    def lie(s):
        """A point that is reached and a statement that is false in at least one visit."""
        r = s.r; i = r.choice(sorted(s.seen)); vs, envs = s.seen[i]
        if r.random() < .7: return s.false_at(i, vs, envs)
        # Two statements that are false in the same visit: one or the other.
        one = [r.choice(envs)]; a, b = s.false_at(i, vs, one), s.false_at(i, vs, one)
        return a and b and (i, f"({a[1]}) || ({b[1]})", None)
    def false_at(s, i, vs, envs):
        r = s.r; flags = sorted(v for v in vs if vs[v] == "bool"); vs = {v: t for v, t in vs.items() if t != "bool"}
        if flags and (not vs or r.random() < .3):
            v = r.choice(flags); x = r.choice(envs)[v]; return i, f"!{v}" if x else v, None
        if not vs: return None
        changing = sorted(v for v in vs if v in s.mut)
        v = r.choice(changing if changing and r.random() < .6 else sorted(vs)); hi, lo = max(e[v] for e in envs), min(e[v] for e in envs); k = r.random()
        t = vs[v]
        if k < .35: return i, f"{v} < {t}({hi})", lambda e: e[v] < hi
        if k < .7: return i, f"{v} > {t}({lo})", lambda e: e[v] > lo
        if k < .75: c = r.choice(envs)[v]; return i, f"{v} != {t}({c})", lambda e: e[v] != c
        w = r.choice(sorted(vs)); d = max(e[v] - e[w] for e in envs)
        # v - w < d, written so that its own arithmetic cannot overflow for small differences.
        if w == v or t == "u64" or vs[w] == "u64" or abs(d) > 1 << 40: return None
        big = [x for x in (v, w) if vs[x] == "i64"]
        if any(not -(1 << 40) < e[x] < 1 << 40 for x in big for e in envs) and d != 0: return None
        text = f"i64({v}) < i64({w})" if d == 0 else f"i64({v}) - i64({w}) < {d}"
        return i, text, lambda e: e[v] - e[w] < d

def render(body, i=None, text=""):
    out = []
    for l in body.split("\n"):
        if l.startswith("@"): l = f"prove {text};" if l == f"@{i}@" else ""
        out.append(l)
    return "\n".join(out)
def check(src):
    with tempfile.TemporaryDirectory() as d:
        f = os.path.join(d, "f.opt"); open(f, "w").write(src)
        c = subprocess.run([OPT, "check", f, "--json"], capture_output=True, text=True, timeout=120)
    return json.loads(c.stdout) if c.stdout else {"crash": c.stderr[-500:]}
def one(seed):
    """Returns (seed, statements tried, accepted false statements, problems)."""
    g = Gen(seed); head, body = g.function()
    lies = [l for l in (g.lie() for _ in range(COPIES)) if l] if g.seen else []
    if not lies: return seed, 0, [], None
    helpers = "\n".join(h[3] for h in HELP) + "\n"
    try: base = check(helpers + f"fn f{head} {{\n{render(body)}\n}}\n")
    except subprocess.TimeoutExpired: return seed, 0, [], "timeout"
    if "crash" in base: return seed, 0, [], base["crash"]
    if not base["ok"]:  # for example a comparison that cannot be checked at run time
        return seed, 0, [], None if base["errors"][0]["code"] in ("E-PROOF", "E-DEAD") else str(base["errors"][0])
    src, at = helpers, []
    for j, (i, t, _) in enumerate(lies):
        fn = f"fn f{j}{head} {{\n{render(body, i, t)}\n}}\n"
        start = src.count("\n"); line = start + 1 + next(n for n, l in enumerate(fn.split("\n")) if l.startswith("prove ")); at.append(line); src += fn
    try: res = check(src)
    except subprocess.TimeoutExpired: return seed, 0, [], "timeout"
    if "crash" in res: return seed, 0, [], res["crash"]
    bad = {e["line"] for e in res.get("errors", [])}
    return seed, len(lies), [(lies[j][1], line, src) for j, line in enumerate(at) if line not in bad], None
if __name__ == "__main__":
    from multiprocessing import Pool
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 2000; first = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    with Pool(os.cpu_count()) as pool: res = pool.map(one, range(first, first + n), chunksize=8)
    bad = [r for r in res if r[2]]; prob = [r for r in res if r[3]]
    for s, _, a, _ in bad[:5]: print(f"--- seed {s}: accepted `prove {a[0][0]}` at line {a[0][1]}, false in an execution")
    for s, _, _, p in prob[:5]: print(f"--- seed {s}: {p}")
    print(f"{n} functions ({sum(r[1] > 0 for r in res)} usable), {sum(r[1] for r in res)} false statements, {sum(len(r[2]) for r in res)} accepted, {len(prob)} problems")
    sys.exit(bool(bad or prob))

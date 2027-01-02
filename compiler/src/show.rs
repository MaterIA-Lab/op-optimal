//! Prints the syntax tree as a program that parses back to the same tree.
use crate::ast::*;

fn op(o: BinOp) -> (&'static str, u8) {
    use BinOp::*;
    match o {
        LOr => ("||", 0), LAnd => ("&&", 1), Lt => ("<", 2), Le => ("<=", 2), Gt => (">", 2), Ge => (">=", 2), Eq => ("==", 2), Ne => ("!=", 2),
        Or => ("|", 3), Xor => ("^", 4), And => ("&", 5), Shl => ("<<", 6), Shr => (">>", 6),
        Add => ("+", 7), Sub => ("-", 7), AddW => ("+%", 7), SubW => ("-%", 7), AddR => ("+~", 7),
        Mul => ("*", 8), Div => ("/", 8), Rem => ("%", 8), MulW => ("*%", 8), MulR => ("*~", 8),
    }
}
pub fn expr(e: &Expr) -> String { at(e, 0) }
fn list(v: &[Expr]) -> String { v.iter().map(expr).collect::<Vec<_>>().join(", ") }
/// `min` is the weakest operator that may stand here without parentheses.
fn at(e: &Expr, min: u8) -> String {
    match &e.k {
        EK::Int(v) if *v < 0 => format!("({v})"),
        EK::Int(v) => v.to_string(),
        EK::Float(v) if v.is_sign_negative() => format!("({v:?})"),
        EK::Float(v) => format!("{v:?}"),
        EK::Bool(v) => v.to_string(),
        EK::Str(s) => {
            let mut b = vec![];
            for &c in s { match c { b'\n' => b.extend(b"\\n"), b'\t' => b.extend(b"\\t"), 0 => b.extend(b"\\0"), b'\\' => b.extend(b"\\\\"), b'"' => b.extend(b"\\\""), c => b.push(c) } }
            format!("\"{}\"", String::from_utf8_lossy(&b))
        }
        EK::Var(n) => n.clone(),
        EK::Infer => "_".into(),
        EK::Neg(a) => format!("-({})", expr(a)),
        EK::Not(a) => format!("!({})", expr(a)),
        EK::Bin(o, a, b) => {
            let (s, l) = op(*o);
            // Comparisons do not chain, so neither side may be one.
            // Not needed by the parser: how shifts and bit operations bind is easy to misread.
            let side = |x: &Expr, m: u8| match &x.k { EK::Bin(p, ..) if (3..7).contains(&l) && p != o => format!("({})", expr(x)), _ => at(x, m) };
            let t = format!("{} {s} {}", side(a, l + (l == 2) as u8), side(b, l + 1));
            if l < min { format!("({t})") } else { t }
        }
        EK::Cast(p, w, a) => format!("{}{}({})", p.name(), if *w { "%" } else { "" }, expr(a)),
        EK::Index(n, i) => format!("{n}[{}]", expr(i)),
        EK::Call(n, a) => format!("{n}({})", list(a)),
        EK::Ref(m, n) => format!("&{}{n}", if *m { "mut " } else { "" }),
    }
}
pub fn sty(t: &STy) -> String {
    let side = |e: &Option<Expr>| e.as_ref().map_or(String::new(), expr);
    if t.lo.is_none() && t.hi.is_none() { t.p.name().into() } else { format!("{}{{{}..{}}}", t.p.name(), side(&t.lo), side(&t.hi)) }
}
pub fn block(b: &[Stmt], depth: usize, out: &mut String) {
    let pad = "    ".repeat(depth);
    let invs = |v: &[Expr]| if v.is_empty() { String::new() } else { format!(" invariant {}", list(v)) };
    for s in b {
        *out += &pad;
        let mut nest = |head: String, b: &[Stmt]| { *out += &format!("{head} {{\n"); block(b, depth + 1, out); *out += &format!("{pad}}}"); };
        match &s.k {
            SK::Let { name, mutable, ty, init } => *out += &format!("{} {name}{} = {};", if *mutable { "var" } else { "let" }, ty.as_ref().map_or(String::new(), |t| format!(": {}", sty(t))), expr(init)),
            SK::Alloc { name, elem, len } => *out += &format!("let {name} = alloc [{}; {}];", sty(elem), expr(len)),
            SK::Assign(n, e) => *out += &format!("{n} = {};", expr(e)),
            SK::Store(n, i, e) => *out += &format!("{n}[{}] = {};", expr(i), expr(e)),
            SK::If(c, a, b) => { nest(format!("if {}", expr(c)), a); if !b.is_empty() { nest(" else".into(), b); } }
            SK::While(c, inv, b) => nest(format!("while {}{}", expr(c), invs(inv)), b),
            SK::For { var, lo, hi, inv, body } => nest(format!("for {var} in {}..{}{}", expr(lo), expr(hi), invs(inv)), body),
            SK::Region(b) => nest("region".into(), b),
            SK::Return(e) => *out += &e.as_ref().map_or("return;".into(), |e| format!("return {};", expr(e))),
            SK::Break => *out += "break;",
            SK::Continue => *out += "continue;",
            SK::Check(e) => *out += &format!("check {};", expr(e)),
            SK::Prove(e) => *out += &format!("prove {};", expr(e)),
            SK::Expr(e) => *out += &format!("{};", expr(e)),
        }
        *out += "\n";
    }
}
pub fn func(f: &Fn) -> String {
    let ps: Vec<String> = f.params.iter().map(|(n, t)| match t {
        Ty::S(t) => format!("{n}: {}", sty(t)),
        Ty::Arr { mutable, elem, len } => format!("{n}: &{}[{}; {}]", if *mutable { "mut " } else { "" }, sty(elem), expr(len)),
    }).collect();
    let mut s = format!("fn {}({})", f.name, ps.join(", "));
    if let Some(t) = &f.ret { s += &format!(" -> {}", sty(t)); }
    if !f.effects.is_empty() { s += &format!(" effects {}", f.effects.join(", ")); }
    if !f.requires.is_empty() { s += &format!(" requires {}", list(&f.requires)); }
    if !f.ensures.is_empty() { s += &format!(" ensures {}", list(&f.ensures)); }
    s += " {\n"; block(&f.body, 1, &mut s); s + "}\n"
}
/// Everything but the core library.
pub fn program(p: &Program) -> String {
    let mut s = String::new();
    for (n, t, v) in &p.consts { s += &format!("const {n}: {} = {};\n", t.name(), expr(v)); }
    for f in p.fns.iter().filter(|f| !f.std) { s += "\n"; s += &func(f); }
    s
}

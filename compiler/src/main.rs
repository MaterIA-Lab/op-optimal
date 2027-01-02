//! Command line driver. Every command has a machine-readable form (`--json`).
mod ast; mod carry; mod cases; mod chains; mod elf; mod flatten; mod fuse; mod handback; mod ir; mod kernel; mod opt; mod parse; mod prove; mod regcheck; mod sema; mod show; mod skip; mod vec; mod wasm; mod x64;
use ast::Diag;
use std::process::exit;

const STD: &str = include_str!("../../std/core.opt");
const HELP: &str = "optimal: compiler for the Optimal language (stage 0)

  optimal build FILE.opt [-o OUT] [--json]   compile to a static Linux x86-64 executable
  optimal build FILE.opt --target=wasm32     compile to a WebAssembly module, FILE.wasm
  optimal run   FILE.opt                     compile and run (x86-64 only)
  optimal check FILE.opt [--json]            type-check and prove; report the pending checks
  optimal ir    FILE.opt                     print the optimised intermediate representation
  optimal fuse  FILE.opt [--json]            print the program after joining loops over rows, as a program, with what was
                                             joined, what was proved for it, and why the rest was not

  --no-vec   disable the loop vectoriser (for measurements and for finding compiler bugs)
  --no-fuse  do not join loops over rows (the same)
  --stress-alloc=N   place values in registers and memory at random, from seed N (for finding compiler bugs)
  --all-branches     compute both sides of every `if` in a loop where that is safe, and jump over work that no element of a
                     vector needs, even if it is slower (for finding compiler bugs)
  --hand-back=N      WebAssembly: loops of functions that run a few times hand back after 1, 2, 4, ... turns, and one that
                     hands back after N or more counts as long (for finding compiler bugs). `A,B,C`: after A, 2A, 4A,
                     ... turns, and long are B turns, or C of a loop with loops inside. `never`: they stay where they
                     are (for measurements)
";
fn js(s: &str) -> String { let mut o = String::from("\""); for c in s.chars() { match c { '"' => o += "\\\"", '\\' => o += "\\\\", '\n' => o += "\\n", c if (c as u32) < 32 => o += &format!("\\u{:04x}", c as u32), c => o.push(c) } } o + "\"" }

fn fail(file: &str, ds: &[Diag], json: bool) -> ! {
    if json {
        let v: Vec<String> = ds.iter().map(|d| format!("{{\"code\":{},\"file\":{},\"line\":{},\"col\":{},\"message\":{},\"notes\":[{}]}}", js(d.code), js(file), d.pos.line, d.pos.col, js(&d.msg), d.notes.iter().map(|n| js(n)).collect::<Vec<_>>().join(","))).collect();
        println!("{{\"ok\":false,\"errors\":[{}]}}", v.join(","));
    } else { for d in ds { eprintln!("{file}:{}:{}: {}: {}", d.pos.line, d.pos.col, d.code, d.msg); for n in &d.notes { eprintln!("    {n}"); } } }
    exit(1)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    let pos: Vec<&String> = { let mut v = vec![]; let mut i = 0; while i < args.len() { if args[i] == "-o" { i += 2; continue; } if !args[i].starts_with("--") { v.push(&args[i]); } i += 1; } v };
    if pos.len() != 2 || !["build", "run", "check", "ir", "fuse"].contains(&pos[0].as_str()) { eprint!("{HELP}"); exit(2); }
    let (cmd, file) = (pos[0].as_str(), pos[1].as_str());
    let wasm = match args.iter().rev().find_map(|a| a.strip_prefix("--target=")) { None | Some("x86-64") => false, Some("wasm32") => true, Some(t) => { eprintln!("unknown target `{t}`: the targets are `x86-64` (the default) and `wasm32`"); exit(2) } };
    if wasm && cmd == "run" { eprintln!("`run` only runs x86-64 programs. Use `optimal build {file} --target=wasm32`, then `node web/run.mjs` with the module it writes"); exit(2) }
    let src = std::fs::read_to_string(file).unwrap_or_else(|e| { eprintln!("{file}: {e}"); exit(2) });
    let mut prog = ast::Program::default();
    if let Err(d) = parse::Parser::parse(STD, true, &mut prog) { fail("std/core.opt", &[d], json); }
    if let Err(d) = parse::Parser::parse(&src, false, &mut prog) { fail(file, &[d], json); }
    if let Err(e) = sema::fold_consts(&mut prog) { fail(file, &e, json); }
    let mut m = sema::lower(&prog).unwrap_or_else(|e| fail(file, &e, json));
    let first = std::mem::take(&mut m.report);
    let has = |o: &str| args.iter().any(|a| a == o);
    let report = |sep: &str| {
        let mut out = vec![];
        for r in first.iter().filter(|r| !r.std) {
            if json { out.push(format!("{{\"name\":{},\"proved\":{},\"trivial\":{},\"pending\":[{}]}}", js(&r.name), r.proved, r.trivial, r.pending.iter().map(|(p, w)| format!("{{\"line\":{},\"col\":{},\"what\":{}}}", p.line, p.col, js(w))).collect::<Vec<_>>().join(","))); }
            else { out.push(format!("{:<20} {:>4} proved  {:>4} trivial  {:>4} checked at run time", r.name, r.proved, r.trivial, r.pending.len())); for (p, w) in &r.pending { out.push(format!("    {}:{}: {w}", p.line, p.col)); } }
        }
        out.join(sep)
    };
    if cmd == "check" { if json { println!("{{\"ok\":true,\"functions\":[{}]}}", report(",")); } else { println!("{}", report("\n")); } return; }
    // The report is about the program as written; what is built is the one with its loops joined.
    let (joined, notes) = if has("--no-fuse") { (prog.clone(), vec![]) } else { fuse::run(&prog, &first) };
    if cmd == "fuse" {
        if json {
            let v: Vec<String> = notes.iter().map(|n| format!("{{\"function\":{},\"line\":{},\"col\":{},\"joined\":{},\"notes\":[{}]}}", js(&n.func), n.pos.line, n.pos.col, n.joined, n.lines.iter().map(|l| js(l)).collect::<Vec<_>>().join(","))).collect();
            println!("{{\"ok\":true,\"loops\":[{}],\"program\":{}}}", v.join(","), js(&show::program(&joined)));
        } else {
            for n in &notes { println!("// {file}:{}:{}: in `{}`", n.pos.line, n.pos.col, n.func); for l in &n.lines { println!("//     {l}"); } }
            if notes.is_empty() { println!("// {file}: no loops over rows follow each other and share an array"); }
            print!("{}", show::program(&joined));
        }
        return;
    }
    if notes.iter().any(|n| n.joined) { if let Ok(j) = sema::lower(&joined) { m = j; } }
    let main = prog.fns.iter().position(|f| f.name == "main" && !f.std);
    let Some(main) = main else { fail(file, &[Diag { code: "E-MAIN", pos: ast::Pos { line: 1, col: 1 }, msg: "no `main` function".into(), notes: vec![] }], json) };
    let mf = &prog.fns[main];
    if !mf.params.is_empty() || !mf.requires.is_empty() || mf.ret.as_ref().is_none_or(|t| t.p != ast::P::I32) { fail(file, &[Diag { code: "E-MAIN", pos: mf.pos, msg: "`main` must be `fn main() -> i32` without `requires`".into(), notes: vec![] }], json); }
    for f in &mut m.fns { f.engine = wasm; }
    // With `--hand-back=N` every loop hands back at once, and one that goes over N turns is long.
    let pace = match args.iter().find_map(|a| a.strip_prefix("--hand-back=")) {
        None => Some(handback::PACE),
        Some("never") => None,
        Some(n) => match n.split(',').map(|x| x.parse().ok().filter(|x| *x > 0)).collect::<Option<Vec<i64>>>().as_deref() {
            Some(&[n]) => Some(handback::Pace { start: 1, long: n, long_nest: n }),
            Some(&[start, long, long_nest]) => Some(handback::Pace { start, long, long_nest }),
            _ => { eprint!("{HELP}"); exit(2) }
        },
    };
    opt::run(&mut m.fns, &mut m.strs, !has("--no-vec"), has("--all-branches"), pace.filter(|_| wasm));
    if cmd == "ir" { for f in &m.fns { if !matches!(f.blocks[0].term, ir::Term::Dead) { print!("{}", f.dump()); } } return; }
    let msgs: Vec<String> = m.traps.iter().map(|t| format!("trap: {} failed at {}:{}:{}\n", t.what, if t.std { "std/core.opt" } else { file }, t.pos.line, t.pos.col)).collect();
    let stress = args.iter().find_map(|a| a.strip_prefix("--stress-alloc=")).map_or(0, |n| n.parse().unwrap_or_else(|_| { eprint!("{HELP}"); exit(2) }));
    // Never write a program that the checker rejects.
    let img = if wasm { wasm::module(&m.fns, main, &msgs, &m.strs) } else { x64::module(&m.fns, main, &msgs, &m.strs, stress).map(|c| elf::image(&c)) }
        .unwrap_or_else(|e| fail(file, &[Diag { code: "E-INTERNAL", pos: ast::Pos { line: 1, col: 1 }, msg: format!("compiler bug, nothing was written: {e}"), notes: vec![] }], json));
    let out = args.iter().position(|a| a == "-o").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| if cmd == "run" { format!("{}/optimal-run-{}", std::env::temp_dir().display(), std::process::id()) } else { format!("{}{}", file.trim_end_matches(".opt"), if wasm { ".wasm" } else { "" }) });
    use std::os::unix::fs::PermissionsExt;
    if let Err(e) = std::fs::write(&out, &img).and_then(|_| std::fs::set_permissions(&out, std::fs::Permissions::from_mode(if wasm { 0o644 } else { 0o755 }))) { eprintln!("{out}: {e}"); exit(2); }
    if cmd == "run" {
        let st = std::process::Command::new(&out).status(); let _ = std::fs::remove_file(&out);
        use std::os::unix::process::ExitStatusExt;
        match st { Ok(s) => exit(s.code().unwrap_or_else(|| { eprintln!("killed by signal {}", s.signal().unwrap_or(0)); 128 })), Err(e) => { eprintln!("{e}"); exit(2) } }
    }
    if json { println!("{{\"ok\":true,\"output\":{},\"bytes\":{},\"functions\":[{}]}}", js(&out), img.len(), report(",")); }
}

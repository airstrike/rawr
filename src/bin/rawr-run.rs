use rawr_runtime::{Engine, EvalAltResult, Position};

use rawr::package::Compiler;
use std::{env, fs::File, io::Read, path::Path, process::exit};

fn eprint_error(input: &str, mut err: EvalAltResult) {
    fn eprint_line(lines: &[&str], pos: Position, err_msg: &str) {
        let line = pos.line().unwrap_or(0);
        let Some(text) = line.checked_sub(1).and_then(|index| lines.get(index)) else {
            // A position outside the script: the message alone.
            eprintln!("{err_msg} ({pos})");
            return;
        };
        let line_no = format!("{line}: ");

        eprintln!("{line_no}{text}");

        for (i, err_line) in err_msg.to_string().lines().enumerate() {
            // Display position marker
            eprintln!(
                "{0:>1$}{err_line}",
                if i > 0 { "| " } else { "^ " },
                line_no.len() + pos.position().unwrap_or(1) + 1,
            );
        }
        eprintln!();
    }

    // Do not use `line` because it "eats" the last empty line if the script ends with a newline.
    let lines: Vec<_> = input.split('\n').collect();

    // Print error
    let pos = err.take_position();

    if pos.is_none() {
        // No position
        eprintln!("{err}");
    } else {
        // Specific position
        eprint_line(&lines, pos, &err.to_string())
    }
}

fn main() {
    let mut contents = String::new();
    let mut failed = false;

    for filename in env::args().skip(1) {
        let filename = match Path::new(&filename).canonicalize() {
            Err(err) => {
                eprintln!("Error script file path: {filename}\n{err}");
                exit(1);
            }
            Ok(f) => match f.strip_prefix(std::env::current_dir().unwrap().canonicalize().unwrap())
            {
                Ok(f) => f.into(),
                _ => f,
            },
        };

        // Initialize scripting engine
        #[allow(unused_mut)]
        let mut engine = Engine::new();

        engine.set_optimization_level(rawr_runtime::OptimizationLevel::Simple);

        let mut f = match File::open(&filename) {
            Err(err) => {
                eprintln!(
                    "Error reading script file: {}\n{}",
                    filename.to_string_lossy(),
                    err
                );
                exit(1);
            }
            Ok(f) => f,
        };

        contents.clear();

        if let Err(err) = f.read_to_string(&mut contents) {
            eprintln!(
                "Error reading script file: {}\n{}",
                filename.to_string_lossy(),
                err
            );
            exit(1);
        }

        let contents = if contents.starts_with("#!") {
            // Skip shebang
            &contents[contents.find('\n').unwrap_or(0)..]
        } else {
            &contents[..]
        };

        let banner = || {
            let filename = filename.to_string_lossy();

            eprintln!("{:=<1$}", "", filename.len());
            eprintln!("{filename}");
            eprintln!("{:=<1$}", "", filename.len());
            eprintln!();
        };
        let mut ast = match Compiler::new(&engine).compile(contents) {
            Ok(ast) => ast,
            Err(error) => {
                // A compile error prints as rustc prints it, its source line included.
                banner();
                eprintln!("{error}");
                failed = true;
                continue;
            }
        };
        ast.set_source(filename.to_string_lossy().to_string());
        if let Err(err) = engine.run_ast(&ast) {
            banner();
            eprint_error(contents, *err);
            failed = true;
        }
    }

    if failed {
        exit(1);
    }
}

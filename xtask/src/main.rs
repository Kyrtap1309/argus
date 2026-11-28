//! `cargo xtask` entry point.

use std::process::ExitCode;

use cargo_metadata::MetadataCommand;
use xtask::{RULES, check, internal_graph};

const USAGE: &str = "usage: cargo xtask check-deps";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd] if cmd == "check-deps" => check_deps(),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn check_deps() -> ExitCode {
    let meta = match MetadataCommand::new().no_deps().exec() {
        Ok(meta) => meta,
        Err(err) => {
            eprintln!("error: cannot read cargo metadata: {err}");
            return ExitCode::FAILURE;
        }
    };
    let (members, edges) = internal_graph(&meta);
    let violations = check(&members, &edges, RULES);
    if violations.is_empty() {
        println!("dependency rule: OK ({} crates checked)", members.len());
        ExitCode::SUCCESS
    } else {
        for v in &violations {
            eprintln!("{v}");
        }
        ExitCode::FAILURE
    }
}

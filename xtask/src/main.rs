//! `cargo xtask` entry point.

use std::ffi::OsString;
use std::process::ExitCode;

use cargo_metadata::MetadataCommand;
use xtask::{RULES, TOOLING, check, internal_graph};

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  check-deps [--manifest-path <Cargo.toml>]
      check the crate dependency rule (ADR 0010)";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let args: Vec<&str> = args.iter().map(|a| a.to_str().unwrap_or("?")).collect();
    match args.as_slice() {
        ["check-deps"] => check_deps(None),
        ["check-deps", "--manifest-path", path] => check_deps(Some(path)),
        ["-h" | "--help" | "help"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        [] => usage_error("missing command"),
        [cmd, ..] if *cmd != "check-deps" => usage_error(&format!("unknown command '{cmd}'")),
        _ => usage_error("invalid arguments to check-deps"),
    }
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("error: {message}\n\n{USAGE}");
    ExitCode::from(2)
}

fn check_deps(manifest_path: Option<&str>) -> ExitCode {
    let mut cmd = MetadataCommand::new();
    if let Some(path) = manifest_path {
        cmd.manifest_path(path);
    }
    let meta = match cmd.no_deps().exec() {
        Ok(meta) => meta,
        Err(err) => {
            eprintln!("error: cannot read cargo metadata: {err}");
            return ExitCode::FAILURE;
        }
    };
    let graph = internal_graph(&meta, TOOLING);
    let violations = check(&graph, RULES);
    if violations.is_empty() {
        println!(
            "dependency rule: OK ({} crates checked)",
            graph.members.len()
        );
        return ExitCode::SUCCESS;
    }
    for v in &violations {
        eprintln!("error: {v}");
    }
    let n = violations.len();
    let noun = if n == 1 { "violation" } else { "violations" };
    eprintln!("{n} {noun}; rules: xtask/src/rules.rs (spec §3.1)");
    ExitCode::FAILURE
}

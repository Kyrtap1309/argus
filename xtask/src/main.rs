//! `cargo xtask` entry point.

use std::path::Path;
use std::process::ExitCode;

use cargo_metadata::MetadataCommand;
use clap::Parser as _;
use xtask::cli::{Cli, Command};
use xtask::{RULES, TOOLING, bench_gate, check, internal_graph, pass_loss};

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::CheckDeps { manifest_path } => check_deps(manifest_path.as_deref()),
        Command::BenchGate(options) => report(bench_gate::run(&options)),
        Command::PassLoss(options) => report(pass_loss::run(&options)),
    }
}

fn report(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn check_deps(manifest_path: Option<&Path>) -> ExitCode {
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

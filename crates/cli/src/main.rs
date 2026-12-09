use std::io;
use std::process::ExitCode;

use task_stack_cli::{extract_db_flag, run};
use task_stack_core::Store;
use task_stack_providers::default_registry;

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let (db_flag, args) = match extract_db_flag(&raw_args) {
        Ok(parsed) => parsed,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };

    let db_override = db_flag.or_else(|| std::env::var("TASK_STACK_DB").ok());
    let mut store = match db_override {
        Some(path) => Store::open(path),
        None => Store::open_default(),
    }
    .unwrap_or_else(|e| {
        eprintln!("error: failed to open database: {e}");
        std::process::exit(1);
    });

    let registry = default_registry();
    let mut stdout = io::stdout();
    match run(&args, &mut store, &registry, &mut stdout) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

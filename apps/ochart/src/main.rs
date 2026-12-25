//! OChart command-line entry point for the M0 placeholder fetch command.

use std::process::ExitCode;

use ochart::cli::{self, Command, FetchArgs};
use ochart::fetch::{fetch_placeholder, render_csv};

fn main() -> ExitCode {
    match run(std::env::args().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("ochart: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: impl IntoIterator<Item = String>) -> Result<(), String> {
    match cli::parse_args(args).map_err(|error| error.to_string())? {
        Command::Help => {
            print!("{}", cli::help_text());
            Ok(())
        }
        Command::Fetch(args) => run_fetch(&args),
    }
}

fn run_fetch(args: &FetchArgs) -> Result<(), String> {
    if args.source() != "placeholder" {
        return Err(format!(
            "unsupported source '{}'; only 'placeholder' is available in M0",
            args.source()
        ));
    }
    let outcome = fetch_placeholder(args.series().clone(), args.bars(), args.end_time())
        .map_err(|error| format!("fetch failed: {error}"))?;
    print!("{}", render_csv(&outcome));
    Ok(())
}

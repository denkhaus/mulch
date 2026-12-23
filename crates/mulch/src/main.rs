//! Binary entry point: argument parsing, command dispatch, exit codes.
//!
//! The format core lives in the library crate; this binary owns only
//! the command surface (`mulch-da8b` parity slice, reference `ml`
//! 0.10.7). Help honesty: the command tree lists ONLY implemented
//! commands.

mod argv;
mod cli;
mod commands;
mod output;

use std::process::ExitCode;

use clap::CommandFactory as _;
use cli::Cli;

fn main() -> ExitCode {
    let started = std::time::Instant::now();
    // The one parse step (augment from the store's registry, parse,
    // derive the args, carry in the dynamic flags, annotate the
    // ambiguity rule — mulch-29cf) lives in [`argv`].
    let cli = match argv::parse() {
        Ok(cli) => cli,
        Err(code) => return code,
    };
    let Some(command) = cli.command.as_ref() else {
        if cli.version {
            #[allow(clippy::print_stdout, reason = "version renders on stdout")]
            {
                println!(env!("CARGO_PKG_VERSION"));
            }
            return ExitCode::SUCCESS;
        }
        // The reference's no-args contract: full help on stderr, exit 1.
        #[allow(clippy::print_stderr, reason = "help renders on stderr here")]
        {
            eprintln!("{}", Cli::command().render_help());
        }
        return ExitCode::from(output::EXIT_ERROR);
    };
    if cli.version {
        // The reference prints the bare version value (our version
        // value itself is a documented deviation).
        #[allow(clippy::print_stdout, reason = "version renders on stdout")]
        {
            println!(env!("CARGO_PKG_VERSION"));
        }
        return ExitCode::SUCCESS;
    }
    let timing = cli.opts.timing;

    let outcome = commands::dispatch(&cli.opts, command);
    if timing {
        report_timing(started);
    }
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            output::render_failure(&failure, cli.opts.json);
            ExitCode::from(failure.code)
        }
    }
}

/// Prints the reference's `Done in Nms` timing line to stderr.
#[allow(clippy::print_stderr, reason = "timing contract renders on stderr")]
fn report_timing(started: std::time::Instant) {
    let millis = started.elapsed().as_millis();
    eprintln!("Done in {millis}ms");
}

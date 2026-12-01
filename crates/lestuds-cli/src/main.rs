//! The `lestuds` command-line interface.

#![allow(clippy::print_stdout, clippy::print_stderr)] // CLI output

mod api_client;
mod commands;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use lestuds_store::paths;

/// Capture and get through things worth learning.
#[derive(Debug, Parser)]
#[command(name = "lestuds", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// The top-level subcommands.
#[derive(Debug, Subcommand)]
enum Command {
    /// Capture a URL into the inbox or a section.
    Add(commands::add::AddArgs),
    /// Trigger a section's refresh command and wait for its proposals.
    Suggest(commands::suggest::SuggestArgs),
    /// Trigger a section's audit command and wait for its verdicts.
    Audit(commands::audit::AuditArgs),
    /// Back up the database into `<home>/backups`.
    Backup(commands::backup::BackupArgs),
    /// Export the library as versioned JSON or a Markdown directory.
    Export(commands::export::ExportArgs),
    /// Show items, newest first.
    List(commands::list::ListArgs),
    /// Full-text search over titles and bodies.
    Search(commands::search::SearchArgs),
    /// Move an inbox item into a section lane.
    Triage(commands::triage::TriageArgs),
    /// Host the loopback API and extraction worker headlessly.
    Serve(commands::serve::ServeArgs),
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(1)
        }
    }
}

fn run() -> anyhow::Result<ExitCode> {
    let cli = Cli::parse();
    match cli.command {
        Command::Add(args) => commands::add::run(&args),
        Command::Suggest(args) => commands::suggest::run(&args),
        Command::Audit(args) => commands::audit::run(&args),
        Command::Backup(args) => commands::backup::run(&args),
        Command::Export(args) => commands::export::run(&args),
        Command::List(args) => commands::list::run(&args),
        Command::Search(args) => commands::search::run(&args),
        Command::Triage(args) => commands::triage::run(&args),
        Command::Serve(args) => commands::serve::run(&args),
    }
}

//! The `export` subcommand: versioned JSON or a Markdown directory.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context};
use lestuds_store::{local_now, paths, ExportOptions, ExportSummary, Store};

/// Arguments for `lestuds export`.
#[derive(Debug, clap::Args)]
pub struct ExportArgs {
    /// Write a single versioned JSON document to this file (parent must exist).
    #[arg(long, value_name = "FILE")]
    pub json: Option<PathBuf>,
    /// Write one Markdown file per item into this directory.
    #[arg(long, value_name = "DIR")]
    pub markdown: Option<PathBuf>,
    /// Include stored HTML and text in the JSON export (JSON only).
    #[arg(long)]
    pub include_text: bool,
}

/// Where an export should be written.
enum Destination<'a> {
    Json(&'a Path),
    Markdown(&'a Path),
}

/// Run `lestuds export`, returning the process exit code.
///
/// Exactly one of `--json <file>` and `--markdown <dir>` is required.
/// `--include-text` is accepted only with `--json`. The command reads the store
/// directly (no server) and prints a one-line summary of what was written.
///
/// # Errors
///
/// Returns an error for invalid flag combinations or any storage failure while
/// opening, migrating or exporting. The top-level handler prints it and exits 1.
pub fn run(args: &ExportArgs) -> anyhow::Result<ExitCode> {
    let destination = match (&args.json, &args.markdown) {
        (Some(path), None) => Destination::Json(path),
        (None, Some(dir)) => {
            if args.include_text {
                bail!("--include-text is only valid with --json <file>");
            }
            Destination::Markdown(dir)
        }
        _ => bail!("choose exactly one of --json <file> or --markdown <dir>"),
    };

    let home = paths::resolve_home().context("resolve the lestuds data directory")?;
    let mut store = Store::open(&paths::database_path(&home)).context("open the database")?;
    store.migrate().context("migrate the database")?;

    let options = ExportOptions {
        include_text: args.include_text,
    };
    let now = local_now();
    let summary = match destination {
        Destination::Json(path) => store
            .export_json(path, options, now)
            .context("export JSON")?,
        Destination::Markdown(dir) => store
            .export_markdown(dir, options, now)
            .context("export Markdown")?,
    };
    let destination = match destination {
        Destination::Json(path) => path.display().to_string(),
        Destination::Markdown(dir) => dir.display().to_string(),
    };

    print_summary(&summary, &destination);
    Ok(ExitCode::SUCCESS)
}

/// Print the exported counts and destination on one line.
fn print_summary(summary: &ExportSummary, destination: &str) {
    println!(
        "exported {} items, {} sections, {} files to {destination}",
        summary.items, summary.sections, summary.files
    );
}

//! The `suggest` subcommand: trigger a section's refresh command and wait.
//!
//! Freshness commands run only inside the API host, so this command always
//! requires a running `lestuds` app or `lestuds serve`. It never executes a
//! configured command directly when the API is unreachable.

use std::process::ExitCode;

use anyhow::Context as _;
use lestuds_store::{RunKind, RunStatus};

use crate::{
    api_client::{ApiClient, ApiClientError, CliTransport, Run},
    commands::resolve_section,
    paths,
};

/// Arguments for `lestuds suggest`.
#[derive(Debug, clap::Args)]
pub struct SuggestArgs {
    /// The section to refresh, matched case-insensitively by name.
    pub section: String,
}

/// Run `lestuds suggest`, returning the process exit code.
///
/// # Errors
///
/// Returns an error when no API answers, the section is unknown, the API refuses
/// the trigger, or the run fails or exceeds its polling deadline.
pub fn run(args: &SuggestArgs) -> anyhow::Result<ExitCode> {
    run_kind(RunKind::Refresh, &args.section)
}

/// Trigger `kind` for the named section, poll it and print the outcome.
pub fn run_kind(kind: RunKind, name: &str) -> anyhow::Result<ExitCode> {
    let home = paths::resolve_home()?;
    let client = require_api(&home)?;

    let sections = client.sections().context("load sections")?;
    let section = resolve_section(&sections, name).ok_or_else(|| {
        let available = if sections.is_empty() {
            "none".to_string()
        } else {
            sections
                .iter()
                .map(|section| section.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        anyhow::anyhow!("unknown section: {} (available: {available})", name.trim())
    })?;

    let run = match client.trigger_run(kind, section) {
        Ok(run) => run,
        Err(ApiClientError::Api {
            status: 409,
            message,
            ..
        }) => anyhow::bail!("{message}"),
        Err(error) => return Err(error).context("trigger the section command"),
    };

    let run = client.wait_for_run(run).context("wait for the run")?;
    print_outcome(&run);
    Ok(exit_code(run.status))
}

/// Refuse direct execution: these commands need the API that owns the runs.
fn require_api(home: &std::path::Path) -> anyhow::Result<ApiClient> {
    match CliTransport::select(home)? {
        CliTransport::Http(client) => Ok(client),
        CliTransport::Direct => {
            anyhow::bail!("the local API is unreachable; start lestuds or lestuds serve")
        }
    }
}

/// Print the terminal run line, and the bounded log tail when the run failed.
fn print_outcome(run: &Run) {
    println!(
        "run {}: {} ({} proposals)",
        run.id,
        status_name(run.status),
        run.proposal_count
    );
    if run.status == RunStatus::Failed {
        if let Some(log) = run.log_excerpt.as_deref().filter(|log| !log.is_empty()) {
            eprintln!("{log}");
        }
    }
}

const fn status_name(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Running => "running",
        RunStatus::Finished => "finished",
        RunStatus::Failed => "failed",
    }
}

fn exit_code(status: RunStatus) -> ExitCode {
    match status {
        RunStatus::Finished => ExitCode::SUCCESS,
        RunStatus::Failed | RunStatus::Running => ExitCode::from(1),
    }
}

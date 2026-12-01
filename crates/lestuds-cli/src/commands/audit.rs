//! The `audit` subcommand: trigger a section's audit command and wait.

use std::process::ExitCode;

use lestuds_store::RunKind;

/// Arguments for `lestuds audit`.
#[derive(Debug, clap::Args)]
pub struct AuditArgs {
    /// The section to audit, matched case-insensitively by name.
    pub section: String,
}

/// Run `lestuds audit`, returning the process exit code.
///
/// # Errors
///
/// Returns an error when no API answers, the section is unknown, the API refuses
/// the trigger, or the run fails or exceeds its polling deadline.
pub fn run(args: &AuditArgs) -> anyhow::Result<ExitCode> {
    super::suggest::run_kind(RunKind::Audit, &args.section)
}

//! Command-line arguments.

use std::path::PathBuf;

use clap::{Args as ClapArgs, Parser, Subcommand};

#[derive(Debug, Clone, Parser)]
#[command(
    name = "coverage",
    about = "Report how much of a claimed population the observed records represent, and whether that is enough for the claim.",
    override_usage = "coverage <OBSERVED> --spec <SPEC> [OPTIONS]\n       coverage capabilities --json\n       coverage robot-docs guide\n       coverage witness <query|last|count> [OPTIONS]\n       coverage doctor [health|capabilities|triage|robot-docs] [--json]",
    after_help = "Exit codes: 0 ADEQUATE, 1 PARTIAL or INADEQUATE, 2 refusal or usage error.\nWith no --universe and no declared total the universe is reported as UNKNOWN_UNIVERSE; coverage never assumes 100%.",
    subcommand_negates_reqs = true,
    disable_version_flag = true
)]
pub struct Args {
    /// Observed table or verified PACK_DIR#MEMBER (append #Sheet to workbooks).
    #[arg(value_name = "OBSERVED")]
    pub observed: Option<PathBuf>,

    /// Coverage specification file (coverage.spec.v0 YAML).
    #[arg(long, value_name = "PATH")]
    pub spec: Option<PathBuf>,

    /// Entity key column(s), comma-separated (overrides the spec).
    #[arg(long, value_name = "COL[,COL...]", value_delimiter = ',')]
    pub key: Vec<String>,

    /// Column holding the value the claim is about (overrides the spec).
    #[arg(long, value_name = "COL")]
    pub value: Option<String>,

    /// Weight or balance column, for mass coverage and n_eff (overrides the spec).
    #[arg(long, value_name = "COL")]
    pub weight: Option<String>,

    /// Signed decimal column for reconciliation against a declared total.
    #[arg(long, value_name = "COL")]
    pub sum_column: Option<String>,

    /// A claimed universe roster, as NAME=PATH. Repeat to bind several.
    #[arg(long, value_name = "NAME=PATH")]
    pub universe: Vec<String>,

    /// Universe key(s), as COL[,COL...] fallback or NAME=COL[,COL...] per roster.
    #[arg(long, value_name = "[NAME=]COL[,COL...]")]
    pub universe_key: Vec<String>,

    /// Declared aggregate total to reconcile against the sum column or weights.
    #[arg(long, value_name = "DECIMAL", allow_hyphen_values = true)]
    pub declared_total: Option<String>,

    /// File or verified pack member carrying the declared total.
    #[arg(long, value_name = "PATH")]
    pub declared: Option<PathBuf>,

    /// Declared total field (JSON key, JSON Pointer, or table column).
    #[arg(long, value_name = "FIELD")]
    pub declared_field: Option<String>,

    /// Select exactly one declared table row by matching COL=VALUE.
    #[arg(long, value_name = "COL=VALUE")]
    pub declared_row: Option<String>,

    /// Column holding origin source id(s), for n_indep (overrides the spec).
    #[arg(long, value_name = "COL")]
    pub origin_col: Option<String>,

    /// Read claim.v0 JSONL to resolve origin source ids for n_indep.
    #[arg(long, value_name = "JSONL")]
    pub decoding: Option<PathBuf>,

    /// Observed column whose bytes match the Decoding claim IDs (overrides the spec).
    #[arg(long, value_name = "COL")]
    pub decoding_claim_col: Option<String>,

    /// Column holding canon status: resolved, unresolved or ambiguous (overrides the spec).
    #[arg(long, value_name = "COL")]
    pub canon_status_col: Option<String>,

    /// Stratum column, for per-stratum coverage (overrides the spec).
    #[arg(long, value_name = "COL")]
    pub stratify_by: Option<String>,

    /// Limit each bound universe to this exact stratum value. Repeat to include more.
    #[arg(long, value_name = "VALUE")]
    pub stratum: Vec<String>,

    /// Verify the bound input files against a lock.v0 lockfile. Repeatable.
    #[arg(long, value_name = "LOCKFILE")]
    pub lock: Vec<PathBuf>,

    /// Force a CSV delimiter for every bound file (comma, tab, semicolon, pipe, caret, 0xNN, or one ASCII character).
    #[arg(long, value_name = "DELIM", value_parser = super::input::parse_delimiter)]
    pub delimiter: Option<u8>,

    /// Emit JSON output (single object).
    #[arg(long)]
    pub json: bool,

    /// Write the report to this file instead of stdout.
    #[arg(long, value_name = "PATH")]
    pub out: Option<PathBuf>,

    /// Most named keys to include in each sample list.
    #[arg(long, value_name = "N", default_value_t = 25)]
    pub sample_missing: usize,

    /// Suppress witness ledger recording.
    #[arg(long)]
    pub no_witness: bool,

    /// Print compiled operator.json and exit 0.
    #[arg(long)]
    pub describe: bool,

    /// Print JSON Schema for the coverage.report.v0 output format and exit 0.
    #[arg(long)]
    pub schema: bool,

    /// Print JSON Schema for the coverage.spec.v0 spec file and exit 0.
    #[arg(long)]
    pub input_schema: bool,

    /// Print version and exit 0.
    #[arg(long)]
    pub version: bool,

    /// Emit one-call machine triage for headless agents (alias of `doctor triage --json`).
    #[arg(long = "robot-triage")]
    pub robot_triage: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Query the witness ledger.
    Witness {
        #[command(subcommand)]
        action: WitnessAction,
    },
    /// Print the machine-readable capability contract.
    Capabilities(JsonFlag),
    /// Print the agent guide.
    RobotDocs {
        #[command(subcommand)]
        action: Option<RobotDocsAction>,
    },
    /// Read-only diagnostics.
    Doctor(DoctorArgs),
}

#[derive(Debug, Clone, ClapArgs)]
pub struct JsonFlag {
    /// Emit JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Subcommand)]
pub enum RobotDocsAction {
    /// The agent guide.
    Guide,
}

#[derive(Debug, Clone, ClapArgs)]
pub struct DoctorArgs {
    /// Alias of `doctor triage --json`.
    #[arg(long = "robot-triage")]
    pub robot_triage: bool,

    /// Emit JSON output.
    #[arg(long)]
    pub json: bool,

    /// Refuse safely; repair mode is not available in this release.
    #[arg(long, hide = true)]
    pub fix: bool,

    #[command(subcommand)]
    pub action: Option<DoctorAction>,
}

#[derive(Debug, Clone, Subcommand)]
pub enum DoctorAction {
    /// Health checks.
    Health(JsonFlag),
    /// Health checks plus the operator contract.
    Capabilities(JsonFlag),
    /// Health checks plus what to run next.
    Triage(JsonFlag),
    /// The agent guide.
    RobotDocs,
}

#[derive(Debug, Clone, Subcommand)]
pub enum WitnessAction {
    /// List matching records, newest first.
    Query(WitnessQueryArgs),
    /// Show the most recent record.
    Last(JsonFlag),
    /// Count matching records.
    Count(WitnessCountArgs),
}

#[derive(Debug, Clone, ClapArgs)]
pub struct WitnessFilter {
    /// Only records written by this tool.
    #[arg(long)]
    pub tool: Option<String>,
    /// Only records at or after this UTC timestamp (YYYY-MM-DDTHH:MM:SSZ).
    #[arg(long)]
    pub since: Option<String>,
    /// Only records at or before this UTC timestamp.
    #[arg(long)]
    pub until: Option<String>,
    /// Only records with this outcome.
    #[arg(long)]
    pub outcome: Option<String>,
    /// Only records with an input whose hash contains this text.
    #[arg(long)]
    pub input_hash: Option<String>,
}

#[derive(Debug, Clone, ClapArgs)]
pub struct WitnessQueryArgs {
    #[command(flatten)]
    pub filter: WitnessFilter,
    /// Most records to return.
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
    /// Emit JSON output.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, ClapArgs)]
pub struct WitnessCountArgs {
    #[command(flatten)]
    pub filter: WitnessFilter,
    /// Emit JSON output.
    #[arg(long)]
    pub json: bool,
}

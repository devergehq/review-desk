//! The command groups.
//!
//! One module per group, one variant in [`Command`] and one arm in [`run`]. A new group
//! is a three-line change in this file and a file of its own, which is what keeps two
//! sessions adding commands at the same time out of each other's way.

mod brief;
mod db;
mod draft;
mod evidence;
pub(crate) mod finding;
mod harvest;
pub(crate) mod layer;
pub(crate) mod message;
mod outcome;
pub(crate) mod post;
mod provenance;
mod repo;
pub(crate) mod review;
mod round;
pub(crate) mod rules;
mod serve;
pub(crate) mod work;

use clap::{Parser, Subcommand};

use crate::error::Result;
use crate::report::Report;

/// The whole command line.
#[derive(Debug, Parser)]
#[command(
    name = "review-desk",
    version,
    about = "The record of an agent-assisted code review."
)]
pub struct Cli {
    #[command(subcommand)]
    command: Command,

    /// Print one JSON document on standard output and nothing else.
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Inspect the database.
    Db {
        #[command(subcommand)]
        command: db::DbCommand,
    },
    /// Open, link and read a review.
    Review {
        #[command(subcommand)]
        command: review::ReviewCommand,
    },
    /// Store a review's brief and read its problem half. Confirming one is in the dashboard.
    Brief {
        #[command(subcommand)]
        command: brief::BriefCommand,
    },
    /// Record what one of a review's seven layers is doing.
    Layer {
        #[command(subcommand)]
        command: layer::LayerCommand,
    },
    /// Write the review draft, read its status, and report it posted.
    Draft {
        #[command(subcommand)]
        command: draft::DraftCommand,
    },
    /// What Review Desk is told about a repository: where its review screenshots go.
    Repo {
        #[command(subcommand)]
        command: repo::RepoCommand,
    },
    /// Record what the change did when it was run, and read it back.
    Evidence {
        #[command(subcommand)]
        command: evidence::EvidenceCommand,
    },
    /// Add findings, change what is to become of them, and search those of all reviews.
    Finding {
        #[command(subcommand)]
        command: finding::FindingCommand,
    },
    /// Record what became of a finding.
    Outcome {
        #[command(subcommand)]
        command: outcome::OutcomeCommand,
    },
    /// Record where the review's understanding came from: its sources, the ticket's
    /// criteria, the description lint's results and the per-file change map.
    Provenance {
        #[command(subcommand)]
        command: provenance::ProvenanceCommand,
    },
    /// Record what changed between two rounds, and read the rounds so far.
    Round {
        #[command(subcommand)]
        command: round::RoundCommand,
    },
    /// Read the rules in force.
    Rules {
        #[command(subcommand)]
        command: rules::RulesCommand,
    },
    /// Post the review the developer approved, through Review Desk, with its hidden tag.
    Post(post::PostArgs),
    /// Read the outcomes of posted reviews back from GitHub and record them.
    Harvest(harvest::HarvestArgs),
    /// Serve the JSON API and the dashboard on 127.0.0.1.
    Serve(serve::ServeArgs),
    /// Read the developer's messages on a review, and answer them.
    Message {
        #[command(subcommand)]
        command: message::MessageCommand,
    },
    /// Answer an agent's MCP client on standard input and output, with ten tools.
    ///
    /// They do what a review's session does with these commands. None of them confirms,
    /// approves or decides, and one posts only what the developer approved or a review of
    /// their own pull request.
    Mcp,
    /// Ask what is waiting for an agent.
    Work {
        #[command(subcommand)]
        command: work::WorkCommand,
    },
}

/// The two that do not end in one [`Report`]: `serve --from-app`, which answers the Millryte
/// app by its own exit codes, and `mcp`, which answers until its input ends.
pub fn run_apart(cli: &Cli) -> Option<std::process::ExitCode> {
    match &cli.command {
        Command::Serve(args) => serve::run_from_app(args),
        Command::Mcp => Some(crate::mcp::run()),
        _ => None,
    }
}

impl Cli {
    /// Whether this serves the agent tools rather than being one command.
    pub fn is_agent_tools(&self) -> bool {
        matches!(self.command, Command::Mcp)
    }
}

/// Run whatever was asked for, and hand back what it has to say.
pub fn run(cli: &Cli) -> Result<Report> {
    match &cli.command {
        Command::Db { command } => db::run(command),
        Command::Review { command } => review::run(command),
        Command::Brief { command } => brief::run(command),
        Command::Layer { command } => layer::run(command),
        Command::Draft { command } => draft::run(command),
        Command::Evidence { command } => evidence::run(command),
        Command::Repo { command } => repo::run(command),
        Command::Finding { command } => finding::run(command),
        Command::Outcome { command } => outcome::run(command),
        Command::Provenance { command } => provenance::run(command),
        Command::Round { command } => round::run(command),
        Command::Rules { command } => rules::run(command),
        Command::Post(args) => post::run(args),
        Command::Harvest(args) => harvest::run(args),
        Command::Serve(args) => serve::run(args, cli.json),
        Command::Message { command } => message::run(command),
        Command::Mcp => unreachable!("`run_apart` answered it"),
        Command::Work { command } => work::run(command),
    }
}

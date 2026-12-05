use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use hangui_core::Source;

#[derive(Parser)]
#[command(
    name = "hangui",
    version,
    about = "Topological map and control for any GUI application"
)]
pub struct Cli {
    /// Answer from a recorded JSON tree instead of the OS (§5, hidden)
    #[arg(long, global = true, hide = true, value_name = "FILE")]
    pub fixture: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

/// Only the subcommands of §5 that batch 01 implements; the rest arrive with
/// their own batches.
#[derive(Subcommand)]
pub enum Command {
    /// List running applications
    Apps {
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },

    /// Print the element tree
    Tree {
        /// Root to print; every application by default
        selector: Option<String>,
        /// Levels of children below the root
        #[arg(long, value_name = "N")]
        depth: Option<usize>,
        /// Show offscreen and invisible nodes too
        #[arg(long)]
        all: bool,
        /// Only nodes from this rung of the source ladder
        #[arg(long, value_enum, value_name = "S")]
        source: Option<SourceArg>,
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },

    /// Print every node matching a selector
    Find {
        selector: String,
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },

    /// Print every property of the one node a selector matches
    Inspect {
        selector: String,
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },

    /// Perform a semantic action on the one node a selector matches
    Do {
        /// One of the semantic actions of §4
        action: String,
        selector: String,
        /// Argument of `set_value`
        #[arg(long, value_name = "V")]
        value: Option<String>,
        /// Allow `semantic` only, no fallback to events or input (§4)
        #[arg(long)]
        no_fallback: bool,
        /// Resolve the target and print it, without acting
        #[arg(long)]
        dry_run: bool,
    },

    /// Print name, version, protocol, os and arch
    Version {
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },
}

impl Command {
    /// Decides the shape of an error report: `do` has no `--format` (§5).
    pub fn format(&self) -> Format {
        match self {
            Command::Apps { format }
            | Command::Tree { format, .. }
            | Command::Find { format, .. }
            | Command::Inspect { format, .. }
            | Command::Version { format } => *format,
            Command::Do { .. } => Format::Text,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SourceArg {
    A11y,
    Probe,
    Cdp,
    Vision,
}

impl From<SourceArg> for Source {
    fn from(value: SourceArg) -> Self {
        match value {
            SourceArg::A11y => Source::A11y,
            SourceArg::Probe => Source::Probe,
            SourceArg::Cdp => Source::Cdp,
            SourceArg::Vision => Source::Vision,
        }
    }
}

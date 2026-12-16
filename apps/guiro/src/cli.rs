use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use guiro_core::{MouseButton, Source};

#[derive(Parser)]
#[command(
    name = "guiro",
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

/// Only the subcommands of §5 that batches 01-02 implement; the rest arrive
/// with their own batches.
#[derive(Subcommand)]
pub enum Command {
    /// Check the environment; with an app, which sources it has (§5, D10)
    Doctor {
        /// Application to report on
        app: Option<String>,
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
        /// Ask macOS for the Accessibility permission (the system's prompt)
        #[arg(long)]
        request: bool,
    },

    /// Read or turn on the accessibility flag (Linux only, §5)
    A11y {
        #[command(subcommand)]
        command: A11yCommand,
    },

    /// Start an application with a probe in it (§5, batch 05)
    Launch {
        /// Which probe: `auto` picks one by the Qt the binary links
        #[arg(long, value_enum, default_value = "auto")]
        probe: ProbeArg,
        /// Start Chromium/Electron with a DevTools port: the CDP rung (Linux)
        #[arg(long)]
        cdp: bool,
        /// How long to wait for the probe to answer, in milliseconds
        #[arg(long, value_name = "MS", default_value_t = 10000)]
        timeout: u64,
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
        /// The command and its arguments, after `--`
        #[arg(last = true, required = true, value_name = "CMD")]
        command: Vec<String>,
    },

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
        /// Read this source's tree of an application that has several
        /// (`probe` on Windows, where UIA always has a tree)
        #[arg(long, value_enum, value_name = "S")]
        source: Option<SourceArg>,
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },

    /// Print every property of one node
    Inspect {
        /// The node to print; omit it with `--at` or `--focused`
        selector: Option<String>,
        /// Hit-test a screen position (§5 `--at X,Y`); a window partly
        /// off-screen has negative coordinates, so `-3,421` is a value
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        at: Option<String>,
        /// The element that has the keyboard focus
        #[arg(long)]
        focused: bool,
        /// Read this source's tree of an application that has several
        /// (`probe` on Windows, where UIA always has a tree)
        #[arg(long, value_enum, value_name = "S")]
        source: Option<SourceArg>,
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },

    /// Print events until Ctrl+C
    Watch {
        /// Every change of keyboard focus
        #[arg(long)]
        focus: bool,
        /// The element under the pointer, polled five times a second
        #[arg(long)]
        hover: bool,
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
        /// Read this source's tree of an application that has several
        /// (`probe` on Windows, where UIA always has a tree)
        #[arg(long, value_enum, value_name = "S")]
        source: Option<SourceArg>,
    },

    /// Click an element's centre or a screen position (§5, `via: input`)
    Click {
        /// The element to click; omit it with `--at`
        selector: Option<String>,
        /// Screen position, in the coordinates of `bounds` (§1); may be
        /// negative
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        at: Option<String>,
        #[arg(long, value_enum, value_name = "B", default_value = "left")]
        button: ButtonArg,
        #[arg(long, value_name = "N", default_value_t = 1)]
        count: u32,
        /// Read this source's tree of an application that has several
        /// (`probe` on Windows, where UIA always has a tree)
        #[arg(long, value_enum, value_name = "S")]
        source: Option<SourceArg>,
    },

    /// Type text as keyboard input (§5)
    Type {
        text: String,
        /// Give this element the focus first
        #[arg(long, value_name = "SELECTOR")]
        into: Option<String>,
    },

    /// Press a key chord: `ctrl+s`, `alt+f4`, `enter` (§4)
    Key { chord: String },

    /// Save a PNG of an element, an application's window or the screen (§5)
    Screenshot {
        /// The element to capture; omit it with `--app` or `--screen`
        selector: Option<String>,
        /// The main window of this application
        #[arg(long, value_name = "A")]
        app: Option<String>,
        /// The whole screen (on Wayland through the ScreenCast portal)
        #[arg(long)]
        screen: bool,
        /// Where to write the PNG
        #[arg(short = 'o', long = "output", value_name = "FILE")]
        output: PathBuf,
    },

    /// Record an element, an application's window or the screen to MP4,
    /// with guiro's clicks and keys drawn in, until Ctrl+C or `--duration`
    #[command(after_help = guiro_record::NOTICE)]
    Record {
        /// The element to record; omit it with `--app` or `--screen`
        selector: Option<String>,
        /// The main window of this application
        #[arg(long, value_name = "A")]
        app: Option<String>,
        /// The whole screen (on Wayland through the ScreenCast portal)
        #[arg(long)]
        screen: bool,
        /// Where to write the MP4
        #[arg(short = 'o', long = "output", value_name = "FILE")]
        output: PathBuf,
        /// Frames per second, 1–30
        #[arg(long, value_name = "N", default_value_t = guiro_record::DEFAULT_FPS)]
        fps: u32,
        /// Stop after this many seconds
        #[arg(long, value_name = "S")]
        duration: Option<f64>,
        /// Leave guiro's input marks out of the frames
        #[arg(long)]
        no_marks: bool,
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },

    /// Write the frame shown at a time of a guiro MP4 as PNG (acceptance
    /// scripts; hidden)
    #[command(hide = true)]
    Frame {
        /// The MP4 written by `guiro record`
        video: PathBuf,
        /// Milliseconds from the start
        #[arg(long, value_name = "MS")]
        at: u64,
        #[arg(short = 'o', long = "output", value_name = "FILE")]
        output: PathBuf,
    },

    /// Wait for a selector to match, to go away, or to reach a state
    Wait {
        selector: String,
        /// Wait until nothing matches any more
        #[arg(long)]
        gone: bool,
        /// Wait until the one match has this state (§1)
        #[arg(long, value_name = "S")]
        state: Option<String>,
        /// How long to wait, in milliseconds
        #[arg(long, value_name = "MS", default_value_t = 5000)]
        timeout: u64,
        /// Read this source's tree of an application that has several
        /// (`probe` on Windows, where UIA always has a tree)
        #[arg(long, value_enum, value_name = "S")]
        source: Option<SourceArg>,
    },

    /// Download what guiro fetches at first use, ahead of time (§5)
    Fetch {
        /// `ocr`: the models of the vision rung (batch 07); `video`: the
        /// codec of `record` (batch 23)
        #[arg(value_enum)]
        what: FetchArg,
        #[arg(long, value_enum, default_value = "text")]
        format: Format,
    },

    /// MCP server on stdin/stdout for an AI agent (§7, batch 08)
    Mcp {
        /// Offer only the tools that look: no launch, close, click, typing,
        /// other actions or recording
        #[arg(long)]
        read_only: bool,
        /// Another directory `stop_recording` may save to (repeatable)
        #[arg(long, value_name = "DIR")]
        out_dir: Vec<PathBuf>,
    },

    /// Local HTTP API for tests and the SDKs (§10, batch 16)
    Serve {
        /// Port, 7357 by default; `0` picks a free one (printed on stdout)
        #[arg(long, value_name = "N")]
        port: Option<u16>,
        /// Address to listen on, 127.0.0.1 by default; anything but loopback
        /// needs `--insecure-http` and a token (`guiro token`)
        #[arg(long, value_name = "ADDR")]
        host: Option<String>,
        /// Listen on an address other machines reach although HTTP is not
        /// encrypted: the token and the screen can be read on the way
        #[arg(long)]
        insecure_http: bool,
        /// Only look: refuse launch, close, act and recording
        #[arg(long)]
        read_only: bool,
        /// Other users see the command line: use the config or `GUIRO_TOKEN`
        #[arg(long, value_name = "T", hide = true)]
        token: Option<String>,
        /// Leave the applications started with `launch` running at exit
        #[arg(long)]
        keep_apps: bool,
        /// Exit when this process exits (an SDK passes its own pid)
        #[arg(long, value_name = "PID")]
        exit_with: Option<u32>,
        /// Another directory `out` of `record/stop` may name (repeatable)
        #[arg(long, value_name = "DIR")]
        out_dir: Vec<PathBuf>,
    },

    /// The settings of `serve` and `mcp`, with the access token (§10.5)
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },

    /// Print the access token of `serve`, creating one if there is none
    Token {
        /// Replace it: clients that send the old one are refused at once
        #[arg(long)]
        rotate: bool,
    },

    /// Browse the tree interactively: properties, selector, actions (§5)
    Tui,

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
            Command::Doctor { format, .. }
            | Command::Apps { format }
            | Command::Tree { format, .. }
            | Command::Find { format, .. }
            | Command::Inspect { format, .. }
            | Command::Launch { format, .. }
            | Command::Fetch { format, .. }
            | Command::Record { format, .. }
            | Command::Version { format } => *format,
            // An SDK starts `serve` and parses why it failed (§10.1, §11.2).
            Command::Serve { .. } => Format::Json,
            Command::Do { .. }
            | Command::A11y { .. }
            | Command::Watch { .. }
            | Command::Wait { .. }
            | Command::Click { .. }
            | Command::Type { .. }
            | Command::Key { .. }
            | Command::Mcp { .. }
            | Command::Config { .. }
            | Command::Token { .. }
            | Command::Screenshot { .. }
            | Command::Frame { .. }
            | Command::Tui => Format::Text,
        }
    }

    /// Input and capture that name no element work without an accessibility
    /// tree (batch 06: kesl-gui has none).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn needs_tree(&self) -> bool {
        match self {
            Command::Click { selector, .. }
            | Command::Screenshot { selector, .. }
            | Command::Record { selector, .. } => selector.is_some(),
            Command::Type { into, .. } => into.is_some(),
            Command::Key { .. } => false,
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ButtonArg {
    Left,
    Right,
    Middle,
}

impl From<ButtonArg> for MouseButton {
    fn from(value: ButtonArg) -> Self {
        match value {
            ButtonArg::Left => MouseButton::Left,
            ButtonArg::Right => MouseButton::Right,
            ButtonArg::Middle => MouseButton::Middle,
        }
    }
}

#[derive(Subcommand)]
pub enum A11yCommand {
    /// Print whether the desktop reports accessibility as on
    Status,
    /// Ask the desktop to turn accessibility on
    Enable,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Create the config of this user with a new token; keeps an existing one
    Init,
    /// Print where the config of this user is
    Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum FetchArg {
    /// The OCR models of `tree --source vision`
    Ocr,
    /// Cisco's OpenH264 codec of `record`
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ProbeArg {
    Auto,
    Qt5,
    Qt6,
    None,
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

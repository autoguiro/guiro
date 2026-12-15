//! OS-independent core of guiro: the node model (§1), selectors (§3),
//! rendering (§5), error codes (§6) and the `Provider` seam (§8).
//!
//! Section numbers refer to `docs/plan/contracts.md`.

mod action;
mod effect;
mod error;
mod fixture;
mod frames;
mod image;
mod keys;
pub mod marks;
mod merge;
mod node;
mod ops;
mod provider;
mod render;
mod run;
mod selector;
mod wait;
mod wire;

pub use action::{Action, ActionKind, ActionOutcome, MouseButton, Via};
pub use effect::{same_value, unmet_effect};
pub use error::{Error, ErrorCode, Result};
pub use fixture::{FixtureProvider, JournalEntry};
pub use frames::{Frame, FrameSource, Ticker, frames};
pub use image::Image;
pub use keys::{Chord, KEY_LEFTCTRL, KEY_LEFTSHIFT, KEY_RIGHTALT, code as key_code};
pub use merge::MergedProvider;
pub use node::{Bounds, Node, Role, Source, State};
pub use ops::{
    AUTO_WAIT_POLL, Host, LaunchRequest, Launched, SelectorReport, auto_wait, find_some, is_app,
    one, parse_action, parse_source, parse_state, retry_worthy, roots, selector_report,
};
pub use provider::{
    Check, CheckStatus, Event, EventKind, Handle, Provider, Shot, TreeOptions, read_tree,
};
pub use render::{error_text, json, label, node_details, node_line, one_line, tree_text};
pub use run::{existing_run_dir, run_dir};
pub use selector::{
    Attr, Combinator, Filter, Match, Op, ParseError, PathStep, Pseudo, Selector, Step, exactly_one,
    find, find_in, find_one, quote, selector_candidates, selector_for,
};
pub use wait::{WaitOptions, wait_for, worth_waiting};

/// Wire version of the contracts (§10.3 `protocol`, §11.5).
pub const PROTOCOL: u32 = 1;

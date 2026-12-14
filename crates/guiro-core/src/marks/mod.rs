//! Input marks (batch 22, D22, D23, contracts.md §12): what guiro itself
//! clicked and typed, kept in a journal of the shared operations layer and
//! drawn over a screenshot or a video frame — never on the real screen.
//!
//! Every action of §4 and every input without an element adds a [`Mark`]
//! through [`perform`] and [`input`]; the servers and the CLI call those
//! instead of the provider. Text typed into a `protected` node is kept only
//! as its length.

mod draw;
mod font;
mod shared;

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::action::{Action, ActionKind, ActionOutcome, MouseButton, Via};
use crate::error::Result;
use crate::image::Image;
use crate::node::{Bounds, Node, Role, State};
use crate::ops::is_app;
use crate::provider::{Handle, Provider, Shot};

pub use draw::{
    CLICK_ALPHA, CLICK_COLOR, CLICK_MS, CLICK_RADIUS, FRAME_WIDTH, KEYS_ALPHA, KEYS_COLOR,
    KEYS_GLUE_MS, KEYS_MS, KEYS_TAIL, RING_ALPHA, draw, keys_text, last_action, pretty_chord,
};
pub use shared::{RecordingFlag, SharedMarks};

/// Marks the journal keeps in memory (§12).
pub const JOURNAL_LEN: usize = 256;

/// What a mark shows (§12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    /// A point: a click by coordinates or on an element's centre.
    Click,
    /// A semantic action without a point: a frame around the element.
    Element,
    /// A chord or typed text: the plaque at the bottom.
    Keys,
}

/// A point in screen coordinates (§1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// One action of guiro, as it is drawn (§12).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// Milliseconds since the Unix epoch: the process's monotonic clock
    /// plus the wall-clock offset taken once, so marks of one process never
    /// go backwards and still line up with frames of another.
    pub t: u64,
    pub kind: MarkKind,
    /// The clicked point, screen coordinates (`click --at`, `click_at`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Point>,
    /// The element's screen rectangle (§1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    /// The element's rectangle in its window (§1): where there are no
    /// screen coordinates (Wayland), the only place to draw it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_bounds: Option<Bounds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<MouseButton>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chord: Option<String>,
    /// Typed text; for a `protected` node `•` once per character.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The text went into a password field (§1 `protected`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub protected: bool,
    pub action: ActionKind,
    pub via: Via,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Mark {
    fn new(kind: MarkKind, action: &Action, via: Via) -> Self {
        Self {
            t: now_ms(),
            kind,
            at: None,
            bounds: None,
            window_bounds: None,
            pid: None,
            button: None,
            count: None,
            chord: None,
            text: None,
            protected: false,
            action: action.kind,
            via,
        }
    }

    /// The mark of an action on an element, from the node read back after it.
    #[must_use]
    pub fn for_outcome(action: &Action, outcome: &ActionOutcome) -> Self {
        let target = &outcome.target;
        let mut mark = Self::new(kind_of(action.kind), action, outcome.via);
        mark.bounds = target.bounds;
        mark.window_bounds = target.window_bounds;
        mark.pid = target.pid;
        mark.fill(action, Some(target));
        mark
    }

    /// The mark of input without an element: `at` for a click, `focused`
    /// (when known) for whom the keys went to.
    #[must_use]
    pub fn for_input(action: &Action, at: Option<(i32, i32)>, focused: Option<&Node>) -> Self {
        let mut mark = Self::new(kind_of(action.kind), action, Via::Input);
        mark.at = at.map(|(x, y)| Point { x, y });
        if mark.kind == MarkKind::Keys {
            mark.pid = focused.and_then(|node| node.pid);
        }
        mark.fill(action, focused);
        mark
    }

    fn fill(&mut self, action: &Action, target: Option<&Node>) {
        match action.kind {
            ActionKind::Click => {
                self.button = Some(action.button);
                self.count = Some(action.count);
            }
            ActionKind::Key => self.chord.clone_from(&action.chord),
            ActionKind::Type => {
                let text = action.text.clone().unwrap_or_default();
                self.protected = target.is_some_and(|node| node.has_state(State::Protected));
                self.text = Some(if self.protected {
                    "•".repeat(text.chars().count())
                } else {
                    text
                });
            }
            _ => {}
        }
    }

    /// The point a click mark stands on: `at`, else the centre of the element.
    #[must_use]
    pub fn point(&self) -> Option<Point> {
        self.at.or_else(|| self.bounds.map(centre))
    }
}

fn centre(bounds: Bounds) -> Point {
    Point {
        x: bounds.x + bounds.w / 2,
        y: bounds.y + bounds.h / 2,
    }
}

fn kind_of(kind: ActionKind) -> MarkKind {
    match kind {
        ActionKind::Click => MarkKind::Click,
        ActionKind::Type | ActionKind::Key => MarkKind::Keys,
        _ => MarkKind::Element,
    }
}

// ---- the clock -----------------------------------------------------------------

/// Now, in the marks' time base (`Mark::t`).
#[must_use]
pub fn now_ms() -> u64 {
    static BASE: OnceLock<(Instant, u64)> = OnceLock::new();
    let (start, wall) = BASE.get_or_init(|| {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0));
        (Instant::now(), wall)
    });
    wall + u64::try_from(start.elapsed().as_millis()).unwrap_or(0)
}

// ---- the journal ---------------------------------------------------------------

struct Journal {
    marks: VecDeque<Mark>,
    /// How many marks were ever recorded: `since` counts from it.
    total: u64,
}

fn journal() -> &'static Mutex<Journal> {
    static JOURNAL: OnceLock<Mutex<Journal>> = OnceLock::new();
    JOURNAL.get_or_init(|| {
        Mutex::new(Journal {
            marks: VecDeque::with_capacity(JOURNAL_LEN),
            total: 0,
        })
    })
}

/// Adds a mark to the process's journal (the last [`JOURNAL_LEN`] stay)
/// and, while another process records video, to the shared file.
pub fn record(mark: Mark) {
    shared::publish(&mark);
    let mut journal = journal().lock().unwrap_or_else(PoisonError::into_inner);
    if journal.marks.len() == JOURNAL_LEN {
        journal.marks.pop_front();
    }
    journal.marks.push_back(mark);
    journal.total += 1;
}

/// The marks in memory, oldest first.
#[must_use]
pub fn recent() -> Vec<Mark> {
    let journal = journal().lock().unwrap_or_else(PoisonError::into_inner);
    journal.marks.iter().cloned().collect()
}

/// A position in the journal: [`since`] gives what was recorded after it.
#[must_use]
pub fn position() -> u64 {
    journal()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .total
}

/// The marks recorded after `position` (those still in memory).
#[must_use]
pub fn since(position: u64) -> Vec<Mark> {
    let journal = journal().lock().unwrap_or_else(PoisonError::into_inner);
    let new = usize::try_from(journal.total.saturating_sub(position)).unwrap_or(usize::MAX);
    let skip = journal.marks.len().saturating_sub(new);
    journal.marks.iter().skip(skip).cloned().collect()
}

// ---- recording actions -----------------------------------------------------------

/// `provider.perform` that leaves a mark of what it did.
pub fn perform(provider: &dyn Provider, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
    let outcome = provider.perform(handle, action)?;
    record(Mark::for_outcome(action, &outcome));
    Ok(outcome)
}

/// `provider.input` that leaves a mark of what it did. Typed text asks the
/// provider for the focused node first, so a password field's text is not
/// kept.
pub fn input(provider: &dyn Provider, action: &Action, at: Option<(i32, i32)>) -> Result<()> {
    let focused = if action.kind == ActionKind::Type {
        provider.focused().ok().flatten().map(|(_, node)| node)
    } else {
        None
    };
    provider.input(action, at)?;
    record(Mark::for_input(action, at, focused.as_ref()));
    Ok(())
}

// ---- where a picture is ------------------------------------------------------------

/// Where the top-left pixel of a picture is (§12): on the screen and in its
/// window, with the window's process — whichever the OS gave.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Origin {
    pub screen: Option<(i32, i32)>,
    /// In the top-level window of `pid` (Wayland has nothing else).
    pub window: Option<(i32, i32)>,
    pub pid: Option<u32>,
}

/// The origin of `shot` and the scale of `image` against it (image pixels
/// per screen unit). `captured` is where the capture itself put the picture
/// on the screen (`Provider::screenshot_at`): it wins over the tree, and the
/// picture is then 1:1 with the screen. What cannot be found leaves the
/// origin empty: then only the key plaque is drawn.
#[must_use]
pub fn origin_of(
    provider: &dyn Provider,
    shot: &Shot,
    image: &Image,
    captured: Option<(i32, i32)>,
) -> (Origin, f64) {
    let (origin, rect) = match shot {
        Shot::Screen => (
            Origin {
                screen: Some((0, 0)),
                ..Origin::default()
            },
            None,
        ),
        Shot::Element(handle) => match provider.node(handle) {
            Ok(node) => (
                Origin {
                    screen: node.bounds.map(|b| (b.x, b.y)),
                    window: node.window_bounds.map(|b| (b.x, b.y)),
                    pid: node.pid,
                },
                node.bounds.or(node.window_bounds),
            ),
            Err(_) => (Origin::default(), None),
        },
        Shot::App(name) => {
            window_of(provider, name).map_or((Origin::default(), None), |(pid, window)| {
                (
                    Origin {
                        screen: window.bounds.map(|b| (b.x, b.y)),
                        window: Some((0, 0)),
                        pid,
                    },
                    window.bounds.or(window.window_bounds),
                )
            })
        }
    };
    if let Some(at) = captured {
        return (
            Origin {
                screen: Some(at),
                ..origin
            },
            1.0,
        );
    }
    let scale = rect
        .filter(|rect| rect.w > 0)
        .map_or(1.0, |rect| f64::from(image.width) / f64::from(rect.w));
    (origin, scale)
}

/// The first shown window (or dialog) of the application `app`, as `Shot::App`
/// takes it, with the application's pid.
fn window_of(provider: &dyn Provider, app: &str) -> Option<(Option<u32>, Node)> {
    let (handle, node) = provider
        .apps()
        .ok()?
        .into_iter()
        .find(|(_, node)| is_app(node, app))?;
    let windows: Vec<Node> = provider
        .children(&handle)
        .ok()?
        .into_iter()
        .map(|(_, node)| node)
        .filter(|node| matches!(node.role, Role::Window | Role::Dialog))
        .collect();
    let window = windows
        .iter()
        .find(|window| !window.is_hidden() && window.bounds.is_some())
        .or_else(|| windows.iter().find(|window| window.bounds.is_some()))
        .or_else(|| windows.first())?
        .clone();
    Some((node.pid, window))
}

/// `provider.screenshot` with `marks` drawn as a still (no fading) — the
/// screenshot `marks: true` of §7 and §10.3.
pub fn screenshot(provider: &dyn Provider, shot: &Shot, marks: &[Mark]) -> Result<Image> {
    let (mut image, captured) = provider.screenshot_at(shot)?;
    if !marks.is_empty() {
        let (origin, scale) = origin_of(provider, shot, &image, captured);
        draw(&mut image, marks, None, &origin, scale);
    }
    Ok(image)
}

#[cfg(test)]
mod tests;

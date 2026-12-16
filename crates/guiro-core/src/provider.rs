use std::any::Any;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::action::{Action, ActionOutcome};
use crate::error::{Error, Result};
use crate::frames::FrameSource;
use crate::image::Image;
use crate::node::{Node, Source};
use crate::wire::wire_enum;

/// Opaque platform pointer (§8): a string key that identifies the element
/// across calls, plus whatever live object the provider needs to reach it
/// (AT-SPI bus name and object path, UIA element and RuntimeId,
/// `AXUIElementRef`, probe pid and object id, vision window and rectangle).
///
/// Identity, hashing and debug output use the key only.
#[derive(Clone)]
pub struct Handle {
    key: String,
    data: Option<Arc<dyn Any + Send + Sync>>,
}

impl Handle {
    /// Shared parent of everything that has none (applications), so `:nth`
    /// counts them as one group of siblings.
    pub const ROOT: Handle = Self {
        key: String::new(),
        data: None,
    };

    /// A handle that is fully described by its key (fixtures, probes, AT-SPI).
    pub fn opaque(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            data: None,
        }
    }

    /// A handle that also carries a live platform object.
    pub fn with_data(key: impl Into<String>, data: Arc<dyn Any + Send + Sync>) -> Self {
        Self {
            key: key.into(),
            data: Some(data),
        }
    }

    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    #[must_use]
    pub fn data<T: Any>(&self) -> Option<&T> {
        self.data.as_ref()?.downcast_ref::<T>()
    }
}

impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Handle {}

impl Hash for Handle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key.hash(state);
    }
}

impl fmt::Debug for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Handle({:?})", self.key)
    }
}

/// One line of `guiro doctor` output (§10.3 `checks`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub status: CheckStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Ok,
    Warning,
    Missing,
}

/// The seam every platform crate implements (D6: synchronous; async backends
/// keep their own tokio thread and `block_on` inside).
///
/// Every `Node` a provider returns has `children: None` and a filled
/// `child_count` (§1); trees are assembled by [`read_tree`], one `children`
/// call at a time.
pub trait Provider: Send + Sync {
    /// Applications currently running, in OS order.
    fn apps(&self) -> Result<Vec<(Handle, Node)>>;

    /// Direct children of `of`, in document order.
    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>>;

    /// Re-read one node (§4: state is checked before an action, not cached).
    fn node(&self, handle: &Handle) -> Result<Node>;

    /// The element that contains the point, in the coordinates [`Provider::pointer`]
    /// reports. `unsupported` where the OS gives no screen coordinates (§1).
    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>>;

    fn focused(&self) -> Result<Option<(Handle, Node)>>;

    /// The parent of an element; `None` for an application, whose parent is
    /// the desktop (§8). `selector_for` walks it to build a path.
    fn parent(&self, handle: &Handle) -> Result<Option<Handle>>;

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome>;

    /// What [`Provider::perform`] would do, for `--dry-run` (§5). The default
    /// names the action; a platform provider names the call it will make.
    fn plan(&self, _handle: &Handle, action: &Action) -> Result<String> {
        Ok(action.kind.to_string())
    }

    /// Starts delivering `kinds`; calling it again with more kinds adds them.
    fn subscribe(&self, kinds: &[EventKind]) -> Result<()>;

    /// The next subscribed event, or `None` when `timeout` elapsed first.
    /// Blocks; `watch` and `wait` poll it (§5).
    fn next_event(&self, timeout: Duration) -> Result<Option<Event>>;

    /// Where the pointer is now, in the coordinates [`Provider::at_point`]
    /// takes. `unsupported` where the OS does not tell (Wayland).
    fn pointer(&self) -> Result<(i32, i32)>;

    fn doctor(&self) -> Vec<Check>;

    /// OS input that no element carries (§4, batch 06): `click --at X,Y`
    /// (`at` in the coordinates of [`Provider::at_point`]), `type` without
    /// `--into`, `key`. Input aimed at an element goes through
    /// [`Provider::perform`], which re-reads the element first.
    fn input(&self, action: &Action, at: Option<(i32, i32)>) -> Result<()> {
        let _ = at;
        Err(Error::unsupported(format!(
            "this provider cannot send `{}` as OS input",
            action.kind
        )))
    }

    /// `click` on an element that another source found and cannot click itself
    /// (the Qt probe): at the centre of `node`, its window in front first.
    /// [`crate::MergedProvider`] asks the platform for it.
    fn click_node(&self, node: &Node, action: &Action) -> Result<()> {
        let _ = (node, action);
        Err(Error::unsupported(
            "this provider cannot click an element of another source",
        ))
    }

    /// Pixels of an application window, of one element, or of the screen
    /// (§5 `screenshot`, batch 06).
    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        let _ = shot;
        Err(Error::unsupported("this provider cannot capture pixels"))
    }
    /// `screenshot`, plus where its top-left pixel is on the screen when the
    /// capture knows it (batch 22): marks are placed from it, since the
    /// accessibility rectangle of a window need not be the captured one
    /// (GTK under XWayland). `None` — the caller works it out from the tree.
    fn screenshot_at(&self, shot: &Shot) -> Result<(Image, Option<(i32, i32)>)> {
        Ok((self.screenshot(shot)?, None))
    }
    /// A native stream of frames of `shot` for recording (batch 23; the OS
    /// streams of batches 25–27). `None`, the default, has
    /// [`crate::frames`] poll [`Provider::screenshot_at`] instead.
    fn frames(&self, shot: &Shot, fps: u32) -> Result<Option<Box<dyn FrameSource + '_>>> {
        let _ = (shot, fps);
        Ok(None)
    }
}

/// What `screenshot` captures (§5).
#[derive(Debug, Clone, PartialEq)]
pub enum Shot {
    /// The main window of the application with this name (`--app A`): the
    /// accessible name, the X11 `WM_CLASS` or the process name.
    App(String),
    /// One element, cut out of its window by `bounds` (or `window_bounds`).
    Element(Handle),
    /// The whole screen (`--screen`).
    Screen,
}

/// What `watch` reports on (§8, added by batch 03).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// Keyboard focus moved, or a window was activated.
    Focus,
    /// The accessible name changed.
    Name,
    /// A state was set or cleared (`detail` says which and how).
    State,
    /// Children were added or removed.
    Children,
}

/// One change in the tree. `node` is read *after* the change, so it shows the
/// new state; `detail` is what the source reported (the state name, the
/// property, `added`/`removed`).
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub kind: EventKind,
    pub detail: Option<String>,
    pub handle: Handle,
    pub node: Node,
}

/// What `tree` walks (§5).
#[derive(Debug, Clone, Default)]
pub struct TreeOptions {
    /// Levels of children below the root; `None` is unbounded.
    pub depth: Option<usize>,
    /// Include offscreen and invisible nodes.
    pub all: bool,
    /// Keep only nodes from this rung of the ladder.
    pub source: Option<Source>,
}

/// Levels below a root that are read. The tree comes from the application,
/// which may nest without end (a list that contains itself): recursion over it
/// must stop before the stack does.
pub const MAX_DEPTH: usize = 200;

/// Nodes one read takes before it gives up, for the same reason.
pub const MAX_NODES: usize = 200_000;

pub(crate) fn too_many_nodes() -> Error {
    Error::unsupported(format!("there are more than {MAX_NODES} elements here"))
        .with_fix("read a part: a selector that names the application and a window, or `--depth`")
}

/// Reads `root`'s subtree into `children`, level by level, so a provider is
/// never asked for more of the tree than the caller wants.
///
/// The root itself is always returned, whatever its visibility or source.
pub fn read_tree(
    provider: &dyn Provider,
    handle: &Handle,
    root: Node,
    options: &TreeOptions,
) -> Result<Node> {
    let mut node = root;
    let mut left = MAX_NODES;
    node.children = Some(read_children(provider, handle, options, 0, &mut left)?);
    Ok(node)
}

fn read_children(
    provider: &dyn Provider,
    parent: &Handle,
    options: &TreeOptions,
    level: usize,
    left: &mut usize,
) -> Result<Vec<Node>> {
    if level >= options.depth.unwrap_or(MAX_DEPTH).min(MAX_DEPTH) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for (handle, node) in provider.children(parent)? {
        if !options.all && node.is_hidden() {
            continue;
        }
        if options.source.is_some_and(|want| want != node.source) {
            continue;
        }
        *left = left.checked_sub(1).ok_or_else(too_many_nodes)?;
        let mut child = node;
        child.children = Some(read_children(provider, &handle, options, level + 1, left)?);
        out.push(child);
    }
    Ok(out)
}

wire_enum!(EventKind);

use std::any::Any;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::action::{Action, ActionOutcome};
use crate::error::Result;
use crate::node::{Node, Source};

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

/// One line of `hangui doctor` output (§10.3 `checks`).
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

    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>>;

    fn focused(&self) -> Result<Option<(Handle, Node)>>;

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome>;

    fn doctor(&self) -> Vec<Check>;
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
    node.children = Some(read_children(provider, handle, options, 0)?);
    Ok(node)
}

fn read_children(
    provider: &dyn Provider,
    parent: &Handle,
    options: &TreeOptions,
    level: usize,
) -> Result<Vec<Node>> {
    if options.depth.is_some_and(|max| level >= max) {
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
        let mut child = node;
        child.children = Some(read_children(provider, &handle, options, level + 1)?);
        out.push(child);
    }
    Ok(out)
}

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Deserialize;

use crate::action::{Action, ActionKind, ActionOutcome, Via};
use crate::error::{Error, Result};
use crate::image::Image;
use crate::node::{Node, State};
use crate::provider::{Check, CheckStatus, Event, EventKind, Handle, Provider, Shot};
use crate::render::label;

/// One action the fixture actually performed, in order.
#[derive(Debug, Clone, PartialEq)]
pub struct JournalEntry {
    pub handle: Handle,
    pub action: Action,
    pub via: Via,
}

#[derive(Debug, Default)]
struct Fixture {
    apps: Vec<FixtureNode>,
    journal: Vec<JournalEntry>,
}

#[derive(Debug)]
struct FixtureNode {
    key: String,
    /// Always without `children` and with a filled `child_count` (§8).
    node: Node,
    children: Vec<FixtureNode>,
}

impl FixtureNode {
    /// As the platform providers give it (`MergedProvider`): without the text
    /// of a password field.
    fn shown(&self) -> (Handle, Node) {
        (
            Handle::opaque(self.key.clone()),
            self.node.clone().without_secret(),
        )
    }
}

/// Provider that answers from a JSON file in the §1 format, so the CLI, the
/// selectors and the renderers are testable on any OS (batch 01).
///
/// The file holds one node or an array of them; each root should be an
/// `application`. `source`, `app` and `pid` are inherited from the nearest
/// ancestor that has them, so a fixture does not repeat them per node.
#[derive(Debug)]
pub struct FixtureProvider {
    origin: Option<String>,
    inner: Mutex<Fixture>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Document {
    Many(Vec<Node>),
    One(Box<Node>),
}

impl FixtureProvider {
    pub fn from_file(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| Error::usage(format!("cannot read {}: {err}", path.display())))?;
        Self::load(&text, Some(path.display().to_string()))
    }

    pub fn from_json(text: &str) -> Result<Self> {
        Self::load(text, None)
    }

    fn load(text: &str, origin: Option<String>) -> Result<Self> {
        let mut value: serde_json::Value = serde_json::from_str(text)
            .map_err(|err| Error::usage(format!("fixture is not valid JSON: {err}")))?;
        inherit(&mut value, &Inherited::default());

        let roots = match serde_json::from_value::<Document>(value) {
            Ok(Document::One(node)) => vec![*node],
            Ok(Document::Many(nodes)) => nodes,
            Err(err) => {
                return Err(Error::usage(format!(
                    "fixture must be a node or an array of nodes: {err}"
                )));
            }
        };

        let apps = roots
            .into_iter()
            .enumerate()
            .map(|(index, node)| build(&format!("f{index}"), node))
            .collect();
        Ok(Self {
            origin,
            inner: Mutex::new(Fixture {
                apps,
                journal: Vec::new(),
            }),
        })
    }

    /// Everything performed so far; tests assert on it instead of on stdout.
    #[must_use]
    pub fn journal(&self) -> Vec<JournalEntry> {
        self.lock().journal.clone()
    }

    fn lock(&self) -> MutexGuard<'_, Fixture> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Default)]
struct Inherited {
    source: Option<serde_json::Value>,
    app: Option<serde_json::Value>,
    pid: Option<serde_json::Value>,
}

fn inherit(value: &mut serde_json::Value, from: &Inherited) {
    let Some(node) = value.as_object_mut() else {
        return;
    };
    for (field, inherited) in [
        ("source", &from.source),
        ("app", &from.app),
        ("pid", &from.pid),
    ] {
        if !node.contains_key(field)
            && let Some(value) = inherited
        {
            node.insert(field.to_owned(), value.clone());
        }
    }
    let next = Inherited {
        source: node.get("source").cloned().or(from.source.clone()),
        app: node.get("app").cloned().or(from.app.clone()),
        pid: node.get("pid").cloned().or(from.pid.clone()),
    };
    if let Some(children) = node.get_mut("children").and_then(|c| c.as_array_mut()) {
        for child in children {
            inherit(child, &next);
        }
    }
}

fn build(key: &str, mut node: Node) -> FixtureNode {
    let mut children = Vec::new();
    for (index, child) in node
        .children
        .take()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
    {
        children.push(build(&format!("{key}/{index}"), child));
    }
    node.child_count = children.len();
    node.children = None;
    FixtureNode {
        key: key.to_owned(),
        node,
        children,
    }
}

fn indices(handle: &Handle) -> Result<Vec<usize>> {
    let key = handle.key();
    let stale = || Error::stale(format!("no such element: {key:?}"));
    let (root, rest) = key.split_once('/').unwrap_or((key, ""));
    let Some(first) = root.strip_prefix('f') else {
        return Err(stale());
    };
    let mut out = vec![first.parse::<usize>().map_err(|_| stale())?];
    if !rest.is_empty() {
        for part in rest.split('/') {
            out.push(part.parse::<usize>().map_err(|_| stale())?);
        }
    }
    Ok(out)
}

fn at<'a>(apps: &'a [FixtureNode], indices: &[usize]) -> Result<&'a FixtureNode> {
    walk(apps, indices).ok_or_else(|| {
        Error::stale(format!(
            "no such element: {}",
            indices
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join("/")
        ))
    })
}

fn at_mut<'a>(apps: &'a mut [FixtureNode], indices: &[usize]) -> Result<&'a mut FixtureNode> {
    walk_mut(apps, indices).ok_or_else(|| {
        Error::stale(format!(
            "no such element: {}",
            indices
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join("/")
        ))
    })
}

fn walk<'a>(nodes: &'a [FixtureNode], indices: &[usize]) -> Option<&'a FixtureNode> {
    let node = nodes.get(*indices.first()?)?;
    match indices.split_first() {
        Some((_, rest)) if !rest.is_empty() => walk(&node.children, rest),
        _ => Some(node),
    }
}

fn walk_mut<'a>(nodes: &'a mut [FixtureNode], indices: &[usize]) -> Option<&'a mut FixtureNode> {
    let node = nodes.get_mut(*indices.first()?)?;
    match indices.split_first() {
        Some((_, rest)) if !rest.is_empty() => walk_mut(&mut node.children, rest),
        _ => Some(node),
    }
}

fn clear_state(apps: &mut [FixtureNode], state: State) {
    for node in apps {
        node.node.states.remove(&state);
        clear_state(&mut node.children, state);
    }
}

fn find_state(apps: &[FixtureNode], state: State) -> Option<(Handle, Node)> {
    for node in apps {
        if node.node.has_state(state) {
            return Some(node.shown());
        }
        if let Some(found) = find_state(&node.children, state) {
            return Some(found);
        }
    }
    None
}

impl Provider for FixtureProvider {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        let fixture = self.lock();
        Ok(fixture.apps.iter().map(FixtureNode::shown).collect())
    }

    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        let fixture = self.lock();
        let node = at(&fixture.apps, &indices(of)?)?;
        Ok(node.children.iter().map(FixtureNode::shown).collect())
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        let fixture = self.lock();
        Ok(at(&fixture.apps, &indices(handle)?)?.shown().1)
    }

    fn at_point(&self, _x: i32, _y: i32) -> Result<Option<(Handle, Node)>> {
        Err(
            Error::unsupported("the fixture provider has no screen").with_fix(
                "address elements with a selector; hit-testing comes with the platform providers",
            ),
        )
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        let fixture = self.lock();
        Ok(find_state(&fixture.apps, State::Focused))
    }

    /// The key already encodes the path (`f0/1/2`), so the parent is a prefix.
    /// An application has no parent handle: its parent is the desktop (§8).
    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        Ok(handle
            .key()
            .rsplit_once('/')
            .map(|(parent, _)| Handle::opaque(parent.to_owned())))
    }

    fn subscribe(&self, _kinds: &[EventKind]) -> Result<()> {
        Ok(())
    }

    /// A recorded tree does not change, so there is never an event to report.
    fn next_event(&self, _timeout: Duration) -> Result<Option<Event>> {
        Ok(None)
    }

    fn pointer(&self) -> Result<(i32, i32)> {
        Err(Error::unsupported("the fixture provider has no pointer")
            .with_fix("address elements with a selector or use `inspect --focused`"))
    }

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        action.validate()?;
        let mut fixture = self.lock();
        let indices = indices(handle)?;
        // §4: the node is re-read, not taken from the caller's snapshot.
        let node = at(&fixture.apps, &indices)?.node.clone();
        if !node.is_enabled() {
            return Err(Error::disabled(&node, &action.kind.to_string()));
        }
        let via = if action.kind.is_input() {
            Via::Input
        } else {
            Via::Semantic
        };
        if via == Via::Semantic && !node.actions.contains(&action.kind) {
            let available: Vec<String> = node.actions.iter().map(ToString::to_string).collect();
            return Err(Error::unsupported(format!(
                "{} does not support `{}`",
                label(node.role, node.name.as_deref()),
                action.kind
            ))
            .with_fix(format!(
                "available actions: {}",
                if available.is_empty() {
                    "none".to_owned()
                } else {
                    available.join(", ")
                }
            )));
        }

        apply(&mut fixture.apps, &indices, action)?;
        fixture.journal.push(JournalEntry {
            handle: handle.clone(),
            action: action.clone(),
            via,
        });
        let target = at(&fixture.apps, &indices)?.shown().1;
        Ok(ActionOutcome {
            ok: true,
            action: action.kind,
            via,
            target,
        })
    }

    /// A recorded tree has no pixels, but a test of the PNG path needs an
    /// image of the right size (batch 16: SDKs test `screenshot` on the
    /// fixture): a plain grey rectangle of the element's `bounds`, or of the
    /// application's first window with bounds. The screen is `unsupported`.
    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        let fixture = self.lock();
        let bounds = match shot {
            Shot::Element(handle) => {
                let node = &at(&fixture.apps, &indices(handle)?)?.node;
                node.bounds.or(node.window_bounds).ok_or_else(|| {
                    Error::unsupported(format!(
                        "{} has no bounds in the fixture",
                        label(node.role, node.name.as_deref())
                    ))
                })?
            }
            Shot::App(name) => fixture
                .apps
                .iter()
                .filter(|app| {
                    app.node.name.as_deref() == Some(name.as_str())
                        || app.node.pid.is_some_and(|pid| pid.to_string() == *name)
                })
                .flat_map(|app| &app.children)
                .find_map(|window| window.node.bounds)
                .ok_or_else(|| {
                    Error::not_found(format!("no window of {name:?} with bounds in the fixture"))
                })?,
            Shot::Screen => {
                return Err(Error::unsupported("the fixture provider has no screen"));
            }
        };
        let width = u32::try_from(bounds.w.max(1)).unwrap_or(1);
        let height = u32::try_from(bounds.h.max(1)).unwrap_or(1);
        let pixels = usize::try_from(u64::from(width) * u64::from(height)).unwrap_or(0);
        Image::new(width, height, [0xc0, 0xc0, 0xc0, 0xff].repeat(pixels))
    }

    fn doctor(&self) -> Vec<Check> {
        vec![Check {
            name: "fixture".to_owned(),
            status: CheckStatus::Ok,
            detail: self.origin.clone(),
            fix: None,
        }]
    }
}

/// The fixture has no OS to talk to, so an action changes the fixture itself:
/// that is what makes `toggle` and `focus` observable in a test.
fn apply(apps: &mut [FixtureNode], indices: &[usize], action: &Action) -> Result<()> {
    if action.kind == ActionKind::Focus {
        clear_state(apps, State::Focused);
    }
    let node = &mut at_mut(apps, indices)?.node;
    match action.kind {
        ActionKind::Toggle => {
            if !node.states.remove(&State::Checked) {
                node.states.insert(State::Checked);
            }
        }
        ActionKind::SetValue => {
            if let Some(value) = &action.value {
                node.value = Some(value.clone());
            }
        }
        ActionKind::Type => {
            let text = action.text.clone().unwrap_or_default();
            match &mut node.value {
                Some(value) => value.push_str(&text),
                None => node.value = Some(text),
            }
        }
        ActionKind::Expand => {
            node.states.insert(State::Expanded);
        }
        ActionKind::Collapse => {
            node.states.remove(&State::Expanded);
        }
        ActionKind::Focus => {
            node.states.insert(State::Focused);
        }
        ActionKind::Select => {
            node.states.insert(State::Selected);
        }
        ActionKind::Invoke | ActionKind::Click | ActionKind::Key | ActionKind::ScrollIntoView => {}
    }
    Ok(())
}

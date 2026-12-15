use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::action::ActionKind;
use crate::wire::wire_enum;

/// Which rung of the source ladder produced a node (architecture.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    A11y,
    Probe,
    Cdp,
    Vision,
}

/// Normalized roles (contracts.md §2). The same selector works on every OS
/// and source; the platform role goes to `native_role`, the toolkit class to
/// `class` (D8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Application,
    Window,
    Dialog,
    Pane,
    Group,
    Button,
    ToggleButton,
    CheckBox,
    RadioButton,
    ComboBox,
    Edit,
    Text,
    Document,
    Link,
    Image,
    List,
    ListItem,
    Tree,
    TreeItem,
    Table,
    Row,
    Cell,
    ColumnHeader,
    TabList,
    Tab,
    TabPanel,
    MenuBar,
    Menu,
    MenuItem,
    ToolBar,
    StatusBar,
    ProgressBar,
    Slider,
    SpinButton,
    ScrollBar,
    Separator,
    Tooltip,
    Heading,
    Unknown,
}

/// Node states (contracts.md §1). Declaration order is the canonical one: a
/// `BTreeSet` serializes states in this order, so output never depends on the
/// order a provider happened to report them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Enabled,
    Visible,
    Showing,
    Offscreen,
    Focusable,
    Focused,
    Selectable,
    Selected,
    Checkable,
    Checked,
    Mixed,
    Expandable,
    Expanded,
    Editable,
    ReadOnly,
    Modal,
    Busy,
    Default,
    /// A password field: what is typed into it is not kept (batch 22).
    Protected,
}

/// Screen coordinates: physical pixels on Windows and X11, points on macOS.
/// Absent on Wayland when the OS gave no global coordinates (§1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// One element of the map (contracts.md §1). `children` is filled only by
/// `tree`; every other consumer gets `child_count`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub role: Role,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_role: Option<String>,
    pub source: Source,
    /// `vision` only (§1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    /// Coordinates inside the top-level window; present when the OS gave no
    /// screen coordinates (§1, Wayland).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_bounds: Option<Bounds>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub states: BTreeSet<State>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionKind>,
    #[serde(default)]
    pub child_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<Node>>,
}

impl Node {
    pub fn new(role: Role, source: Source) -> Self {
        Self {
            role,
            native_role: None,
            source,
            confidence: None,
            name: None,
            description: None,
            value: None,
            native_id: None,
            class: None,
            app: None,
            pid: None,
            bounds: None,
            window_bounds: None,
            states: BTreeSet::new(),
            actions: Vec::new(),
            child_count: 0,
            children: None,
        }
    }

    #[must_use]
    pub fn has_state(&self, state: State) -> bool {
        self.states.contains(&state)
    }

    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.has_state(State::Enabled)
    }

    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.has_state(State::Visible) || self.has_state(State::Showing)
    }

    /// The node without the text of a password field: what an application
    /// answers for it (dots, nothing, the password itself) differs, so no
    /// `protected` node has a `value` outside its provider (batch 30).
    #[must_use]
    pub fn without_secret(mut self) -> Self {
        if self.has_state(State::Protected) {
            self.value = None;
        }
        self
    }

    /// §5: `tree` hides offscreen and invisible nodes unless `--all`.
    #[must_use]
    pub fn is_hidden(&self) -> bool {
        self.has_state(State::Offscreen) || !self.is_visible()
    }
}

wire_enum!(Source);
wire_enum!(Role);
wire_enum!(State);

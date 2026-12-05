use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::node::Node;
use crate::wire::wire_enum;

/// Actions of contracts.md §4: semantic ones go through the accessibility API
/// or the probe, input ones synthesize OS events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Invoke,
    Focus,
    SetValue,
    Toggle,
    Expand,
    Collapse,
    Select,
    ScrollIntoView,
    Click,
    Type,
    Key,
}

impl ActionKind {
    /// `click`, `type` and `key` are OS input, not element semantics.
    #[must_use]
    pub fn is_input(self) -> bool {
        matches!(self, Self::Click | Self::Type | Self::Key)
    }
}

/// How an action reached the application (§4). Attempt order is the same;
/// `--no-fallback` allows `semantic` only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Semantic,
    InProcess,
    Input,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

/// An action request. Flat on the wire so that it maps 1:1 onto the §10.3
/// `act` body and the §4 result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    #[serde(rename = "action")]
    pub kind: ActionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chord: Option<String>,
    #[serde(default, skip_serializing_if = "is_default_button")]
    pub button: MouseButton,
    #[serde(default = "default_count", skip_serializing_if = "is_default_count")]
    pub count: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_fallback: bool,
}

fn is_default_button(button: &MouseButton) -> bool {
    *button == MouseButton::default()
}

fn default_count() -> u32 {
    1
}

fn is_default_count(count: &u32) -> bool {
    *count == 1
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Action {
    #[must_use]
    pub fn new(kind: ActionKind) -> Self {
        Self {
            kind,
            value: None,
            text: None,
            chord: None,
            button: MouseButton::default(),
            count: default_count(),
            no_fallback: false,
        }
    }

    /// Arguments required by §4; called before anything touches a provider.
    pub fn validate(&self) -> Result<()> {
        let missing = match self.kind {
            ActionKind::SetValue if self.value.is_none() => "value",
            ActionKind::Type if self.text.is_none() => "text",
            ActionKind::Key if self.chord.is_none() => "chord",
            _ => return Ok(()),
        };
        Err(Error::usage(format!(
            "action `{}` needs `{}`",
            self.kind, missing
        )))
    }
}

/// Result of an action (§4). `target` is the node as read back after the
/// action, so a `toggle` shows its new `checked`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActionOutcome {
    pub ok: bool,
    pub action: ActionKind,
    pub via: Via,
    pub target: Node,
}

wire_enum!(ActionKind);
wire_enum!(Via);
wire_enum!(MouseButton);

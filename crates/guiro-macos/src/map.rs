//! AX → contracts: `AXRole`/`AXSubrole` → §2 role, attributes → §1 states,
//! `AXActionNames` → §4 actions.
//!
//! Plain data in, plain data out: nothing here calls the Accessibility API,
//! so the tables are tested on every OS the workspace builds on.

use std::collections::BTreeSet;

use guiro_core::{ActionKind, Bounds, Node, Role, Source, State};

/// An `AXValue` as guiro reads it: the CF types that carry text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Text(String),
    Number(f64),
    Bool(bool),
}

/// What one batched read (`AXUIElementCopyMultipleAttributeValues`) and
/// `AXUIElementCopyActionNames` said about an element. `None` is "the element
/// does not have this attribute", which is not the same as `false`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Attrs {
    pub role: Option<String>,
    pub subrole: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub help: Option<String>,
    pub value: Option<Value>,
    pub identifier: Option<String>,
    /// `AXPosition`: top-left, in points, from the top-left of the main display.
    pub position: Option<(f64, f64)>,
    pub size: Option<(f64, f64)>,
    pub enabled: Option<bool>,
    pub focused: Option<bool>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    /// `AXDisclosing`: an outline row shows its children.
    pub disclosing: Option<bool>,
    pub modal: Option<bool>,
    pub minimized: Option<bool>,
    pub busy: Option<bool>,
    pub child_count: usize,
    pub actions: Vec<String>,
}

/// The attributes of one batched read, in the order [`Attrs`] is filled
/// from. `AXChildren` is read whole: the count is its length, and the batch
/// stays one round trip to the application.
pub(crate) const ATTRIBUTES: [&str; 18] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXHelp",
    "AXValue",
    "AXIdentifier",
    "AXPosition",
    "AXSize",
    "AXEnabled",
    "AXFocused",
    "AXSelected",
    "AXExpanded",
    "AXDisclosing",
    "AXModal",
    "AXMinimized",
    "AXElementBusy",
    "AXChildren",
];

/// `AXRole` (+ `AXSubrole`) → §2. Roles from `AXRoleConstants.h` and the
/// ones WebKit and Chromium add for web content (`AXWebArea`, `AXHeading`).
pub(crate) fn role(role: &str, subrole: Option<&str>) -> Role {
    match (role, subrole.unwrap_or("")) {
        ("AXApplication", _) => Role::Application,
        ("AXWindow", "AXDialog" | "AXSystemDialog") | ("AXSheet", _) => Role::Dialog,
        ("AXWindow", _) => Role::Window,
        ("AXButton", "AXToggle") | ("AXCheckBox", "AXToggle" | "AXSwitch") => Role::ToggleButton,
        ("AXButton", "AXSortButton") => Role::ColumnHeader,
        ("AXButton" | "AXMenuButton" | "AXColorWell" | "AXDisclosureTriangle", _) => Role::Button,
        ("AXCheckBox", _) => Role::CheckBox,
        ("AXRadioButton", "AXTabButton") => Role::Tab,
        ("AXRadioButton", _) => Role::RadioButton,
        ("AXPopUpButton" | "AXComboBox", _) => Role::ComboBox,
        ("AXTextField" | "AXTextArea" | "AXDateField", _) => Role::Edit,
        ("AXStaticText", _) => Role::Text,
        ("AXWebArea", _) | ("AXGroup", "AXDocument" | "AXDocumentArticle") => Role::Document,
        ("AXLink", _) => Role::Link,
        ("AXImage", _) => Role::Image,
        ("AXList", _) => Role::List,
        ("AXGroup", "AXListItem") => Role::ListItem,
        ("AXOutline" | "AXBrowser", _) => Role::Tree,
        ("AXRow", "AXOutlineRow") => Role::TreeItem,
        ("AXRow", _) => Role::Row,
        ("AXTable" | "AXGrid", _) => Role::Table,
        ("AXCell", _) => Role::Cell,
        ("AXTabGroup", _) => Role::TabList,
        ("AXGroup", "AXTabPanel") => Role::TabPanel,
        ("AXGroup", "AXApplicationStatus") => Role::StatusBar,
        ("AXMenuBar", _) => Role::MenuBar,
        ("AXMenu", _) => Role::Menu,
        ("AXMenuItem" | "AXMenuBarItem", _) => Role::MenuItem,
        ("AXToolbar", _) => Role::ToolBar,
        ("AXProgressIndicator" | "AXBusyIndicator" | "AXLevelIndicator", _) => Role::ProgressBar,
        ("AXSlider", _) => Role::Slider,
        ("AXIncrementor", _) => Role::SpinButton,
        ("AXScrollBar", _) => Role::ScrollBar,
        ("AXSplitter", _) => Role::Separator,
        ("AXHelpTag", _) => Role::Tooltip,
        ("AXHeading", _) => Role::Heading,
        ("AXGroup" | "AXRadioGroup" | "AXLayoutArea" | "AXListMarker" | "AXRulerMarker", _) => {
            Role::Group
        }
        ("AXScrollArea" | "AXSplitGroup" | "AXDrawer" | "AXPopover", _) => Role::Pane,
        _ => Role::Unknown,
    }
}

fn is_checkable(role: Role) -> bool {
    matches!(
        role,
        Role::CheckBox | Role::ToggleButton | Role::RadioButton
    )
}

/// The `AXValue` of a check box, radio button or tab: 0 off, 1 on, 2 mixed.
fn check_state(value: Option<&Value>) -> Option<i64> {
    match value? {
        #[allow(clippy::cast_possible_truncation)]
        Value::Number(number) => Some(number.round() as i64),
        Value::Bool(on) => Some(i64::from(*on)),
        Value::Text(_) => None,
    }
}

/// `Some(expanded)` when the element can be expanded: `AXDisclosing` (outline
/// rows), else `AXExpanded`, when true or on a role that opens — Chromium
/// answers `false` for both on every web element.
fn expansion(attrs: &Attrs, role: Role) -> Option<bool> {
    // A menu bar item has no `AXExpanded`: its menu is open while it is
    // `AXSelected` (TextEdit's Format menu, macOS 26).
    if attrs.role.as_deref() == Some("AXMenuBarItem") {
        return Some(attrs.selected == Some(true));
    }
    match attrs.disclosing.or(attrs.expanded) {
        Some(true) => Some(true),
        Some(false)
            if matches!(
                role,
                Role::ComboBox
                    | Role::TreeItem
                    | Role::Row
                    | Role::MenuItem
                    | Role::Button
                    | Role::ToggleButton
            ) =>
        {
            Some(false)
        }
        _ => None,
    }
}

/// An element without a size, or a minimized window, is not on the screen.
fn offscreen(attrs: &Attrs) -> bool {
    attrs.minimized == Some(true)
        || attrs
            .size
            .is_some_and(|(w, h)| w.abs() < f64::EPSILON || h.abs() < f64::EPSILON)
}

pub(crate) fn states(attrs: &Attrs, role: Role) -> BTreeSet<State> {
    let mut out = BTreeSet::new();
    let mut set = |on: bool, state: State| {
        if on {
            out.insert(state);
        }
    };
    // Static text and groups have no `AXEnabled`: absent is enabled.
    let enabled = attrs.enabled != Some(false);
    set(enabled, State::Enabled);
    let offscreen = offscreen(attrs);
    set(!offscreen, State::Visible);
    set(!offscreen, State::Showing);
    set(offscreen, State::Offscreen);
    set(attrs.focused == Some(true), State::Focused);
    let check = check_state(attrs.value.as_ref());
    if role == Role::Tab {
        set(true, State::Selectable);
        set(check == Some(1), State::Selected);
    } else {
        set(attrs.selected.is_some(), State::Selectable);
        set(attrs.selected == Some(true), State::Selected);
    }
    if is_checkable(role) {
        set(true, State::Checkable);
        set(check == Some(1), State::Checked);
        set(check == Some(2), State::Mixed);
    }
    let expanded = expansion(attrs, role);
    set(expanded.is_some(), State::Expandable);
    set(expanded == Some(true), State::Expanded);
    set(role == Role::Edit && enabled, State::Editable);
    set(attrs.modal == Some(true), State::Modal);
    set(attrs.busy == Some(true), State::Busy);
    // A password field: AX gives its text as bullets, and the marks must draw bullets too.
    set(
        attrs.subrole.as_deref() == Some("AXSecureTextField"),
        State::Protected,
    );
    out
}

/// `AXActionNames` → §4, in §4 order. `AXPress` is `toggle` on what checks
/// and `select` on radio buttons and tabs; an outline row with
/// `AXDisclosing` can be expanded or collapsed (batch 14 sets the attribute).
pub(crate) fn actions(attrs: &Attrs, role: Role) -> Vec<ActionKind> {
    let mut out = Vec::new();
    for name in &attrs.actions {
        match name.as_str() {
            "AXPress" => {
                out.push(match role {
                    Role::CheckBox | Role::ToggleButton => ActionKind::Toggle,
                    Role::RadioButton | Role::Tab => ActionKind::Select,
                    _ => ActionKind::Invoke,
                });
            }
            "AXPick" => {
                out.push(ActionKind::Select);
            }
            "AXShowMenu" if matches!(role, Role::ComboBox | Role::MenuItem) => {
                out.push(ActionKind::Expand);
            }
            "AXRaise" => {
                out.push(ActionKind::Focus);
            }
            "AXScrollToVisible" => {
                out.push(ActionKind::ScrollIntoView);
            }
            _ => {}
        }
    }
    match expansion(attrs, role) {
        Some(true) => {
            out.push(ActionKind::Collapse);
        }
        Some(false) => {
            out.push(ActionKind::Expand);
        }
        None => {}
    }
    if role == Role::Edit && attrs.enabled != Some(false) {
        out.push(ActionKind::SetValue);
    }
    SECTION_FOUR
        .into_iter()
        .filter(|kind| out.contains(kind))
        .collect()
}

/// The semantic actions in §4 order: the order of `actions` in a node.
const SECTION_FOUR: [ActionKind; 8] = [
    ActionKind::Invoke,
    ActionKind::Focus,
    ActionKind::SetValue,
    ActionKind::Toggle,
    ActionKind::Expand,
    ActionKind::Collapse,
    ActionKind::Select,
    ActionKind::ScrollIntoView,
];

fn kept(text: Option<&String>) -> Option<String> {
    text.map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn number_text(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        #[allow(clippy::cast_possible_truncation)]
        let whole = number as i64;
        whole.to_string()
    } else {
        format!("{number}")
    }
}

/// `AXPosition` + `AXSize` in points, rounded (§1: points on macOS).
pub(crate) fn bounds(attrs: &Attrs) -> Option<Bounds> {
    let (x, y) = attrs.position?;
    let (w, h) = attrs.size?;
    #[allow(clippy::cast_possible_truncation)]
    let round = |v: f64| v.round() as i32;
    Some(Bounds {
        x: round(x),
        y: round(y),
        w: round(w),
        h: round(h),
    })
}

/// The name of a table or outline row without a title of its own: the
/// first static text in its cells, which is what VoiceOver reads (the
/// sidebar of System Settings: `AXRow > AXCell > AXStaticText "General"`).
pub(crate) fn row_name(texts: &[Option<String>]) -> Option<String> {
    texts.iter().find_map(|text| kept(text.as_ref()))
}

/// One element as §1 sees it. `name` is `AXTitle`, else `AXDescription`
/// (icon buttons), else the text of a static text; `description` is the
/// `AXDescription` not used as the name, else `AXHelp`. `class` is the
/// `AXSubrole` — the nearest AX has to a toolkit class.
pub(crate) fn node(attrs: &Attrs, app: Option<String>, pid: Option<u32>) -> Node {
    let native = attrs.role.clone().unwrap_or_else(|| "AXUnknown".to_owned());
    let role = role(&native, attrs.subrole.as_deref());
    let mut node = Node::new(role, Source::A11y);
    let title = kept(attrs.title.as_ref());
    let description = kept(attrs.description.as_ref());
    let text = match &attrs.value {
        Some(Value::Text(text)) => kept(Some(text)),
        _ => None,
    };
    let (name, description) = match (title, description) {
        (Some(title), description) => (Some(title), description),
        (None, Some(description)) => (Some(description), None),
        (None, None) if role == Role::Text => (text.clone(), None),
        (None, None) => (None, None),
    };
    node.description = description.or_else(|| kept(attrs.help.as_ref()));
    node.value = match &attrs.value {
        // The text of a static text is its name already.
        Some(Value::Text(_)) if role == Role::Text && name == text => None,
        Some(Value::Text(_)) => text,
        // A check box, radio button or tab says its value through states.
        Some(Value::Number(_) | Value::Bool(_)) if is_checkable(role) || role == Role::Tab => None,
        Some(Value::Number(number)) => Some(number_text(*number)),
        Some(Value::Bool(_)) | None => None,
    };
    node.name = name;
    node.native_role = Some(native);
    node.class = kept(attrs.subrole.as_ref());
    node.native_id = kept(attrs.identifier.as_ref());
    node.app = app;
    node.pid = pid;
    node.bounds = bounds(attrs);
    node.states = states(attrs, role);
    node.actions = actions(attrs, role);
    node.child_count = attrs.child_count;
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(role: &str, subrole: Option<&str>) -> Attrs {
        Attrs {
            role: Some(role.to_owned()),
            subrole: subrole.map(str::to_owned),
            ..Attrs::default()
        }
    }

    #[test]
    fn every_normalized_role_is_covered() {
        let witnesses = [
            (Role::Application, ("AXApplication", None)),
            (Role::Window, ("AXWindow", Some("AXStandardWindow"))),
            (Role::Dialog, ("AXWindow", Some("AXDialog"))),
            (Role::Pane, ("AXScrollArea", None)),
            (Role::Group, ("AXGroup", None)),
            (Role::Button, ("AXButton", None)),
            (Role::ToggleButton, ("AXCheckBox", Some("AXSwitch"))),
            (Role::CheckBox, ("AXCheckBox", None)),
            (Role::RadioButton, ("AXRadioButton", None)),
            (Role::ComboBox, ("AXPopUpButton", None)),
            (Role::Edit, ("AXTextField", None)),
            (Role::Text, ("AXStaticText", None)),
            (Role::Document, ("AXWebArea", None)),
            (Role::Link, ("AXLink", None)),
            (Role::Image, ("AXImage", None)),
            (Role::List, ("AXList", None)),
            (Role::ListItem, ("AXGroup", Some("AXListItem"))),
            (Role::Tree, ("AXOutline", None)),
            (Role::TreeItem, ("AXRow", Some("AXOutlineRow"))),
            (Role::Table, ("AXTable", None)),
            (Role::Row, ("AXRow", Some("AXTableRow"))),
            (Role::Cell, ("AXCell", None)),
            (Role::ColumnHeader, ("AXButton", Some("AXSortButton"))),
            (Role::TabList, ("AXTabGroup", None)),
            (Role::Tab, ("AXRadioButton", Some("AXTabButton"))),
            (Role::TabPanel, ("AXGroup", Some("AXTabPanel"))),
            (Role::MenuBar, ("AXMenuBar", None)),
            (Role::Menu, ("AXMenu", None)),
            (Role::MenuItem, ("AXMenuItem", None)),
            (Role::ToolBar, ("AXToolbar", None)),
            (Role::StatusBar, ("AXGroup", Some("AXApplicationStatus"))),
            (Role::ProgressBar, ("AXProgressIndicator", None)),
            (Role::Slider, ("AXSlider", None)),
            (Role::SpinButton, ("AXIncrementor", None)),
            (Role::ScrollBar, ("AXScrollBar", None)),
            (Role::Separator, ("AXSplitter", None)),
            (Role::Tooltip, ("AXHelpTag", None)),
            (Role::Heading, ("AXHeading", None)),
            (Role::Unknown, ("AXValueIndicator", None)),
        ];
        for (want, (native, subrole)) in witnesses {
            assert_eq!(role(native, subrole), want, "{native} / {subrole:?}");
        }
        let covered: BTreeSet<Role> = witnesses.iter().map(|(role, _)| *role).collect();
        assert_eq!(covered.len(), 39, "every role of §2");
    }

    /// Measured on macOS 26: the login field of a dialog is an `AXTextField` whose
    /// `AXSubrole` is `AXSecureTextField`.
    #[test]
    fn a_secure_text_field_is_protected() {
        let secure = of("AXTextField", Some("AXSecureTextField"));
        assert_eq!(role("AXTextField", Some("AXSecureTextField")), Role::Edit);
        assert!(states(&secure, Role::Edit).contains(&State::Protected));
        assert!(!states(&of("AXTextField", None), Role::Edit).contains(&State::Protected));
    }

    #[test]
    fn a_static_text_is_named_by_its_text() {
        let attrs = Attrs {
            value: Some(Value::Text("Recents".to_owned())),
            ..of("AXStaticText", None)
        };
        let node = node(&attrs, Some("Finder".to_owned()), Some(42));
        assert_eq!(node.role, Role::Text);
        assert_eq!(node.name.as_deref(), Some("Recents"));
        assert_eq!(node.value, None);
        assert_eq!(node.native_role.as_deref(), Some("AXStaticText"));
        assert_eq!(node.app.as_deref(), Some("Finder"));
    }

    #[test]
    fn an_icon_button_is_named_by_its_description() {
        let attrs = Attrs {
            title: Some(String::new()),
            description: Some("close button".to_owned()),
            help: Some("Close this window".to_owned()),
            actions: vec!["AXPress".to_owned()],
            enabled: Some(true),
            ..of("AXButton", Some("AXCloseButton"))
        };
        let node = node(&attrs, None, None);
        assert_eq!(node.name.as_deref(), Some("close button"));
        assert_eq!(node.description.as_deref(), Some("Close this window"));
        assert_eq!(node.class.as_deref(), Some("AXCloseButton"));
        assert_eq!(node.actions, [ActionKind::Invoke]);
    }

    #[test]
    fn a_check_box_says_its_value_through_states() {
        let attrs = Attrs {
            title: Some("Wrap".to_owned()),
            value: Some(Value::Number(2.0)),
            enabled: Some(false),
            actions: vec!["AXPress".to_owned()],
            ..of("AXCheckBox", None)
        };
        let node = node(&attrs, None, None);
        assert_eq!(node.value, None);
        let got: Vec<_> = node.states.iter().map(ToString::to_string).collect();
        assert_eq!(got, ["visible", "showing", "checkable", "mixed"]);
        assert_eq!(node.actions, [ActionKind::Toggle]);
    }

    #[test]
    fn states_follow_section_one_order() {
        let attrs = Attrs {
            focused: Some(true),
            selected: Some(true),
            disclosing: Some(true),
            busy: Some(true),
            ..of("AXRow", Some("AXOutlineRow"))
        };
        let got: Vec<_> = states(&attrs, Role::TreeItem)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            got,
            [
                "enabled",
                "visible",
                "showing",
                "focused",
                "selectable",
                "selected",
                "expandable",
                "expanded",
                "busy"
            ]
        );
        assert_eq!(actions(&attrs, Role::TreeItem), [ActionKind::Collapse]);
    }

    #[test]
    fn a_minimized_window_or_an_empty_element_is_offscreen() {
        let window = Attrs {
            minimized: Some(true),
            ..of("AXWindow", Some("AXStandardWindow"))
        };
        assert!(node(&window, None, None).is_hidden());
        let empty = Attrs {
            position: Some((10.0, 10.0)),
            size: Some((0.0, 20.0)),
            ..of("AXGroup", None)
        };
        assert!(node(&empty, None, None).is_hidden());
        let shown = Attrs {
            position: Some((10.4, 9.6)),
            size: Some((80.0, 24.5)),
            ..of("AXGroup", None)
        };
        let node = node(&shown, None, None);
        assert!(!node.is_hidden());
        assert_eq!(
            node.bounds,
            Some(Bounds {
                x: 10,
                y: 10,
                w: 80,
                h: 25
            })
        );
    }

    #[test]
    fn values_keep_text_and_numbers() {
        let field = Attrs {
            description: Some("Search".to_owned()),
            value: Some(Value::Text("notes".to_owned())),
            ..of("AXTextField", Some("AXSearchField"))
        };
        let node = node(&field, None, None);
        assert_eq!(node.name.as_deref(), Some("Search"));
        assert_eq!(node.value.as_deref(), Some("notes"));
        assert!(node.has_state(State::Editable));
        assert_eq!(node.actions, [ActionKind::SetValue]);
        let slider = Attrs {
            value: Some(Value::Number(0.5)),
            ..of("AXSlider", None)
        };
        assert_eq!(
            super::node(&slider, None, None).value.as_deref(),
            Some("0.5")
        );
        let level = Attrs {
            value: Some(Value::Number(3.0)),
            ..of("AXLevelIndicator", None)
        };
        assert_eq!(super::node(&level, None, None).value.as_deref(), Some("3"));
    }

    /// Measured on Electron 45: every web element answers `AXExpanded` and
    /// `AXDisclosing` false.
    #[test]
    fn a_collapsed_flag_on_web_content_is_not_expandable() {
        let link = Attrs {
            expanded: Some(false),
            disclosing: Some(false),
            actions: vec!["AXPress".to_owned()],
            ..of("AXLink", None)
        };
        let node = node(&link, None, None);
        assert!(!node.has_state(State::Expandable));
        assert_eq!(node.actions, [ActionKind::Invoke]);
        let combo = Attrs {
            expanded: Some(false),
            ..of("AXComboBox", None)
        };
        assert_eq!(actions(&combo, Role::ComboBox), [ActionKind::Expand]);
    }

    #[test]
    fn actions_map_to_section_four_once() {
        let popup = Attrs {
            actions: vec![
                "AXPress".to_owned(),
                "AXShowMenu".to_owned(),
                "AXCancel".to_owned(),
            ],
            ..of("AXPopUpButton", None)
        };
        assert_eq!(
            actions(&popup, Role::ComboBox),
            [ActionKind::Invoke, ActionKind::Expand]
        );
        let tab = Attrs {
            value: Some(Value::Number(1.0)),
            actions: vec!["AXPress".to_owned()],
            ..of("AXRadioButton", Some("AXTabButton"))
        };
        let node = node(&tab, None, None);
        assert_eq!(node.actions, [ActionKind::Select]);
        assert!(node.has_state(State::Selected));
        let window = Attrs {
            actions: vec!["AXRaise".to_owned()],
            ..of("AXWindow", None)
        };
        assert_eq!(actions(&window, Role::Window), [ActionKind::Focus]);
    }

    #[test]
    fn a_row_is_named_by_its_first_text() {
        let texts = [None, Some("  ".to_owned()), Some("General".to_owned())];
        assert_eq!(row_name(&texts).as_deref(), Some("General"));
        assert_eq!(row_name(&[None]), None);
    }

    #[test]
    fn a_menu_bar_item_is_expanded_while_selected() {
        let mut attrs = Attrs {
            role: Some("AXMenuBarItem".to_owned()),
            selected: Some(true),
            ..Attrs::default()
        };
        assert!(states(&attrs, Role::MenuItem).contains(&State::Expanded));
        attrs.selected = Some(false);
        let closed = states(&attrs, Role::MenuItem);
        assert!(closed.contains(&State::Expandable) && !closed.contains(&State::Expanded));
    }
}

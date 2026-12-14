//! UIA → contracts: ControlType → §2 role, element properties → §1 states,
//! patterns → §4 actions.
//!
//! Plain data in, plain data out: nothing here touches COM, so the tables are
//! tested on every OS the workspace builds on.

use std::collections::BTreeSet;

use guiro_core::{ActionKind, Bounds, Node, Role, Source, State};

/// `UIA_*ControlTypeId` (UIAutomationClient.h): 50000 + index into
/// [`CONTROL_TYPES`].
pub(crate) const BUTTON: i32 = 50000;
pub(crate) const CUSTOM: i32 = 50025;
pub(crate) const PANE: i32 = 50033;
pub(crate) const GROUP: i32 = 50026;
pub(crate) const TEXT: i32 = 50020;
pub(crate) const WINDOW: i32 = 50032;

/// Programmatic ControlType names, in id order from 50000. `native_role` is
/// this name rather than `LocalizedControlType`: the localized one changes
/// with the UI language, and a selector on `native_role` must not.
const CONTROL_TYPES: [&str; 41] = [
    "Button",
    "Calendar",
    "CheckBox",
    "ComboBox",
    "Edit",
    "Hyperlink",
    "Image",
    "ListItem",
    "List",
    "Menu",
    "MenuBar",
    "MenuItem",
    "ProgressBar",
    "RadioButton",
    "ScrollBar",
    "Slider",
    "Spinner",
    "StatusBar",
    "Tab",
    "TabItem",
    "Text",
    "ToolBar",
    "ToolTip",
    "Tree",
    "TreeItem",
    "Custom",
    "Group",
    "Thumb",
    "DataGrid",
    "DataItem",
    "Document",
    "SplitButton",
    "Window",
    "Pane",
    "Header",
    "HeaderItem",
    "Table",
    "TitleBar",
    "Separator",
    "SemanticZoom",
    "AppBar",
];

/// MSAA roles (`ROLE_SYSTEM_*`, oleacc.h) that say more than the ControlType
/// UIA derived from them.
const MSAA_CELL: u32 = 0x1d;
const MSAA_PROPERTY_PAGE: u32 = 0x26;

/// MSAA `STATE_SYSTEM_DEFAULT`: the button Enter presses.
const MSAA_DEFAULT: u32 = 0x100;
/// MSAA `STATE_SYSTEM_PROTECTED`: a password field of an old Win32 control.
const MSAA_PROTECTED: u32 = 0x2000_0000;

/// `ToggleState_On` / `ToggleState_Indeterminate`.
const TOGGLE_ON: i32 = 1;
const TOGGLE_INDETERMINATE: i32 = 2;
/// `ExpandCollapseState_Expanded` / `_PartiallyExpanded` / `_LeafNode`.
const EXPANDED: i32 = 1;
const PARTIALLY_EXPANDED: i32 = 2;
const LEAF_NODE: i32 = 3;

/// Everything guiro reads from one element, as the cache request returned
/// it (`uia.rs` fills it; unsupported properties stay at their default).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Props {
    pub control_type: i32,
    pub name: Option<String>,
    pub help_text: Option<String>,
    pub full_description: Option<String>,
    pub automation_id: Option<String>,
    pub class_name: Option<String>,
    pub pid: Option<u32>,
    pub bounds: Option<Bounds>,
    pub enabled: bool,
    pub offscreen: bool,
    pub keyboard_focusable: bool,
    pub has_focus: bool,
    pub is_dialog: bool,
    pub modal: bool,
    /// `IsPassword`: an edit that hides what is typed.
    pub password: bool,
    /// `HeadingLevel` is set and is not `HeadingLevel_None`.
    pub heading: bool,
    // Pattern availability (`Is*PatternAvailable`).
    pub invoke: bool,
    pub toggle: bool,
    pub expand_collapse: bool,
    pub selection_item: bool,
    pub value: bool,
    pub range_value: bool,
    pub scroll_item: bool,
    pub grid_item: bool,
    // Pattern properties.
    pub toggle_state: Option<i32>,
    pub expand_state: Option<i32>,
    pub selected: bool,
    pub value_text: Option<String>,
    pub value_read_only: bool,
    pub range_number: Option<f64>,
    pub range_read_only: bool,
    // `LegacyIAccessible` (MSAA): the fallback for old Win32/VB controls.
    pub legacy_name: Option<String>,
    pub legacy_value: Option<String>,
    pub legacy_role: Option<u32>,
    pub legacy_state: Option<u32>,
    /// `LegacyIAccessible.DefaultAction` (`Press`, `Check`, `Open`): what
    /// `DoDefaultAction` does — the semantic `invoke` of an element without
    /// the Invoke pattern (batch 12).
    pub legacy_default_action: Option<String>,
}

/// The ControlType's programmatic name (`native_role`).
pub(crate) fn control_type_name(id: i32) -> Option<&'static str> {
    usize::try_from(id - BUTTON)
        .ok()
        .and_then(|index| CONTROL_TYPES.get(index).copied())
}

/// §2 role. UIA has no ControlType for some §2 roles; those come from what
/// else the element says: a Button with the Toggle pattern is a
/// `toggle_button`, a Window that is a dialog (`IsDialog`, or modal) a
/// `dialog`, Text with a heading level a `heading`, a grid item of a custom
/// type a `cell`, and an MSAA property page a `tab_panel`.
pub(crate) fn role(props: &Props) -> Role {
    match props.control_type {
        BUTTON if props.toggle => Role::ToggleButton,
        BUTTON | 50031 => Role::Button,
        50001 => Role::Table,
        50002 => Role::CheckBox,
        50003 => Role::ComboBox,
        50004 => Role::Edit,
        50005 => Role::Link,
        50006 => Role::Image,
        50007 => Role::ListItem,
        50008 => Role::List,
        50009 => Role::Menu,
        50010 => Role::MenuBar,
        50011 => Role::MenuItem,
        50012 => Role::ProgressBar,
        50013 => Role::RadioButton,
        50014 => Role::ScrollBar,
        50015 => Role::Slider,
        50016 => Role::SpinButton,
        50017 => Role::StatusBar,
        50018 => Role::TabList,
        50019 => Role::Tab,
        TEXT if props.heading => Role::Heading,
        TEXT => Role::Text,
        50021 | 50040 => Role::ToolBar,
        50022 => Role::Tooltip,
        50023 => Role::Tree,
        50024 => Role::TreeItem,
        CUSTOM if props.grid_item || props.legacy_role == Some(MSAA_CELL) => Role::Cell,
        GROUP | PANE | CUSTOM if props.legacy_role == Some(MSAA_PROPERTY_PAGE) => Role::TabPanel,
        GROUP | 50034 | 50037 => Role::Group,
        50028 | 50036 => Role::Table,
        50029 => Role::Row,
        50030 => Role::Document,
        WINDOW if props.is_dialog || props.modal => Role::Dialog,
        WINDOW => Role::Window,
        PANE | 50039 => Role::Pane,
        50035 => Role::ColumnHeader,
        50038 => Role::Separator,
        // Custom without anything better, Thumb, and ids newer than this table.
        _ => Role::Unknown,
    }
}

/// §1 states, in §1 order (a `BTreeSet`).
pub(crate) fn states(props: &Props) -> BTreeSet<State> {
    let mut out = BTreeSet::new();
    let mut set = |on: bool, state: State| {
        if on {
            out.insert(state);
        }
    };
    set(props.enabled, State::Enabled);
    // UIA says only whether an element is scrolled or clipped out of view;
    // everything else is on screen.
    set(!props.offscreen, State::Visible);
    set(!props.offscreen, State::Showing);
    set(props.offscreen, State::Offscreen);
    set(props.keyboard_focusable, State::Focusable);
    set(props.has_focus, State::Focused);
    set(props.selection_item, State::Selectable);
    set(props.selection_item && props.selected, State::Selected);
    // Pattern properties are read only with their pattern: UIA answers a
    // default for the rest (`ToggleState` of a plain pane is Indeterminate).
    set(props.toggle, State::Checkable);
    set(
        props.toggle && props.toggle_state == Some(TOGGLE_ON),
        State::Checked,
    );
    set(
        props.toggle && props.toggle_state == Some(TOGGLE_INDETERMINATE),
        State::Mixed,
    );
    let expandable = props.expand_collapse && props.expand_state != Some(LEAF_NODE);
    set(expandable, State::Expandable);
    set(
        expandable && matches!(props.expand_state, Some(EXPANDED | PARTIALLY_EXPANDED)),
        State::Expanded,
    );
    set(props.value && !props.value_read_only, State::Editable);
    set(props.value && props.value_read_only, State::ReadOnly);
    set(props.modal, State::Modal);
    set(
        props
            .legacy_state
            .is_some_and(|state| state & MSAA_DEFAULT != 0),
        State::Default,
    );
    set(
        props.password
            || props
                .legacy_state
                .is_some_and(|state| state & MSAA_PROTECTED != 0),
        State::Protected,
    );
    out
}

/// §4 actions the element's patterns can carry out, in §4 order. Batch 12
/// performs them; batch 11 only reports them.
pub(crate) fn actions(props: &Props) -> Vec<ActionKind> {
    let expandable = props.expand_collapse && props.expand_state != Some(LEAF_NODE);
    let settable =
        (props.value && !props.value_read_only) || (props.range_value && !props.range_read_only);
    [
        (invokable(props), ActionKind::Invoke),
        (props.keyboard_focusable, ActionKind::Focus),
        (settable, ActionKind::SetValue),
        (props.toggle, ActionKind::Toggle),
        (expandable, ActionKind::Expand),
        (expandable, ActionKind::Collapse),
        (props.selection_item, ActionKind::Select),
        (props.scroll_item, ActionKind::ScrollIntoView),
    ]
    .into_iter()
    .filter_map(|(on, kind)| on.then_some(kind))
    .collect()
}

/// `invoke` is the Invoke pattern, else MSAA's default action (batch 12
/// task 1: `LegacyIAccessible.DoDefaultAction` is the spare semantic path).
pub(crate) fn invokable(props: &Props) -> bool {
    props.invoke
        || props
            .legacy_default_action
            .as_deref()
            .is_some_and(|action| !action.trim().is_empty())
}

/// The §1 node for an element. `name` and `value` fall back to MSAA
/// (`LegacyIAccessible`) when UIA has none: old Win32/VB controls keep them
/// only there.
pub(crate) fn node(props: &Props, app: Option<String>, child_count: usize) -> Node {
    let mut node = Node::new(role(props), Source::A11y);
    node.native_role = control_type_name(props.control_type).map(str::to_owned);
    node.name = kept(props.name.clone()).or_else(|| kept(props.legacy_name.clone()));
    node.description =
        kept(props.full_description.clone()).or_else(|| kept(props.help_text.clone()));
    node.value = value(props);
    node.native_id = kept(props.automation_id.clone());
    node.class = kept(props.class_name.clone());
    node.app = app;
    node.pid = props.pid;
    node.bounds = props.bounds;
    node.states = states(props);
    node.actions = actions(props);
    node.child_count = child_count;
    node
}

fn value(props: &Props) -> Option<String> {
    if props.value
        && let Some(text) = kept(props.value_text.clone())
    {
        return Some(text);
    }
    if props.range_value
        && let Some(number) = props.range_number
    {
        return Some(number_text(number));
    }
    kept(props.legacy_value.clone())
}

/// `42`, not `42.0`; fractions as Rust prints them.
fn number_text(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{number:.0}")
    } else {
        number.to_string()
    }
}

/// §1: a field the OS left empty is absent, not `""`.
fn kept(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.is_empty())
}

/// `BoundingRectangle` → §1 `bounds`. An empty rectangle is what UIA answers
/// for an element that has no place on screen: no bounds, not a 0×0 box.
pub(crate) fn bounds(left: i32, top: i32, right: i32, bottom: i32) -> Option<Bounds> {
    let w = right.checked_sub(left)?;
    let h = bottom.checked_sub(top)?;
    (w > 0 && h > 0).then_some(Bounds {
        x: left,
        y: top,
        w,
        h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(control_type: i32) -> Props {
        Props {
            control_type,
            ..Props::default()
        }
    }

    /// The application node is built by the provider from a process (`apps`),
    /// not from a ControlType; every other §2 role has a witness here.
    #[test]
    fn every_normalized_role_is_covered() {
        let witnesses: [(Role, Props); 38] = [
            (Role::Window, of(WINDOW)),
            (
                Role::Dialog,
                Props {
                    is_dialog: true,
                    ..of(WINDOW)
                },
            ),
            (Role::Pane, of(PANE)),
            (Role::Group, of(GROUP)),
            (Role::Button, of(BUTTON)),
            (
                Role::ToggleButton,
                Props {
                    toggle: true,
                    ..of(BUTTON)
                },
            ),
            (Role::CheckBox, of(50002)),
            (Role::RadioButton, of(50013)),
            (Role::ComboBox, of(50003)),
            (Role::Edit, of(50004)),
            (Role::Text, of(TEXT)),
            (Role::Document, of(50030)),
            (Role::Link, of(50005)),
            (Role::Image, of(50006)),
            (Role::List, of(50008)),
            (Role::ListItem, of(50007)),
            (Role::Tree, of(50023)),
            (Role::TreeItem, of(50024)),
            (Role::Table, of(50036)),
            (Role::Row, of(50029)),
            (
                Role::Cell,
                Props {
                    grid_item: true,
                    ..of(CUSTOM)
                },
            ),
            (Role::ColumnHeader, of(50035)),
            (Role::TabList, of(50018)),
            (Role::Tab, of(50019)),
            (
                Role::TabPanel,
                Props {
                    legacy_role: Some(MSAA_PROPERTY_PAGE),
                    ..of(PANE)
                },
            ),
            (Role::MenuBar, of(50010)),
            (Role::Menu, of(50009)),
            (Role::MenuItem, of(50011)),
            (Role::ToolBar, of(50021)),
            (Role::StatusBar, of(50017)),
            (Role::ProgressBar, of(50012)),
            (Role::Slider, of(50015)),
            (Role::SpinButton, of(50016)),
            (Role::ScrollBar, of(50014)),
            (Role::Separator, of(50038)),
            (Role::Tooltip, of(50022)),
            (
                Role::Heading,
                Props {
                    heading: true,
                    ..of(TEXT)
                },
            ),
            (Role::Unknown, of(50027)),
        ];
        for (want, props) in &witnesses {
            assert_eq!(
                role(props),
                *want,
                "{:?}",
                control_type_name(props.control_type)
            );
        }
        // 39 roles in §2: the 38 above and `application` (provider.rs).
        let covered: BTreeSet<Role> = witnesses.iter().map(|(role, _)| *role).collect();
        assert_eq!(covered.len() + 1, 39);
        assert!(!covered.contains(&Role::Application));
    }

    #[test]
    fn every_control_type_has_a_name_and_a_role() {
        for (index, name) in CONTROL_TYPES.iter().enumerate() {
            let id = BUTTON + i32::try_from(index).unwrap();
            assert_eq!(control_type_name(id), Some(*name));
            let role = role(&of(id));
            // Only Custom and Thumb carry no meaning of their own.
            assert_eq!(
                role == Role::Unknown,
                matches!(*name, "Custom" | "Thumb"),
                "{name} -> {role}"
            );
        }
        assert_eq!(control_type_name(BUTTON - 1), None);
        assert_eq!(control_type_name(BUTTON + 41), None);
        assert_eq!(role(&of(50041)), Role::Unknown);
    }

    #[test]
    fn states_follow_section_one_order() {
        let props = Props {
            enabled: true,
            keyboard_focusable: true,
            toggle: true,
            toggle_state: Some(TOGGLE_INDETERMINATE),
            legacy_state: Some(MSAA_DEFAULT | 0x10),
            ..of(50002)
        };
        let got: Vec<_> = states(&props).iter().map(ToString::to_string).collect();
        assert_eq!(
            got,
            [
                "enabled",
                "visible",
                "showing",
                "focusable",
                "checkable",
                "mixed",
                "default"
            ]
        );
    }

    /// Measured on Notepad (Windows 11): every pane answers `ToggleState`
    /// Indeterminate without having the Toggle pattern.
    #[test]
    fn a_toggle_state_without_the_pattern_is_ignored() {
        let pane = Props {
            toggle_state: Some(TOGGLE_INDETERMINATE),
            ..of(PANE)
        };
        assert!(!states(&pane).contains(&State::Mixed));
        assert!(!states(&pane).contains(&State::Checkable));
    }

    #[test]
    fn offscreen_elements_are_hidden() {
        let props = Props {
            offscreen: true,
            ..of(BUTTON)
        };
        let node = node(&props, None, 0);
        assert!(node.is_hidden());
        assert!(node.has_state(State::Offscreen));
        assert!(!node.has_state(State::Visible));
    }

    #[test]
    fn a_leaf_tree_item_is_not_expandable() {
        let leaf = Props {
            expand_collapse: true,
            expand_state: Some(LEAF_NODE),
            ..of(50024)
        };
        assert!(!states(&leaf).contains(&State::Expandable));
        assert!(!actions(&leaf).contains(&ActionKind::Expand));
        let open = Props {
            expand_state: Some(PARTIALLY_EXPANDED),
            ..leaf
        };
        assert!(states(&open).contains(&State::Expanded));
        assert_eq!(actions(&open), [ActionKind::Expand, ActionKind::Collapse]);
    }

    #[test]
    fn actions_follow_the_patterns_in_section_four_order() {
        let props = Props {
            scroll_item: true,
            selection_item: true,
            invoke: true,
            keyboard_focusable: true,
            value: true,
            ..of(50007)
        };
        assert_eq!(
            actions(&props),
            [
                ActionKind::Invoke,
                ActionKind::Focus,
                ActionKind::SetValue,
                ActionKind::Select,
                ActionKind::ScrollIntoView
            ]
        );
        let read_only = Props {
            value: true,
            value_read_only: true,
            ..of(50004)
        };
        assert_eq!(actions(&read_only), []);
        assert!(states(&read_only).contains(&State::ReadOnly));
    }

    #[test]
    fn a_password_edit_is_protected() {
        let uia = Props {
            password: true,
            ..of(50004)
        };
        assert!(states(&uia).contains(&State::Protected));
        let msaa = Props {
            legacy_state: Some(0x2000_0000),
            ..of(50004)
        };
        assert!(states(&msaa).contains(&State::Protected));
        assert!(!states(&of(50004)).contains(&State::Protected));
    }

    #[test]
    fn name_and_value_fall_back_to_msaa() {
        let props = Props {
            name: Some(String::new()),
            legacy_name: Some("OK".to_owned()),
            legacy_value: Some("7".to_owned()),
            ..of(BUTTON)
        };
        let node = node(&props, Some("legacy".to_owned()), 0);
        assert_eq!(node.name.as_deref(), Some("OK"));
        assert_eq!(node.value.as_deref(), Some("7"));
        assert_eq!(node.native_role.as_deref(), Some("Button"));

        let both = Props {
            name: Some("Save".to_owned()),
            value: true,
            value_text: Some("a.txt".to_owned()),
            ..props
        };
        let node = map_node(&both);
        assert_eq!(node.name.as_deref(), Some("Save"));
        assert_eq!(node.value.as_deref(), Some("a.txt"));
    }

    fn map_node(props: &Props) -> Node {
        node(props, None, 0)
    }

    #[test]
    fn a_range_value_is_printed_without_a_needless_fraction() {
        let mut props = Props {
            range_value: true,
            range_number: Some(42.0),
            ..of(50015)
        };
        assert_eq!(map_node(&props).value.as_deref(), Some("42"));
        props.range_number = Some(0.5);
        assert_eq!(map_node(&props).value.as_deref(), Some("0.5"));
    }

    #[test]
    fn an_empty_rectangle_has_no_bounds() {
        assert_eq!(bounds(0, 0, 0, 0), None);
        assert_eq!(bounds(10, 10, 5, 20), None);
        assert_eq!(
            bounds(-8, 10, 92, 40),
            Some(Bounds {
                x: -8,
                y: 10,
                w: 100,
                h: 30
            })
        );
    }
}

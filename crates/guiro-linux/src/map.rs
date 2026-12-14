//! Mapping tables from AT-SPI to the normalized model (contracts.md §1, §2).

use std::collections::BTreeSet;

use atspi::{Interface, InterfaceSet, Role as AtspiRole, State as AtspiState, StateSet};
use guiro_core::{ActionKind, Role, State};

/// AT-SPI role and states → §2 role. GTK4 reports every text input
/// (`GtkEntry`, `GtkTextView`, `GtkSourceView`) as `text`, the role of a
/// label too; only the `editable` state tells them apart, as `entry` does in
/// GTK3. An editable `text` is an `edit`, as on UIA and AX.
pub(crate) fn role_of(native: AtspiRole, state: StateSet) -> Role {
    if native == AtspiRole::Text && state.contains(AtspiState::Editable) {
        return Role::Edit;
    }
    role(native)
}

/// AT-SPI role → §2 role (D8). The match is exhaustive on purpose: when a new
/// AT-SPI role appears, the build breaks instead of silently reporting
/// `unknown`. `native_role` keeps the toolkit's own name.
pub(crate) fn role(native: AtspiRole) -> Role {
    use AtspiRole as A;
    match native {
        A::Application => Role::Application,
        A::Window | A::Frame | A::DesktopFrame | A::InputMethodWindow => Role::Window,
        A::Dialog
        | A::Alert
        | A::OptionPane
        | A::ColorChooser
        | A::FontChooser
        | A::FileChooser => Role::Dialog,
        A::Panel
        | A::Canvas
        | A::DirectoryPane
        | A::DrawingArea
        | A::GlassPane
        | A::InternalFrame
        | A::LayeredPane
        | A::RootPane
        | A::ScrollPane
        | A::SplitPane
        | A::Viewport
        | A::Calendar
        | A::Editbar
        | A::Embedded
        | A::Footer
        // GTK reports a plain container (`GtkBox`) as `filler`: it holds
        // children, so it reads as a pane, not as a visual separator.
        | A::Filler
        | A::Terminal => Role::Pane,
        A::Section | A::Form | A::Grouping | A::Landmark => Role::Group,
        A::Button | A::PushButtonMenu => Role::Button,
        A::ToggleButton => Role::ToggleButton,
        A::CheckBox => Role::CheckBox,
        A::RadioButton => Role::RadioButton,
        A::ComboBox => Role::ComboBox,
        A::Entry | A::PasswordText | A::DateEditor => Role::Edit,
        A::Text
        | A::Label
        | A::AcceleratorLabel
        | A::Paragraph
        | A::Caption
        | A::Comment
        | A::BlockQuote
        | A::Log
        | A::Marquee
        | A::Math
        | A::MathFraction
        | A::MathRoot
        | A::Static
        | A::Subscript
        | A::Superscript
        | A::DescriptionTerm
        | A::DescriptionValue
        | A::Definition
        | A::Footnote
        | A::ContentDeletion
        | A::ContentInsertion
        | A::Mark
        | A::Suggestion => Role::Text,
        A::DocumentFrame
        | A::DocumentText
        | A::DocumentWeb
        | A::DocumentEmail
        | A::DocumentSpreadsheet
        | A::DocumentPresentation
        | A::HTMLContainer
        | A::Article => Role::Document,
        A::Link => Role::Link,
        A::Image
        | A::Icon
        | A::Animation
        | A::Arrow
        | A::DesktopIcon
        | A::CHART
        | A::Video
        | A::ImageMap => Role::Image,
        A::List | A::ListBox | A::Autocomplete | A::DescriptionList => Role::List,
        A::ListItem => Role::ListItem,
        A::Tree | A::TreeTable => Role::Tree,
        A::TreeItem => Role::TreeItem,
        A::Table => Role::Table,
        A::TableRow => Role::Row,
        A::TableCell => Role::Cell,
        A::ColumnHeader | A::TableColumnHeader | A::RowHeader | A::TableRowHeader => {
            Role::ColumnHeader
        }
        A::PageTabList => Role::TabList,
        A::PageTab => Role::Tab,
        // AT-SPI has no tab panel; `Page` ("a containing instance which
        // encapsulates a page of information") is the closest thing to it.
        A::Page => Role::TabPanel,
        A::MenuBar => Role::MenuBar,
        A::Menu | A::PopupMenu => Role::Menu,
        A::MenuItem | A::CheckMenuItem | A::RadioMenuItem | A::TearoffMenuItem => Role::MenuItem,
        A::ToolBar => Role::ToolBar,
        A::StatusBar | A::InfoBar => Role::StatusBar,
        A::ProgressBar | A::LevelBar => Role::ProgressBar,
        A::Slider | A::Dial => Role::Slider,
        A::SpinButton => Role::SpinButton,
        A::ScrollBar => Role::ScrollBar,
        A::Separator | A::Ruler => Role::Separator,
        A::ToolTip | A::Notification => Role::Tooltip,
        A::Heading | A::Header | A::TitleBar => Role::Heading,
        A::Audio
        | A::Rating
        | A::Timer
        | A::RedundantObject
        | A::FocusTraversable
        | A::Extended
        | A::Invalid
        | A::Unknown => Role::Unknown,
    }
}

/// [`states`], plus `protected` for a password field: GTK and Qt give it
/// the role `password text`.
pub(crate) fn states_of(native: AtspiRole, set: StateSet) -> BTreeSet<State> {
    let mut states = states(set);
    if native == AtspiRole::PasswordText {
        states.insert(State::Protected);
    }
    states
}

/// AT-SPI `StateSet` → §1 states. AT-SPI has no `offscreen`: `visible` and
/// `showing` carry that distinction (`visible` = part of a shown hierarchy,
/// `showing` = actually on screen), so the Linux provider never sets it.
/// `sensitive` counts as `enabled`: GTK 4.18 publishes only `sensitive` on
/// widgets that take input (gnome-text-editor 48, measured in batch 10).
pub(crate) fn states(set: StateSet) -> BTreeSet<State> {
    let table = [
        (AtspiState::Enabled, State::Enabled),
        (AtspiState::Sensitive, State::Enabled),
        (AtspiState::Visible, State::Visible),
        (AtspiState::Showing, State::Showing),
        (AtspiState::Focusable, State::Focusable),
        (AtspiState::Focused, State::Focused),
        (AtspiState::Selectable, State::Selectable),
        (AtspiState::Selected, State::Selected),
        (AtspiState::Checkable, State::Checkable),
        (AtspiState::Checked, State::Checked),
        (AtspiState::Indeterminate, State::Mixed),
        (AtspiState::Expandable, State::Expandable),
        (AtspiState::Expanded, State::Expanded),
        (AtspiState::Editable, State::Editable),
        (AtspiState::ReadOnly, State::ReadOnly),
        (AtspiState::Modal, State::Modal),
        (AtspiState::Busy, State::Busy),
        (AtspiState::IsDefault, State::Default),
    ];
    table
        .into_iter()
        .filter(|(native, _)| set.contains(*native))
        .map(|(_, state)| state)
        .collect()
}

/// The §4 semantic actions a node supports, in `ActionKind` declaration order
/// so output never depends on the order AT-SPI reported things in.
///
/// `native_actions` are the names from the `Action` interface (`click`,
/// `press`, …); batch 04 uses the same list to pick which one to invoke.
pub(crate) fn actions(
    role: Role,
    states: &BTreeSet<State>,
    interfaces: InterfaceSet,
    native_actions: &[String],
) -> Vec<ActionKind> {
    let mut out = Vec::new();
    let has = |interface: Interface| interfaces.contains(interface);

    if has(Interface::Action) && invoke_index(native_actions).is_some() {
        out.push(ActionKind::Invoke);
    }
    if has(Interface::Component) {
        out.push(ActionKind::Focus);
    }
    if has(Interface::EditableText) || has(Interface::Value) {
        out.push(ActionKind::SetValue);
    }
    if states.contains(&State::Checkable)
        || matches!(
            role,
            Role::CheckBox | Role::RadioButton | Role::ToggleButton
        )
    {
        out.push(ActionKind::Toggle);
    }
    if states.contains(&State::Expandable) {
        out.push(ActionKind::Expand);
        out.push(ActionKind::Collapse);
    }
    if states.contains(&State::Selectable) {
        out.push(ActionKind::Select);
    }
    if has(Interface::Component) {
        out.push(ActionKind::ScrollIntoView);
    }
    out
}

/// Which native action implements §4 `invoke`, in the order batch 04 fixes:
/// `click`, `press`, `activate`, `jump`. Case differs per toolkit — GTK3's
/// bridge answers `Click`, GTK4 and Qt answer `click`/`press` — so the
/// comparison ignores case. GTK4 also puts window actions on the node
/// (`win.close`, `default.activate`); those are deliberately not `invoke`.
pub(crate) const INVOKE_NAMES: [&str; 4] = ["click", "press", "activate", "jump"];

/// `toggle`: Qt 5 and Qt 6 name a check box's action `Toggle` (and offer no
/// `click`: VLC 3 under KDE Plasma, 2026-12-12); GTK's is `click`.
pub(crate) const TOGGLE_NAMES: [&str; 5] = ["toggle", "click", "press", "activate", "jump"];

pub(crate) fn invoke_index(native_actions: &[String]) -> Option<i32> {
    first_index(native_actions, &INVOKE_NAMES)
}

/// The index, in the list AT-SPI gave, of the first of `wanted` the element
/// has; toolkit capitalisation does not matter.
pub(crate) fn first_index(native_actions: &[String], wanted: &[&str]) -> Option<i32> {
    wanted.iter().find_map(|wanted| {
        native_actions
            .iter()
            .position(|name| name.eq_ignore_ascii_case(wanted))
            .map(|index| i32::try_from(index).unwrap_or(i32::MAX))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use AtspiRole as A;

    /// §2: every normalized role is produced by at least one AT-SPI role. The
    /// match is exhaustive over `Role`, so a new normalized role without a
    /// witness fails to build.
    #[test]
    fn every_normalized_role_is_covered() {
        let witnesses: [(Role, A); 39] = [
            (Role::Application, A::Application),
            (Role::Window, A::Frame),
            (Role::Dialog, A::Alert),
            (Role::Pane, A::Panel),
            (Role::Group, A::Grouping),
            (Role::Button, A::Button),
            (Role::ToggleButton, A::ToggleButton),
            (Role::CheckBox, A::CheckBox),
            (Role::RadioButton, A::RadioButton),
            (Role::ComboBox, A::ComboBox),
            (Role::Edit, A::Entry),
            (Role::Text, A::Label),
            (Role::Document, A::DocumentFrame),
            (Role::Link, A::Link),
            (Role::Image, A::Icon),
            (Role::List, A::ListBox),
            (Role::ListItem, A::ListItem),
            (Role::Tree, A::TreeTable),
            (Role::TreeItem, A::TreeItem),
            (Role::Table, A::Table),
            (Role::Row, A::TableRow),
            (Role::Cell, A::TableCell),
            (Role::ColumnHeader, A::TableColumnHeader),
            (Role::TabList, A::PageTabList),
            (Role::Tab, A::PageTab),
            (Role::TabPanel, A::Page),
            (Role::MenuBar, A::MenuBar),
            (Role::Menu, A::PopupMenu),
            (Role::MenuItem, A::CheckMenuItem),
            (Role::ToolBar, A::ToolBar),
            (Role::StatusBar, A::InfoBar),
            (Role::ProgressBar, A::LevelBar),
            (Role::Slider, A::Dial),
            (Role::SpinButton, A::SpinButton),
            (Role::ScrollBar, A::ScrollBar),
            (Role::Separator, A::Ruler),
            (Role::Tooltip, A::Notification),
            (Role::Heading, A::Header),
            (Role::Unknown, A::Extended),
        ];
        for (expected, native) in witnesses {
            assert_eq!(
                role(native),
                expected,
                "{native:?} should map to {expected}"
            );
        }
    }

    /// The table stays in sync with AT-SPI: no role maps to `unknown` by
    /// accident, and the well-known GTK/Qt roles keep their meaning.
    #[test]
    fn toolkit_roles_are_mapped() {
        assert_eq!(role(A::PageTab), Role::Tab);
        assert_eq!(role(A::PasswordText), Role::Edit);
        assert_eq!(role(A::PushButtonMenu), Role::Button);
        assert_eq!(role(A::Invalid), Role::Unknown);
    }

    /// GTK4 inputs are AT-SPI `text` + `editable` (gnome-calculator 48 on
    /// Debian 13); labels are `text` without it.
    #[test]
    fn editable_text_is_an_edit() {
        let editable = StateSet::new(AtspiState::Editable | AtspiState::Focusable);
        assert_eq!(role_of(A::Text, editable), Role::Edit);
        assert_eq!(
            role_of(A::Text, StateSet::new(AtspiState::Showing)),
            Role::Text
        );
        assert_eq!(role_of(A::Label, editable), Role::Text);
        assert_eq!(role_of(A::Entry, StateSet::empty()), Role::Edit);
    }

    #[test]
    fn states_are_mapped_and_ordered() {
        let set = StateSet::new(
            AtspiState::Enabled
                | AtspiState::Showing
                | AtspiState::Indeterminate
                | AtspiState::Sensitive
                | AtspiState::IsDefault,
        );
        let states = states(set);
        // `BTreeSet` keeps §1 declaration order: enabled, showing, mixed, default.
        let got: Vec<_> = states.iter().map(ToString::to_string).collect();
        assert_eq!(got, ["enabled", "showing", "mixed", "default"]);
    }

    #[test]
    fn a_password_field_is_protected() {
        let set = StateSet::new(AtspiState::Editable | AtspiState::Showing);
        assert!(states_of(AtspiRole::PasswordText, set).contains(&State::Protected));
        assert!(!states_of(AtspiRole::Entry, set).contains(&State::Protected));
    }

    #[test]
    fn sensitive_alone_is_enabled() {
        let set = StateSet::new(AtspiState::Sensitive | AtspiState::Showing);
        assert!(states(set).contains(&State::Enabled));
        let insensitive = StateSet::new(AtspiState::Showing);
        assert!(!states(insensitive).contains(&State::Enabled));
    }

    /// AT-SPI has no `offscreen`; §5 hides nodes without `visible`/`showing`.
    #[test]
    fn offscreen_is_never_reported() {
        let all = [
            AtspiState::Enabled,
            AtspiState::Visible,
            AtspiState::Showing,
            AtspiState::Focusable,
            AtspiState::Focused,
            AtspiState::Selectable,
            AtspiState::Selected,
            AtspiState::Checkable,
            AtspiState::Checked,
            AtspiState::Indeterminate,
            AtspiState::Expandable,
            AtspiState::Expanded,
            AtspiState::Editable,
            AtspiState::ReadOnly,
            AtspiState::Modal,
            AtspiState::Busy,
            AtspiState::IsDefault,
        ];
        let mut set = StateSet::empty();
        for state in all {
            set.insert(state);
        }
        assert!(!states(set).contains(&State::Offscreen));
    }

    #[test]
    fn actions_follow_the_interfaces() {
        let interfaces = InterfaceSet::new(Interface::Action | Interface::Component);
        let names = ["press".to_owned(), "click".to_owned()];
        let mut states = BTreeSet::new();
        states.insert(State::Checkable);
        let got = actions(Role::CheckBox, &states, interfaces, &names);
        assert_eq!(
            got,
            [
                ActionKind::Invoke,
                ActionKind::Focus,
                ActionKind::Toggle,
                ActionKind::ScrollIntoView
            ]
        );
    }

    /// `click` wins over `press`, and the index is into the list AT-SPI gave,
    /// not into `INVOKE_NAMES`. Toolkit capitalisation does not matter.
    #[test]
    fn invoke_picks_the_first_known_name() {
        let names = ["press".to_owned(), "click".to_owned()];
        assert_eq!(invoke_index(&names), Some(1));
        assert_eq!(invoke_index(&["jump".to_owned()]), Some(0));
        // GTK3's bridge answers `Click` (measured on the WSL stand).
        assert_eq!(invoke_index(&["Click".to_owned()]), Some(0));
        assert_eq!(invoke_index(&["win.close".to_owned()]), None);
        assert_eq!(invoke_index(&["default.activate".to_owned()]), None);
    }

    /// Qt's check box offers `Toggle` and `SetFocus` only (VLC 3, Qt 5.15):
    /// no invoke name, but `toggle` finds it; GTK's `click` still toggles.
    #[test]
    fn toggle_finds_the_qt_name() {
        let qt = ["Toggle".to_owned(), "SetFocus".to_owned()];
        assert_eq!(invoke_index(&qt), None);
        assert_eq!(first_index(&qt, &TOGGLE_NAMES), Some(0));
        assert_eq!(first_index(&["click".to_owned()], &TOGGLE_NAMES), Some(0));
    }

    #[test]
    fn no_action_interface_means_no_invoke() {
        let interfaces = InterfaceSet::new(Interface::Text);
        let got = actions(Role::Text, &BTreeSet::new(), interfaces, &[]);
        assert_eq!(got, []);
    }
}

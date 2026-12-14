//! Probe items → nodes of §1: roles of §2 from `QAccessible::Role` or, where
//! the accessible interface says nothing useful (custom QML items have none),
//! from the class name; states, actions and coordinates.

use guiro_core::{ActionKind, Bounds, Node, Role, Source, State};

use crate::protocol::{Item, Rect, Window};

/// `QAccessible::Role` values (qaccessible.h, stable through Qt 5 and 6).
const ACC_ROLES: &[(i64, &str, Option<Role>)] = &[
    (0x00, "NoRole", None),
    (0x01, "TitleBar", Some(Role::Unknown)),
    (0x02, "MenuBar", Some(Role::MenuBar)),
    (0x03, "ScrollBar", Some(Role::ScrollBar)),
    (0x04, "Grip", Some(Role::Unknown)),
    (0x05, "Sound", Some(Role::Unknown)),
    (0x06, "Cursor", Some(Role::Unknown)),
    (0x07, "Caret", Some(Role::Unknown)),
    (0x08, "AlertMessage", Some(Role::Dialog)),
    (0x09, "Window", Some(Role::Window)),
    (0x0A, "Client", None),
    (0x0B, "PopupMenu", Some(Role::Menu)),
    (0x0C, "MenuItem", Some(Role::MenuItem)),
    (0x0D, "ToolTip", Some(Role::Tooltip)),
    (0x0E, "Application", Some(Role::Application)),
    (0x0F, "Document", Some(Role::Document)),
    (0x10, "Pane", None),
    (0x11, "Chart", Some(Role::Image)),
    (0x12, "Dialog", Some(Role::Dialog)),
    (0x13, "Border", None),
    (0x14, "Grouping", Some(Role::Group)),
    (0x15, "Separator", Some(Role::Separator)),
    (0x16, "ToolBar", Some(Role::ToolBar)),
    (0x17, "StatusBar", Some(Role::StatusBar)),
    (0x18, "Table", Some(Role::Table)),
    (0x19, "ColumnHeader", Some(Role::ColumnHeader)),
    (0x1A, "RowHeader", Some(Role::Cell)),
    (0x1B, "Column", Some(Role::Unknown)),
    (0x1C, "Row", Some(Role::Row)),
    (0x1D, "Cell", Some(Role::Cell)),
    (0x1E, "Link", Some(Role::Link)),
    (0x1F, "HelpBalloon", Some(Role::Tooltip)),
    (0x20, "Assistant", Some(Role::Unknown)),
    (0x21, "List", Some(Role::List)),
    (0x22, "ListItem", Some(Role::ListItem)),
    (0x23, "Tree", Some(Role::Tree)),
    (0x24, "TreeItem", Some(Role::TreeItem)),
    (0x25, "PageTab", Some(Role::Tab)),
    (0x26, "PropertyPage", Some(Role::TabPanel)),
    (0x27, "Indicator", Some(Role::Unknown)),
    (0x28, "Graphic", Some(Role::Image)),
    (0x29, "StaticText", Some(Role::Text)),
    (0x2A, "EditableText", Some(Role::Edit)),
    (0x2B, "Button", Some(Role::Button)),
    (0x2C, "CheckBox", Some(Role::CheckBox)),
    (0x2D, "RadioButton", Some(Role::RadioButton)),
    (0x2E, "ComboBox", Some(Role::ComboBox)),
    (0x30, "ProgressBar", Some(Role::ProgressBar)),
    (0x31, "Dial", Some(Role::Slider)),
    (0x32, "HotkeyField", Some(Role::Edit)),
    (0x33, "Slider", Some(Role::Slider)),
    (0x34, "SpinBox", Some(Role::SpinButton)),
    (0x35, "Canvas", Some(Role::Image)),
    (0x36, "Animation", Some(Role::Image)),
    (0x37, "Equation", Some(Role::Text)),
    (0x38, "ButtonDropDown", Some(Role::Button)),
    (0x39, "ButtonMenu", Some(Role::Button)),
    (0x3A, "ButtonDropGrid", Some(Role::Button)),
    (0x3B, "Whitespace", None),
    (0x3C, "PageTabList", Some(Role::TabList)),
    (0x3D, "Clock", Some(Role::Text)),
    (0x3E, "Splitter", Some(Role::Separator)),
    (0x80, "LayeredPane", None),
    (0x81, "Terminal", Some(Role::Document)),
    (0x82, "Desktop", Some(Role::Pane)),
    (0x83, "Paragraph", Some(Role::Text)),
    (0x84, "WebDocument", Some(Role::Document)),
    (0x85, "Section", Some(Role::Group)),
    (0x86, "Notification", Some(Role::Tooltip)),
    (0x404, "ColorChooser", Some(Role::Dialog)),
    (0x40E, "Footer", Some(Role::Group)),
    (0x410, "Form", Some(Role::Group)),
    (0x414, "Heading", Some(Role::Heading)),
    (0x41B, "Note", Some(Role::Group)),
    (0x42C, "ComplementaryContent", Some(Role::Group)),
];

/// Class-name fragments, most specific first: the class decides when the
/// accessible role is generic (`Client`, `Pane`, none at all).
const CLASS_ROLES: &[(&str, Role)] = &[
    ("radiobutton", Role::RadioButton),
    ("checkbox", Role::CheckBox),
    ("switch", Role::ToggleButton),
    ("tabbutton", Role::Tab),
    ("tabbar", Role::TabList),
    ("tabwidget", Role::TabList),
    ("combobox", Role::ComboBox),
    ("spinbox", Role::SpinButton),
    ("button", Role::Button),
    ("slider", Role::Slider),
    ("dial", Role::Slider),
    ("progress", Role::ProgressBar),
    ("scrollbar", Role::ScrollBar),
    ("textinput", Role::Edit),
    ("textfield", Role::Edit),
    ("textedit", Role::Edit),
    ("textarea", Role::Edit),
    ("lineedit", Role::Edit),
    ("menubar", Role::MenuBar),
    ("menuitem", Role::MenuItem),
    ("menu", Role::Menu),
    ("toolbar", Role::ToolBar),
    ("statusbar", Role::StatusBar),
    ("tooltip", Role::Tooltip),
    ("listview", Role::List),
    ("listwidget", Role::List),
    ("treeview", Role::Tree),
    ("treewidget", Role::Tree),
    ("tableview", Role::Table),
    ("tablewidget", Role::Table),
    ("dialog", Role::Dialog),
    ("popup", Role::Dialog),
    ("label", Role::Text),
    ("text", Role::Text),
    ("image", Role::Image),
    ("icon", Role::Image),
    ("separator", Role::Separator),
    ("groupbox", Role::Group),
    ("tab", Role::Tab),
];

/// The QML type suffix (`KLButton_QMLTYPE_10`, `QQuickText_QML_8`) is not
/// part of what the class is.
fn base_class(class: &str) -> &str {
    for marker in ["_QMLTYPE_", "_QML_"] {
        if let Some(at) = class.find(marker) {
            return &class[..at];
        }
    }
    class
}

fn class_role(class: &str) -> Role {
    let lower = base_class(class).to_ascii_lowercase();
    CLASS_ROLES
        .iter()
        .find(|(fragment, _)| lower.contains(fragment))
        .map_or(Role::Pane, |(_, role)| *role)
}

/// §2 role of an object: its accessible role unless that one is generic,
/// otherwise what its class says.
#[must_use]
pub fn role_for(acc_role: Option<i64>, class: &str) -> Role {
    acc_role
        .and_then(|role| ACC_ROLES.iter().find(|(value, _, _)| *value == role))
        .and_then(|(_, _, role)| *role)
        .unwrap_or_else(|| class_role(class))
}

/// `QAccessible::Role` by name (`Button`, `StaticText`) for `native_role`.
#[must_use]
pub fn native_role_name(acc_role: i64) -> Option<&'static str> {
    ACC_ROLES
        .iter()
        .find(|(value, _, _)| *value == acc_role)
        .map(|(_, name, _)| *name)
}

/// Where the probe's window sits on the screen, when it is global (X11).
#[derive(Debug, Clone, Copy)]
pub struct Origin {
    pub x: i32,
    pub y: i32,
    /// Size of the window, to tell an item outside it (`offscreen`).
    pub w: i32,
    pub h: i32,
    pub global: bool,
}

impl Origin {
    pub fn of(window: &Window, global: bool) -> Self {
        Self {
            x: window.geometry.x,
            y: window.geometry.y,
            w: window.geometry.w,
            h: window.geometry.h,
            global,
        }
    }
}

fn bounds(rect: Rect) -> Bounds {
    Bounds {
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
    }
}

fn place(node: &mut Node, rect: Rect, origin: &Origin) {
    node.window_bounds = Some(bounds(rect));
    if origin.global {
        node.bounds = Some(Bounds {
            x: origin.x + rect.x,
            y: origin.y + rect.y,
            w: rect.w,
            h: rect.h,
        });
    }
}

fn prop<'a>(item: &'a Item, name: &str) -> Option<&'a str> {
    item.props
        .get(name)
        .map(String::as_str)
        .filter(|text| !text.is_empty())
}

fn acc_state(item: &Item, name: &str) -> bool {
    item.acc
        .as_ref()
        .is_some_and(|acc| acc.states.iter().any(|state| state == name))
}

fn acc_action(item: &Item, name: &str) -> bool {
    item.acc
        .as_ref()
        .is_some_and(|acc| acc.actions.iter().any(|action| action == name))
}

fn has_method(item: &Item, name: &str) -> bool {
    item.methods.iter().any(|method| method == name)
}

fn is_writable(item: &Item, name: &str) -> bool {
    item.writable.iter().any(|property| property == name)
}

/// A password field: what is typed into it is shown as something else
/// (`echoMode` of `QLineEdit` and QML `TextInput`, or what the widget tells
/// accessibility).
fn protected(item: &Item) -> bool {
    acc_state(item, "protected")
        || prop(item, "echoMode").is_some_and(|mode| mode != "Normal" && mode != "0")
}

fn checkable(item: &Item) -> bool {
    acc_state(item, "checkable") || prop(item, "checkable") == Some("true")
}

/// The node of one item, without `children` (§8), with `child_count`.
#[must_use]
pub fn item_node(item: &Item, origin: &Origin, app: &str, pid: u32) -> Node {
    let role = role_for(item.acc.as_ref().map(|acc| acc.role), &item.class);
    let mut node = Node::new(role, Source::Probe);
    node.native_role = item
        .acc
        .as_ref()
        .and_then(|acc| native_role_name(acc.role))
        .map(str::to_owned);
    node.class = Some(item.class.clone());
    node.native_id = item.object_name.clone().filter(|id| !id.is_empty());
    node.app = Some(app.to_owned());
    node.pid = Some(pid);

    let editable = matches!(role, Role::Edit | Role::SpinButton | Role::ComboBox);
    let acc_name = item
        .acc
        .as_ref()
        .map(|acc| acc.name.as_str())
        .filter(|name| !name.is_empty());
    node.name = acc_name
        .or_else(|| if editable { None } else { prop(item, "text") })
        .or_else(|| prop(item, "title"))
        .or_else(|| prop(item, "windowTitle"))
        .map(str::to_owned);
    node.description = item
        .acc
        .as_ref()
        .and_then(|acc| acc.description.clone())
        .filter(|text| !text.is_empty());
    node.value = item
        .acc
        .as_ref()
        .and_then(|acc| acc.value.clone())
        .filter(|text| !text.is_empty())
        .or_else(|| {
            // The `text` property of a password field is the password itself:
            // only the masked accessibility value may be shown.
            if protected(item) {
                None
            } else if editable || matches!(role, Role::Slider | Role::ProgressBar) {
                prop(item, "currentText")
                    .or_else(|| prop(item, "text"))
                    .or_else(|| prop(item, "value"))
                    .map(str::to_owned)
            } else {
                None
            }
        });

    place(&mut node, item.rect, origin);
    node.states = states(item, role, origin);
    node.actions = actions(item, role);
    node.child_count = item.child_count.unwrap_or(item.children.len());
    node
}

fn states(item: &Item, role: Role, origin: &Origin) -> std::collections::BTreeSet<State> {
    let mut out = std::collections::BTreeSet::new();
    if item.enabled && !acc_state(item, "disabled") {
        out.insert(State::Enabled);
    }
    if item.visible && !acc_state(item, "invisible") {
        out.insert(State::Visible);
        out.insert(State::Showing);
    }
    let outside = item.rect.w > 0
        && item.rect.h > 0
        && (item.rect.x + item.rect.w <= 0
            || item.rect.y + item.rect.h <= 0
            || item.rect.x >= origin.w
            || item.rect.y >= origin.h);
    if acc_state(item, "offscreen") || outside {
        out.insert(State::Offscreen);
    }
    if item.focused {
        out.insert(State::Focused);
    }
    if protected(item) {
        out.insert(State::Protected);
    }
    if checkable(item) {
        out.insert(State::Checkable);
        if acc_state(item, "checked") || prop(item, "checked") == Some("true") {
            out.insert(State::Checked);
        }
    }
    for (name, state) in [
        ("focusable", State::Focusable),
        ("selectable", State::Selectable),
        ("selected", State::Selected),
        ("mixed", State::Mixed),
        ("expandable", State::Expandable),
        ("expanded", State::Expanded),
        ("editable", State::Editable),
        ("read_only", State::ReadOnly),
        ("modal", State::Modal),
        ("busy", State::Busy),
        ("default", State::Default),
    ] {
        if acc_state(item, name) {
            out.insert(state);
        }
    }
    let read_only = prop(item, "readOnly") == Some("true");
    if read_only {
        out.insert(State::ReadOnly);
    } else if matches!(role, Role::Edit) {
        out.insert(State::Editable);
    }
    out
}

/// What the probe can do with the item (§4), in the order of §4.
fn actions(item: &Item, role: Role) -> Vec<ActionKind> {
    let mut out = Vec::new();
    let pressable = matches!(
        role,
        Role::Button
            | Role::ToggleButton
            | Role::CheckBox
            | Role::RadioButton
            | Role::MenuItem
            | Role::Link
            | Role::Tab
            | Role::ListItem
    );
    if acc_action(item, "Press")
        || has_method(item, "click")
        || has_method(item, "clicked")
        || pressable
    {
        out.push(ActionKind::Invoke);
    }
    if acc_action(item, "SetFocus") || acc_state(item, "focusable") {
        out.push(ActionKind::Focus);
    }
    let settable = is_writable(item, "text") || is_writable(item, "value");
    if settable
        && matches!(
            role,
            Role::Edit | Role::SpinButton | Role::Slider | Role::ComboBox
        )
        && prop(item, "readOnly") != Some("true")
    {
        out.push(ActionKind::SetValue);
    }
    if acc_action(item, "Toggle") || checkable(item) {
        out.push(ActionKind::Toggle);
    }
    out
}

/// The node of a window. The probe's window root (a `QQuickRootItem`, or the
/// top-level `QWidget`) is the window itself, so its children are the
/// window's children and a widget window takes the widget's name and class.
#[must_use]
pub fn window_node(window: &Window, global: bool, app: &str, pid: u32) -> Node {
    let widget = window
        .root
        .as_ref()
        .filter(|root| !root.class.starts_with("QQuick"));
    let class = widget.map_or(window.class.as_str(), |root| root.class.as_str());
    let role = if base_class(class).to_ascii_lowercase().contains("dialog") {
        Role::Dialog
    } else {
        Role::Window
    };
    let mut node = Node::new(role, Source::Probe);
    node.class = Some(class.to_owned());
    node.native_id = widget
        .and_then(|root| root.object_name.clone())
        .filter(|id| !id.is_empty());
    node.name = Some(window.title.clone()).filter(|title| !title.is_empty());
    node.app = Some(app.to_owned());
    node.pid = Some(pid);
    let rect = Rect {
        x: 0,
        y: 0,
        w: window.geometry.w,
        h: window.geometry.h,
    };
    node.window_bounds = Some(bounds(rect));
    if global {
        node.bounds = Some(bounds(window.geometry));
    }
    node.states.insert(State::Enabled);
    if window.visible {
        node.states.insert(State::Visible);
        node.states.insert(State::Showing);
    }
    if window.active {
        node.states.insert(State::Focusable);
        node.states.insert(State::Focused);
    }
    node.actions.push(ActionKind::Focus);
    node.child_count = window
        .root
        .as_ref()
        .map_or(0, |root| root.child_count.unwrap_or(root.children.len()));
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_role_of_section_two_can_come_out_of_the_probe() {
        let all = [
            Role::Application,
            Role::Window,
            Role::Dialog,
            Role::Pane,
            Role::Group,
            Role::Button,
            Role::ToggleButton,
            Role::CheckBox,
            Role::RadioButton,
            Role::ComboBox,
            Role::Edit,
            Role::Text,
            Role::Document,
            Role::Link,
            Role::Image,
            Role::List,
            Role::ListItem,
            Role::Tree,
            Role::TreeItem,
            Role::Table,
            Role::Row,
            Role::Cell,
            Role::ColumnHeader,
            Role::TabList,
            Role::Tab,
            Role::TabPanel,
            Role::MenuBar,
            Role::Menu,
            Role::MenuItem,
            Role::ToolBar,
            Role::StatusBar,
            Role::ProgressBar,
            Role::Slider,
            Role::SpinButton,
            Role::ScrollBar,
            Role::Separator,
            Role::Tooltip,
            Role::Heading,
            Role::Unknown,
        ];
        for role in all {
            let by_acc = ACC_ROLES.iter().any(|(_, _, mapped)| *mapped == Some(role));
            let by_class = CLASS_ROLES.iter().any(|(_, mapped)| *mapped == role);
            assert!(
                by_acc || by_class || role == Role::Pane,
                "{role} is never produced"
            );
        }
    }

    #[test]
    fn a_password_field_is_protected_and_never_shows_its_text() {
        let item: Item = serde_json::from_value(serde_json::json!({
            "id": "q1", "class": "QLineEdit", "visible": true, "enabled": true,
            "rect": {"x": 0, "y": 0, "w": 100, "h": 20},
            "props": {"text": "not-a-real-secret", "echoMode": "Password"},
            "acc": {"role": 42, "value": ""}
        }))
        .unwrap();
        let origin = Origin {
            x: 0,
            y: 0,
            w: 800,
            h: 600,
            global: true,
        };
        let node = item_node(&item, &origin, "app", 1);
        assert!(node.has_state(State::Protected));
        assert_eq!(node.value, None);
    }

    #[test]
    fn generic_accessible_roles_defer_to_the_class() {
        // kesl-gui: custom QML buttons have no accessible interface at all.
        assert_eq!(role_for(None, "KLButton_QMLTYPE_10"), Role::Button);
        assert_eq!(role_for(None, "KLLabel_QML_12"), Role::Text);
        assert_eq!(role_for(None, "QQuickImage"), Role::Image);
        assert_eq!(role_for(None, "QQuickMouseArea"), Role::Pane);
        assert_eq!(role_for(None, "KLInfoTab"), Role::Tab);
        // QSpinBox's inner line edit answers `Client`.
        assert_eq!(role_for(Some(0x0A), "QLineEdit"), Role::Edit);
        assert_eq!(role_for(Some(0x80), "QQuickItem"), Role::Pane);
        // A specific accessible role wins over the class.
        assert_eq!(role_for(Some(0x25), "NoConnection_QMLTYPE_59"), Role::Tab);
        assert_eq!(role_for(Some(0x2B), "QPushButton"), Role::Button);
        assert_eq!(role_for(Some(0x2C), "QCheckBox"), Role::CheckBox);
        assert_eq!(native_role_name(0x29), Some("StaticText"));
    }
}

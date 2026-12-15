//! A page's map: the nodes of `Accessibility.getFullAXTree` as §1 nodes, with
//! tags, ids and boxes from `DOMSnapshot.captureSnapshot`.
//!
//! Chromium's tree carries every `<div>` as an ignored or `generic` node; a
//! VS Code window is dozens of them deep. Those are transparent here — their
//! children take their place — as are the text runs (`StaticText`) that only
//! repeat their parent's name (a button's label).

use std::collections::{BTreeSet, HashMap, HashSet};

use guiro_core::{ActionKind, Bounds, Node, Role, Source, State};
use serde_json::Value;

/// Chromium's AX role (as CDP names it) → §2. Case-sensitive: CDP mixes ARIA
/// names (`button`) with internal ones (`RootWebArea`, `StaticText`).
const ROLES: &[(&str, Role)] = &[
    ("RootWebArea", Role::Document),
    ("WebArea", Role::Document),
    ("document", Role::Document),
    ("article", Role::Document),
    ("Iframe", Role::Pane),
    ("IframePresentational", Role::Pane),
    ("application", Role::Pane),
    ("generic", Role::Pane),
    ("none", Role::Pane),
    ("presentation", Role::Pane),
    ("dialog", Role::Dialog),
    ("alertdialog", Role::Dialog),
    ("group", Role::Group),
    ("region", Role::Group),
    ("section", Role::Group),
    ("form", Role::Group),
    ("search", Role::Group),
    ("navigation", Role::Group),
    ("main", Role::Group),
    ("banner", Role::Group),
    ("contentinfo", Role::Group),
    ("complementary", Role::Group),
    ("figure", Role::Group),
    ("blockquote", Role::Group),
    ("note", Role::Group),
    ("feed", Role::Group),
    ("log", Role::Group),
    ("alert", Role::Group),
    ("radiogroup", Role::Group),
    ("button", Role::Button),
    ("toggleButton", Role::ToggleButton),
    ("checkbox", Role::CheckBox),
    ("switch", Role::CheckBox),
    ("radio", Role::RadioButton),
    ("combobox", Role::ComboBox),
    ("ComboBoxGrouping", Role::ComboBox),
    ("ComboBoxMenuButton", Role::ComboBox),
    ("ComboBoxSelect", Role::ComboBox),
    ("PopUpButton", Role::ComboBox),
    ("TextFieldWithComboBox", Role::ComboBox),
    ("textbox", Role::Edit),
    ("searchbox", Role::Edit),
    ("TextField", Role::Edit),
    ("StaticText", Role::Text),
    ("LabelText", Role::Text),
    ("paragraph", Role::Text),
    ("text", Role::Text),
    ("caption", Role::Text),
    ("legend", Role::Text),
    ("code", Role::Text),
    ("emphasis", Role::Text),
    ("strong", Role::Text),
    ("time", Role::Text),
    ("term", Role::Text),
    ("definition", Role::Text),
    ("mark", Role::Text),
    ("link", Role::Link),
    ("img", Role::Image),
    ("image", Role::Image),
    ("graphics-symbol", Role::Image),
    ("SvgRoot", Role::Image),
    ("Canvas", Role::Image),
    ("list", Role::List),
    ("listbox", Role::List),
    ("directory", Role::List),
    ("DescriptionList", Role::List),
    ("listitem", Role::ListItem),
    ("option", Role::ListItem),
    ("MenuListOption", Role::ListItem),
    ("tree", Role::Tree),
    ("treegrid", Role::Tree),
    ("treeitem", Role::TreeItem),
    ("table", Role::Table),
    ("grid", Role::Table),
    ("LayoutTable", Role::Table),
    ("row", Role::Row),
    ("LayoutTableRow", Role::Row),
    ("cell", Role::Cell),
    ("gridcell", Role::Cell),
    ("LayoutTableCell", Role::Cell),
    ("columnheader", Role::ColumnHeader),
    ("rowheader", Role::ColumnHeader),
    ("tablist", Role::TabList),
    ("tab", Role::Tab),
    ("tabpanel", Role::TabPanel),
    ("menubar", Role::MenuBar),
    ("menu", Role::Menu),
    ("MenuListPopup", Role::Menu),
    ("menuitem", Role::MenuItem),
    ("menuitemcheckbox", Role::MenuItem),
    ("menuitemradio", Role::MenuItem),
    ("toolbar", Role::ToolBar),
    ("status", Role::StatusBar),
    ("progressbar", Role::ProgressBar),
    ("meter", Role::ProgressBar),
    ("slider", Role::Slider),
    ("spinbutton", Role::SpinButton),
    ("scrollbar", Role::ScrollBar),
    ("separator", Role::Separator),
    ("splitter", Role::Separator),
    ("tooltip", Role::Tooltip),
    ("heading", Role::Heading),
];

pub fn role_of(native: &str) -> Role {
    ROLES
        .iter()
        .find(|(name, _)| *name == native)
        .map_or(Role::Unknown, |(_, role)| *role)
}

/// Layout and DOM facts of one page, keyed by `backendNodeId`.
#[derive(Debug, Default)]
pub struct Layout {
    /// Box in CSS pixels relative to the viewport.
    pub rects: HashMap<i64, [f64; 4]>,
    /// Lower-case tag name.
    pub tags: HashMap<i64, String>,
    /// The `id` attribute.
    pub ids: HashMap<i64, String>,
    /// `<input type=password>` elements.
    pub passwords: HashSet<i64>,
}

impl Layout {
    /// From a `DOMSnapshot.captureSnapshot` result of a page whose
    /// `devicePixelRatio` is `dpr`. Only the top document's boxes are kept: a
    /// same-process iframe's are relative to its own document.
    ///
    /// The snapshot counts boxes and scroll offsets in device pixels (a page
    /// at `dpr` 2 has `#greet` 232.6 CSS pixels from the left and 465.3 in the
    /// snapshot), unlike everything else CDP says; `rects` are CSS pixels, so
    /// that [`View::place`] scales them once.
    pub fn from_snapshot(snapshot: &Value, dpr: f64) -> Self {
        let dpr = if dpr > 0.0 { dpr } else { 1.0 };
        let mut layout = Self::default();
        let strings: Vec<&str> = snapshot
            .get("strings")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(|s| s.as_str().unwrap_or("")).collect())
            .unwrap_or_default();
        let string = |index: &Value| {
            index
                .as_i64()
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| strings.get(i).copied())
                .unwrap_or("")
        };
        let documents = snapshot
            .get("documents")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for (doc_index, document) in documents.iter().enumerate() {
            let nodes = &document["nodes"];
            let backend: Vec<i64> = nodes["backendNodeId"]
                .as_array()
                .map(|ids| ids.iter().map(|id| id.as_i64().unwrap_or(-1)).collect())
                .unwrap_or_default();
            if let Some(names) = nodes["nodeName"].as_array() {
                for (index, name) in names.iter().enumerate() {
                    if let Some(id) = backend.get(index) {
                        layout.tags.insert(*id, string(name).to_ascii_lowercase());
                    }
                }
            }
            if let Some(attributes) = nodes["attributes"].as_array() {
                for (index, pairs) in attributes.iter().enumerate() {
                    let Some(pairs) = pairs.as_array() else {
                        continue;
                    };
                    for pair in pairs.chunks(2) {
                        if pair.len() != 2 {
                            continue;
                        }
                        let (name, value) = (string(&pair[0]), string(&pair[1]));
                        let Some(id) = backend.get(index) else {
                            continue;
                        };
                        if name == "id" && !value.is_empty() {
                            layout.ids.insert(*id, value.to_owned());
                        }
                        if name == "type"
                            && value.eq_ignore_ascii_case("password")
                            && layout.tags.get(id).is_some_and(|tag| tag == "input")
                        {
                            layout.passwords.insert(*id);
                        }
                    }
                }
            }
            if doc_index > 0 {
                continue;
            }
            let scroll_x = document["scrollOffsetX"].as_f64().unwrap_or(0.0);
            let scroll_y = document["scrollOffsetY"].as_f64().unwrap_or(0.0);
            let indexes = document["layout"]["nodeIndex"].as_array();
            let bounds = document["layout"]["bounds"].as_array();
            if let (Some(indexes), Some(bounds)) = (indexes, bounds) {
                for (node_index, rect) in indexes.iter().zip(bounds) {
                    let Some(id) = node_index
                        .as_i64()
                        .and_then(|i| usize::try_from(i).ok())
                        .and_then(|i| backend.get(i))
                    else {
                        continue;
                    };
                    let r: Vec<f64> = rect
                        .as_array()
                        .map(|v| v.iter().map(|n| n.as_f64().unwrap_or(0.0)).collect())
                        .unwrap_or_default();
                    if r.len() == 4 {
                        // The first box of a node is its own (later ones are
                        // its text fragments).
                        layout.rects.entry(*id).or_insert([
                            (r[0] - scroll_x) / dpr,
                            (r[1] - scroll_y) / dpr,
                            r[2] / dpr,
                            r[3] / dpr,
                        ]);
                    }
                }
            }
        }
        layout
    }
}

/// The page's viewport and where it sits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// CSS pixels.
    pub inner: (f64, f64),
    pub outer: (f64, f64),
    pub dpr: f64,
    /// `window.screenX/Y` when they say something (not `0,0`, which is what
    /// a Wayland client sees).
    pub screen: Option<(f64, f64)>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            inner: (0.0, 0.0),
            outer: (0.0, 0.0),
            dpr: 1.0,
            screen: None,
        }
    }
}

impl View {
    /// From `[innerWidth, innerHeight, outerWidth, outerHeight,
    /// devicePixelRatio, screenX, screenY]`.
    pub fn from_numbers(n: &[f64]) -> Self {
        let get = |i: usize| n.get(i).copied().unwrap_or(0.0);
        let screen = (get(5), get(6));
        Self {
            inner: (get(0), get(1)),
            outer: (get(2), get(3)),
            dpr: if get(4) > 0.0 { get(4) } else { 1.0 },
            screen: (screen != (0.0, 0.0)).then_some(screen),
        }
    }

    /// Where the viewport starts inside the window, in physical pixels: the
    /// browser's toolbars above it (an Electron window has none), borders
    /// split evenly left and right.
    fn offset(&self) -> (f64, f64) {
        let side = ((self.outer.0 - self.inner.0) / 2.0).max(0.0);
        let top = (self.outer.1 - self.inner.1 - side).max(0.0);
        (side * self.dpr, top * self.dpr)
    }

    #[allow(clippy::cast_possible_truncation)]
    fn to_bounds(x: f64, y: f64, w: f64, h: f64) -> Bounds {
        Bounds {
            x: x.round() as i32,
            y: y.round() as i32,
            w: w.round() as i32,
            h: h.round() as i32,
        }
    }

    /// (`window_bounds`, `bounds`) of a viewport box in CSS pixels.
    pub fn place(&self, r: [f64; 4]) -> (Bounds, Option<Bounds>) {
        let (dx, dy) = self.offset();
        let x = r[0] * self.dpr + dx;
        let y = r[1] * self.dpr + dy;
        let w = r[2] * self.dpr;
        let h = r[3] * self.dpr;
        let window = Self::to_bounds(x, y, w, h);
        let screen = self
            .screen
            .map(|(sx, sy)| Self::to_bounds(sx * self.dpr + x, sy * self.dpr + y, w, h));
        (window, screen)
    }

    /// The whole window.
    pub fn window(&self) -> (Bounds, Option<Bounds>) {
        let w = self.outer.0.max(self.inner.0) * self.dpr;
        let h = self.outer.1.max(self.inner.1) * self.dpr;
        let window = Self::to_bounds(0.0, 0.0, w, h);
        let screen = self
            .screen
            .map(|(sx, sy)| Self::to_bounds(sx * self.dpr, sy * self.dpr, w, h));
        (window, screen)
    }

    fn shows(&self, r: [f64; 4]) -> bool {
        let (vw, vh) = self.inner;
        r[2] > 0.0
            && r[3] > 0.0
            && (vw <= 0.0 || (r[0] < vw && r[0] + r[2] > 0.0))
            && (vh <= 0.0 || (r[1] < vh && r[1] + r[3] > 0.0))
    }
}

/// One node of the page's map.
#[derive(Debug, Clone)]
pub struct Entry {
    /// `b<backendNodeId>`, else `a<AX node id>`: stable while the DOM node lives.
    pub key: String,
    pub backend: Option<i64>,
    pub node: Node,
    pub children: Vec<usize>,
    pub parent: Option<usize>,
}

/// A page's map, flattened.
#[derive(Debug, Default)]
pub struct Page {
    pub entries: Vec<Entry>,
    /// The page's top-level nodes (the children of its window).
    pub top: Vec<usize>,
    by_key: HashMap<String, usize>,
    by_backend: HashMap<i64, usize>,
}

impl Page {
    pub fn get(&self, key: &str) -> Option<&Entry> {
        self.by_key.get(key).map(|&i| &self.entries[i])
    }

    /// The node of a DOM node, or of its closest ancestor in the map
    /// (`focused`: the active element may be a transparent `<div>`).
    pub fn of_backend(&self, id: i64) -> Option<&Entry> {
        self.by_backend.get(&id).map(|&i| &self.entries[i])
    }

    /// The entry that is `node` drawn again: frameworks replace DOM nodes on
    /// re-render (VS Code rebuilds its title-bar buttons after each toggle,
    /// batch 10), so an element is the same when exactly one entry of the
    /// page has its role, name, DOM id and tag. Nameless nodes have no twin.
    pub fn twin(&self, node: &Node) -> Option<usize> {
        if node.name.is_none() && node.native_id.is_none() {
            return None;
        }
        let mut same = self.entries.iter().enumerate().filter(|(_, entry)| {
            entry.node.role == node.role
                && entry.node.name == node.name
                && entry.node.native_id == node.native_id
                && entry.node.class == node.class
        });
        let (index, _) = same.next()?;
        same.next().is_none().then_some(index)
    }
}

fn text_of(value: &Value) -> Option<String> {
    let inner = value.get("value")?;
    let text = match inner {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// `properties[]` as name → value.
fn properties(ax: &Value) -> HashMap<&str, &Value> {
    ax.get("properties")
        .and_then(Value::as_array)
        .map(|props| {
            props
                .iter()
                .filter_map(|p| Some((p.get("name")?.as_str()?, p.get("value")?.get("value")?)))
                .collect()
        })
        .unwrap_or_default()
}

fn truthy(value: Option<&&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => false,
    }
}

fn native_role(ax: &Value) -> &str {
    ax.get("role")
        .and_then(|r| r.get("value"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn name_of(ax: &Value) -> Option<String> {
    ax.get("name").and_then(text_of)
}

fn is_ignored(ax: &Value) -> bool {
    ax.get("ignored").and_then(Value::as_bool).unwrap_or(false)
}

/// Contributes nothing but its children: ignored nodes, unnamed containers,
/// and named ones that only repeat their parent's name (VS Code wraps each
/// menu item's label in `<span aria-label=…>`).
fn transparent(ax: &Value, parent_name: Option<&str>) -> bool {
    if is_ignored(ax) {
        return true;
    }
    if !matches!(
        native_role(ax),
        "generic" | "none" | "presentation" | "paragraph" | "LabelText" | ""
    ) {
        return false;
    }
    match name_of(ax) {
        None => true,
        Some(name) => parent_name.is_some_and(|parent| parent.contains(&name)),
    }
}

/// Text that is only icon glyphs (Private Use Area, as icon fonts draw) and
/// spaces says nothing.
fn glyphs_only(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_whitespace() || ('\u{e000}'..='\u{f8ff}').contains(&c))
}

/// Dropped with everything under it.
fn dropped(ax: &Value, parent_name: Option<&str>) -> bool {
    match native_role(ax) {
        "InlineTextBox" | "LineBreak" => true,
        "StaticText" => match name_of(ax) {
            None => true,
            Some(text) => {
                glyphs_only(&text) || parent_name.is_some_and(|name| name.contains(&text))
            }
        },
        _ => false,
    }
}

/// Builds the map of one page from `getFullAXTree`'s nodes.
pub fn build(ax_nodes: &[Value], layout: &Layout, view: &View, app: &str, pid: u32) -> Page {
    let by_id: HashMap<&str, &Value> = ax_nodes
        .iter()
        .filter_map(|ax| Some((ax.get("nodeId")?.as_str()?, ax)))
        .collect();
    let root = ax_nodes
        .iter()
        .find(|ax| native_role(ax) == "RootWebArea")
        .or_else(|| ax_nodes.iter().find(|ax| ax.get("parentId").is_none()))
        .or_else(|| ax_nodes.first());
    let mut page = Page::default();
    let Some(root) = root else {
        return page;
    };
    let builder = Builder {
        by_id,
        layout,
        view,
        app,
        pid,
    };
    let mut seen = HashSet::new();
    let root_name = name_of(root);
    let top = builder.visible_children(root, root_name.as_deref(), &mut seen);
    page.top = top
        .into_iter()
        .map(|ax| builder.add(&mut page, ax, None, &mut seen))
        .collect();
    page
}

struct Builder<'a> {
    by_id: HashMap<&'a str, &'a Value>,
    layout: &'a Layout,
    view: &'a View,
    app: &'a str,
    pid: u32,
}

impl<'a> Builder<'a> {
    /// The children of `ax` as the map shows them: transparent nodes replaced
    /// by their own children, dropped ones left out.
    fn visible_children(
        &self,
        ax: &'a Value,
        name: Option<&str>,
        seen: &mut HashSet<&'a str>,
    ) -> Vec<&'a Value> {
        let mut out = Vec::new();
        if native_role(ax) == "StaticText" {
            return out;
        }
        let ids = ax
            .get("childIds")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for id in ids {
            let Some(child) = id.as_str().and_then(|id| self.by_id.get(id)).copied() else {
                continue;
            };
            let Some(child_id) = child.get("nodeId").and_then(Value::as_str) else {
                continue;
            };
            if !seen.insert(child_id) || dropped(child, name) {
                continue;
            }
            if transparent(child, name) {
                out.extend(self.visible_children(child, name, seen));
            } else {
                out.push(child);
            }
        }
        out
    }

    fn add(
        &self,
        page: &mut Page,
        ax: &'a Value,
        parent: Option<usize>,
        seen: &mut HashSet<&'a str>,
    ) -> usize {
        let backend = ax.get("backendDOMNodeId").and_then(Value::as_i64);
        let key = match backend {
            Some(id) => format!("b{id}"),
            None => format!(
                "a{}",
                ax.get("nodeId").and_then(Value::as_str).unwrap_or("")
            ),
        };
        let index = page.entries.len();
        page.entries.push(Entry {
            key: key.clone(),
            backend,
            node: self.node(ax, backend),
            children: Vec::new(),
            parent,
        });
        page.by_key.entry(key).or_insert(index);
        if let Some(id) = backend {
            page.by_backend.entry(id).or_insert(index);
        }
        let name = name_of(ax);
        let kids = self.visible_children(ax, name.as_deref(), seen);
        let children: Vec<usize> = kids
            .into_iter()
            .map(|child| self.add(page, child, Some(index), seen))
            .collect();
        page.entries[index].node.child_count = children.len();
        page.entries[index].children = children;
        index
    }

    fn node(&self, ax: &Value, backend: Option<i64>) -> Node {
        let native = native_role(ax);
        let props = properties(ax);
        let mut role = role_of(native);
        if role == Role::Button && props.contains_key("pressed") {
            role = Role::ToggleButton;
        }
        let mut node = Node::new(role, Source::Cdp);
        node.native_role = Some(native.to_owned());
        node.name = name_of(ax);
        node.description = ax.get("description").and_then(text_of);
        node.value = ax.get("value").and_then(text_of);
        node.app = Some(self.app.to_owned());
        node.pid = Some(self.pid);
        if let Some(id) = backend {
            node.class = self.layout.tags.get(&id).cloned();
            node.native_id = self.layout.ids.get(&id).cloned();
        }
        let rect = backend.and_then(|id| self.layout.rects.get(&id)).copied();
        if let Some(rect) = rect {
            let (window, screen) = self.view.place(rect);
            node.window_bounds = Some(window);
            node.bounds = screen;
        }
        node.states = states(&props, rect.map(|r| self.view.shows(r)));
        if backend.is_some_and(|id| self.layout.passwords.contains(&id)) {
            node.states.insert(State::Protected);
        }
        node.actions = actions(role, &props, &node.states);
        node
    }
}

fn states(props: &HashMap<&str, &Value>, shows: Option<bool>) -> BTreeSet<State> {
    let mut states = BTreeSet::new();
    if !truthy(props.get("disabled")) {
        states.insert(State::Enabled);
    }
    if !truthy(props.get("hidden")) {
        states.insert(State::Visible);
        match shows {
            Some(false) => {
                states.insert(State::Offscreen);
            }
            _ => {
                states.insert(State::Showing);
            }
        }
    }
    for (prop, state) in [
        ("focusable", State::Focusable),
        ("focused", State::Focused),
        ("modal", State::Modal),
        ("busy", State::Busy),
    ] {
        if truthy(props.get(prop)) {
            states.insert(state);
        }
    }
    if let Some(selected) = props.get("selected") {
        states.insert(State::Selectable);
        if truthy(Some(selected)) {
            states.insert(State::Selected);
        }
    }
    if let Some(checked) = props.get("checked").or_else(|| props.get("pressed")) {
        states.insert(State::Checkable);
        match checked {
            Value::String(s) if s == "mixed" => {
                states.insert(State::Mixed);
            }
            _ if truthy(Some(checked)) => {
                states.insert(State::Checked);
            }
            _ => {}
        }
    }
    if let Some(expanded) = props.get("expanded") {
        states.insert(State::Expandable);
        if truthy(Some(expanded)) {
            states.insert(State::Expanded);
        }
    }
    if props.contains_key("editable") {
        states.insert(State::Editable);
    }
    if truthy(props.get("readonly")) {
        states.insert(State::ReadOnly);
    }
    states
}

fn actions(role: Role, props: &HashMap<&str, &Value>, states: &BTreeSet<State>) -> Vec<ActionKind> {
    let mut out = Vec::new();
    let clickable = matches!(
        role,
        Role::Button
            | Role::ToggleButton
            | Role::CheckBox
            | Role::RadioButton
            | Role::Link
            | Role::MenuItem
            | Role::Tab
            | Role::ListItem
            | Role::TreeItem
            | Role::ComboBox
    );
    if clickable {
        out.push(ActionKind::Invoke);
    }
    if states.contains(&State::Focusable) {
        out.push(ActionKind::Focus);
    }
    let editable = states.contains(&State::Editable) || role == Role::Edit;
    if editable && !states.contains(&State::ReadOnly) {
        out.push(ActionKind::SetValue);
    }
    if states.contains(&State::Checkable) {
        out.push(ActionKind::Toggle);
    }
    if props.contains_key("expanded") {
        out.push(ActionKind::Expand);
        out.push(ActionKind::Collapse);
    }
    if states.contains(&State::Selectable) {
        out.push(ActionKind::Select);
    }
    if !out.is_empty() {
        out.push(ActionKind::ScrollIntoView);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const EVERY_ROLE: [Role; 39] = [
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

    /// §2: every role is reachable from CDP — `application` and `window`
    /// are the browser and its pages, `unknown` is whatever the table lacks.
    #[test]
    fn every_role_of_section_two_is_covered() {
        for role in EVERY_ROLE {
            let covered = matches!(role, Role::Application | Role::Window | Role::Unknown)
                || ROLES.iter().any(|(_, mapped)| *mapped == role);
            assert!(covered, "{role:?} has no CDP role");
        }
        assert_eq!(role_of("Ruby"), Role::Unknown);
    }

    fn ax(id: &str, role: &str, name: &str, kids: &[&str], extra: Value) -> Value {
        let mut node = json!({
            "nodeId": id,
            "ignored": false,
            "role": {"type": "role", "value": role},
            "childIds": kids,
        });
        if !name.is_empty() {
            node["name"] = json!({"type": "computedString", "value": name});
        }
        if let Value::Object(map) = extra {
            for (k, v) in map {
                node[k] = v;
            }
        }
        node
    }

    /// A VS Code-like page: a menu bar and a tab under layers of `<div>`s.
    fn sample() -> Vec<Value> {
        vec![
            ax(
                "1",
                "RootWebArea",
                "Welcome - VS Code",
                &["2"],
                json!({"backendDOMNodeId": 1}),
            ),
            ax(
                "2",
                "generic",
                "",
                &["3", "9"],
                json!({"backendDOMNodeId": 2}),
            ),
            ax(
                "3",
                "none",
                "",
                &["4"],
                json!({"ignored": true, "backendDOMNodeId": 3}),
            ),
            ax(
                "4",
                "menubar",
                "Application Menu",
                &["5", "7"],
                json!({"backendDOMNodeId": 4}),
            ),
            ax(
                "5",
                "menuitem",
                "File",
                &["6"],
                json!({
                    "backendDOMNodeId": 5,
                    "properties": [
                        {"name": "focusable", "value": {"type": "booleanOrUndefined", "value": true}},
                        {"name": "expanded", "value": {"type": "booleanOrUndefined", "value": false}},
                        {"name": "hasPopup", "value": {"type": "token", "value": "menu"}}
                    ]
                }),
            ),
            ax(
                "6",
                "StaticText",
                "File",
                &["61"],
                json!({"backendDOMNodeId": 6}),
            ),
            ax("61", "InlineTextBox", "File", &[], json!({})),
            ax(
                "7",
                "menuitem",
                "Edit",
                &[],
                json!({
                    "backendDOMNodeId": 7,
                    "properties": [{"name": "disabled", "value": {"type": "boolean", "value": true}}]
                }),
            ),
            ax("9", "tablist", "", &["10"], json!({"backendDOMNodeId": 9})),
            ax(
                "10",
                "tab",
                "Welcome",
                &[],
                json!({
                    "backendDOMNodeId": 10,
                    "properties": [
                        {"name": "selected", "value": {"type": "booleanOrUndefined", "value": true}},
                        {"name": "focusable", "value": {"type": "booleanOrUndefined", "value": true}}
                    ]
                }),
            ),
        ]
    }

    #[test]
    fn divs_and_repeated_labels_disappear() {
        let mut layout = Layout::default();
        layout.rects.insert(5, [10.0, 0.0, 40.0, 30.0]);
        layout.rects.insert(7, [60.0, 0.0, 40.0, 30.0]);
        layout.rects.insert(10, [5000.0, 40.0, 100.0, 30.0]);
        layout.tags.insert(5, "div".to_owned());
        layout.ids.insert(10, "workbench.tab.welcome".to_owned());
        let view = View::from_numbers(&[1000.0, 700.0, 1000.0, 700.0, 2.0, 0.0, 0.0]);
        let page = build(&sample(), &layout, &view, "code", 42);

        let lines: Vec<String> = page
            .top
            .iter()
            .flat_map(|&i| {
                let mut out = vec![format!("{:?}", page.entries[i].node.role)];
                out.extend(
                    page.entries[i]
                        .children
                        .iter()
                        .map(|&c| format!("  {:?}", page.entries[c].node.role)),
                );
                out
            })
            .collect();
        assert_eq!(
            lines,
            vec!["MenuBar", "  MenuItem", "  MenuItem", "TabList", "  Tab"]
        );

        let file = page.get("b5").unwrap();
        assert_eq!(file.node.child_count, 0, "the label repeats the name");
        assert_eq!(file.node.class.as_deref(), Some("div"));
        assert_eq!(
            file.node.window_bounds,
            Some(Bounds {
                x: 20,
                y: 0,
                w: 80,
                h: 60
            })
        );
        assert_eq!(file.node.bounds, None, "no screen position on Wayland");

        // A re-rendered node is found again by what it is; a nameless one is not.
        let file_index = page.by_key["b5"];
        assert_eq!(page.twin(&file.node), Some(file_index));
        let mut nameless = file.node.clone();
        nameless.name = None;
        assert_eq!(page.twin(&nameless), None);
        assert!(file.node.states.contains(&State::Expandable));
        assert!(!file.node.states.contains(&State::Expanded));
        assert_eq!(
            file.node.actions,
            vec![
                ActionKind::Invoke,
                ActionKind::Focus,
                ActionKind::Expand,
                ActionKind::Collapse,
                ActionKind::ScrollIntoView
            ]
        );
        assert_eq!(file.node.source, Source::Cdp);
        assert_eq!(file.node.pid, Some(42));

        let edit = page.get("b7").unwrap();
        assert!(!edit.node.states.contains(&State::Enabled));

        let tab = page.get("b10").unwrap();
        assert_eq!(tab.node.native_id.as_deref(), Some("workbench.tab.welcome"));
        assert!(tab.node.states.contains(&State::Selected));
        assert!(
            tab.node.states.contains(&State::Offscreen),
            "right of the viewport"
        );
        assert_eq!(page.entries[tab.parent.unwrap()].node.role, Role::TabList);
        assert_eq!(page.of_backend(10).unwrap().key, "b10");
    }

    #[test]
    fn a_screen_position_gives_bounds_and_toolbars_shift_the_viewport() {
        // A Chromium window: 1000x800 outside, 1000x700 viewport, at 100,50.
        let view = View::from_numbers(&[1000.0, 700.0, 1000.0, 800.0, 1.0, 100.0, 50.0]);
        let (window, screen) = view.place([10.0, 20.0, 30.0, 40.0]);
        assert_eq!(
            window,
            Bounds {
                x: 10,
                y: 120,
                w: 30,
                h: 40
            }
        );
        assert_eq!(
            screen,
            Some(Bounds {
                x: 110,
                y: 170,
                w: 30,
                h: 40
            })
        );
    }

    #[test]
    fn the_snapshot_gives_tags_ids_and_viewport_boxes() {
        let snapshot = json!({
            "strings": ["DIV", "id", "main", "BUTTON", "class", "x"],
            "documents": [{
                "scrollOffsetX": 0, "scrollOffsetY": 100,
                "nodes": {
                    "backendNodeId": [11, 12],
                    "nodeName": [0, 3],
                    "attributes": [[1, 2], [4, 5]]
                },
                "layout": {"nodeIndex": [0, 1, 1], "bounds": [[0, 100, 50, 50], [5, 150, 10, 10], [6, 151, 1, 1]]}
            }]
        });
        let layout = Layout::from_snapshot(&snapshot, 1.0);
        assert_eq!(layout.tags[&12], "button");
        assert_eq!(layout.ids[&11], "main");
        assert!(!layout.ids.contains_key(&12));
        assert_eq!(layout.rects[&11], [0.0, 0.0, 50.0, 50.0]);
        assert_eq!(layout.rects[&12], [5.0, 50.0, 10.0, 10.0]);
    }

    /// Electron at `devicePixelRatio` 2, measured on GNOME 48 at scale 200 %
    /// with the sample app (`#greet.getBoundingClientRect()` is 232.63,68
    /// 49.34x21.5 CSS pixels; scrolled by 100): `DOMSnapshot` counts boxes
    /// and the scroll offset in device pixels, so the map divides them once
    /// and `place` multiplies once.
    fn scaled_snapshot() -> Value {
        json!({
            "strings": ["BUTTON", "id", "greet", "DIV", "id", "far"],
            "documents": [{
                "scrollOffsetX": 0, "scrollOffsetY": 200,
                "nodes": {
                    "backendNodeId": [21, 22],
                    "nodeName": [0, 3],
                    "attributes": [[1, 2], [4, 5]]
                },
                "layout": {
                    "nodeIndex": [0, 1],
                    "bounds": [[465.265625, 336.0, 98.671875, 43.0], [900.0, 400.0, 20.0, 20.0]]
                }
            }]
        })
    }

    #[test]
    fn a_snapshot_in_device_pixels_gives_css_boxes() {
        let layout = Layout::from_snapshot(&scaled_snapshot(), 2.0);
        assert_eq!(layout.rects[&21], [232.6328125, 68.0, 49.3359375, 21.5]);
        assert_eq!(layout.rects[&22], [450.0, 100.0, 10.0, 10.0]);
        // A page that reports no ratio is read as 1.
        let layout = Layout::from_snapshot(&scaled_snapshot(), 0.0);
        assert_eq!(layout.rects[&22], [900.0, 200.0, 20.0, 20.0]);
    }

    #[test]
    fn a_scaled_page_has_its_boxes_in_device_pixels_once() {
        let layout = Layout::from_snapshot(&scaled_snapshot(), 2.0);
        // The window is 640x429 CSS pixels, at 109,31 CSS pixels of the screen.
        let view = View::from_numbers(&[640.0, 429.0, 640.0, 429.0, 2.0, 109.0, 31.0]);
        let tree = vec![
            ax(
                "1",
                "RootWebArea",
                "sample",
                &["2", "3"],
                json!({"backendDOMNodeId": 1}),
            ),
            ax("2", "button", "Greet", &[], json!({"backendDOMNodeId": 21})),
            ax("3", "button", "Far", &[], json!({"backendDOMNodeId": 22})),
        ];
        let page = build(&tree, &layout, &view, "electron", 7);

        let greet = page.get("b21").unwrap();
        assert_eq!(
            greet.node.window_bounds,
            Some(Bounds {
                x: 465,
                y: 136,
                w: 99,
                h: 43
            }),
            "the CSS box times the ratio, once"
        );
        assert_eq!(
            greet.node.bounds,
            Some(Bounds {
                x: 109 * 2 + 465,
                y: 31 * 2 + 136,
                w: 99,
                h: 43
            })
        );
        assert!(greet.node.states.contains(&State::Showing));

        // 450 CSS pixels is inside a 640 pixel viewport, though 900 device
        // pixels is not.
        let far = page.get("b22").unwrap();
        assert!(far.node.states.contains(&State::Showing));
        assert!(!far.node.states.contains(&State::Offscreen));
        assert_eq!(
            far.node.window_bounds,
            Some(Bounds {
                x: 900,
                y: 200,
                w: 20,
                h: 20
            })
        );
    }

    /// The window is in device pixels too: 640x429 CSS pixels at ratio 2.
    #[test]
    fn the_window_is_in_device_pixels() {
        let view = View::from_numbers(&[640.0, 429.0, 640.0, 429.0, 2.0, 109.0, 31.0]);
        let (window, screen) = view.window();
        assert_eq!(
            window,
            Bounds {
                x: 0,
                y: 0,
                w: 1280,
                h: 858
            }
        );
        assert_eq!(
            screen,
            Some(Bounds {
                x: 218,
                y: 62,
                w: 1280,
                h: 858
            })
        );
    }

    #[test]
    fn a_password_input_is_protected() {
        let snapshot = json!({
            "strings": ["INPUT", "type", "password", "text"],
            "documents": [{"nodes": {
                "backendNodeId": [11, 12],
                "nodeName": [0, 0],
                "attributes": [[1, 2], [1, 3]]
            }}]
        });
        let layout = Layout::from_snapshot(&snapshot, 1.0);
        assert!(layout.passwords.contains(&11));
        assert!(!layout.passwords.contains(&12));
    }

    #[test]
    fn icon_glyphs_and_repeated_labels_are_not_nodes() {
        assert!(glyphs_only("\u{eab4} "));
        assert!(!glyphs_only("\u{eab4} Explorer"));
        let label = ax("1", "generic", "New Text File", &[], json!({}));
        assert!(transparent(&label, Some("New Text File Ctrl+N")));
        assert!(!transparent(&label, Some("Open File...")));
        assert!(transparent(&ax("2", "generic", "", &[], json!({})), None));
        assert!(!transparent(&ax("3", "button", "", &[], json!({})), None));
        let glyph = ax("4", "StaticText", "\u{ea7b}", &[], json!({}));
        assert!(dropped(&glyph, None));
    }
}

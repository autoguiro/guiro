//! What `guiro tui` shows and how keys change it, without a terminal: the
//! tree as a flat list of rows, the selection, the tracking modes, search,
//! the action menu and the lines of both panels. Everything here runs against
//! any `Provider`, so it is tested on `FixtureProvider` (batch 09).

use std::collections::HashSet;

use guiro_core::{
    Action, ActionKind, Error, ErrorCode, Handle, Node, Provider, Result, Selector, error_text,
    find, node_line, selector_for,
};

/// One visible line of the tree. A row is `expanded` when its children were
/// loaded and follow it in the list (lazily: only on Enter, §09 task 1).
#[derive(Debug, Clone)]
pub struct Row {
    pub handle: Handle,
    pub node: Node,
    pub depth: usize,
    pub expanded: bool,
}

/// Which element the selection follows by itself (task 2, as in inspect.exe).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Only the keys move the selection.
    Manual,
    /// The element that has the keyboard focus.
    Focus,
    /// The element under the mouse pointer (X11, Windows: §1 screen coordinates).
    Cursor,
}

/// A key, already translated from the terminal's event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Esc,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    /// Ctrl+C: leaves from anywhere, prompt or not.
    Interrupt,
}

/// What the terminal loop has to do after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    Quit,
    /// Put this text on the clipboard (OSC 52, task 3).
    Copy(String),
}

/// The modal part of the screen: at most one at a time.
#[derive(Debug, Clone, PartialEq)]
pub enum Prompt {
    None,
    /// `/` typed; the text is the selector being written.
    Search(String),
    /// `a`: the actions the selected node lists (§4), `index` highlighted.
    Menu {
        actions: Vec<ActionKind>,
        index: usize,
    },
    /// `set_value` needs its argument before it can be confirmed.
    Value {
        kind: ActionKind,
        text: String,
    },
    /// The last step before an action: what will be called, `y` or `n`.
    Confirm {
        action: Action,
        plan: String,
    },
}

/// The last search, so that `n`/`N` walk its matches.
#[derive(Debug, Clone)]
struct Search {
    matches: Vec<(Handle, Node)>,
    index: usize,
}

/// Rows a page key moves by when the terminal has not said its height yet.
const PAGE: usize = 10;

pub struct Inspector {
    rows: Vec<Row>,
    selected: usize,
    /// Offscreen and invisible nodes too (`tree --all`); `.` toggles it.
    pub show_all: bool,
    pub mode: Mode,
    pub prompt: Prompt,
    pub status: String,
    /// Rows one page key moves by; the terminal loop sets it to the height.
    pub page: usize,
    /// The selector of the row whose key is the first field; computed when
    /// the keys are idle (`resolve_selector`), since it reads the tree.
    selector: Option<(String, std::result::Result<String, String>)>,
    search: Option<Search>,
    /// What the mode followed last, so the selection moves only on a change
    /// and the user can still walk the tree between changes.
    tracked: Option<Handle>,
}

impl Inspector {
    /// The applications, collapsed, the first one selected.
    pub fn new(provider: &dyn Provider) -> Result<Self> {
        let mut inspector = Self {
            rows: Vec::new(),
            selected: 0,
            show_all: false,
            mode: Mode::Manual,
            prompt: Prompt::None,
            status: String::new(),
            page: PAGE,
            selector: None,
            search: None,
            tracked: None,
        };
        inspector.rows = inspector.roots(provider, &HashSet::new())?;
        if inspector.rows.is_empty() {
            inspector.status = "no applications are running".to_owned();
        }
        Ok(inspector)
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn selected_row(&self) -> Option<&Row> {
        self.rows.get(self.selected)
    }

    // ---- keys ---------------------------------------------------------

    /// One key. Errors of the provider end up in `status`, never in the
    /// caller: a dead element or a refusing application must not close the
    /// inspector.
    pub fn handle_key(&mut self, provider: &dyn Provider, key: Key) -> Effect {
        if key == Key::Interrupt {
            return Effect::Quit;
        }
        match std::mem::replace(&mut self.prompt, Prompt::None) {
            Prompt::None => self.browse_key(provider, key),
            Prompt::Search(text) => {
                self.search_key(provider, key, text);
                Effect::None
            }
            Prompt::Menu { actions, index } => {
                self.menu_key(provider, key, actions, index);
                Effect::None
            }
            Prompt::Value { kind, text } => {
                self.value_key(provider, key, kind, text);
                Effect::None
            }
            Prompt::Confirm { action, plan } => {
                self.confirm_key(provider, key, action, plan);
                Effect::None
            }
        }
    }

    fn browse_key(&mut self, provider: &dyn Provider, key: Key) -> Effect {
        match key {
            Key::Char('q') | Key::Esc => return Effect::Quit,
            Key::Up | Key::Char('k') => self.move_by(-1),
            Key::Down | Key::Char('j') => self.move_by(1),
            Key::PageUp => self.move_by(-isize::try_from(self.page).unwrap_or(1)),
            Key::PageDown => self.move_by(isize::try_from(self.page).unwrap_or(1)),
            Key::Home => self.select(0),
            Key::End => self.select(self.rows.len().saturating_sub(1)),
            Key::Enter => {
                if self.selected_row().is_some_and(|row| row.expanded) {
                    self.collapse();
                } else {
                    self.expand(provider);
                }
            }
            Key::Right | Key::Char('l') => self.expand(provider),
            Key::Left | Key::Char('h') => self.collapse_or_parent(),
            Key::Char('f') => self.toggle_mode(Mode::Focus),
            Key::Char('c') => self.toggle_mode(Mode::Cursor),
            // An empty line, as in `less` and vim: `n` repeats the last one.
            Key::Char('/') => self.prompt = Prompt::Search(String::new()),
            Key::Char('n') => self.next_match(provider, 1),
            Key::Char('N') => self.next_match(provider, -1),
            Key::Char('r') => self.refresh(provider),
            Key::Char('R') => self.reload(provider),
            Key::Char('.') => {
                self.show_all = !self.show_all;
                self.reload(provider);
                self.status = if self.show_all {
                    "showing offscreen and invisible nodes too".to_owned()
                } else {
                    "hiding offscreen and invisible nodes".to_owned()
                };
            }
            Key::Char('y') => return self.copy(provider),
            Key::Char('a') => self.open_menu(),
            _ => {}
        }
        Effect::None
    }

    // ---- tree ---------------------------------------------------------

    pub fn move_by(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let target = self.selected.saturating_add_signed(delta).min(last);
        self.select(target);
    }

    fn select(&mut self, index: usize) {
        self.selected = index.min(self.rows.len().saturating_sub(1));
    }

    /// Index one past the last descendant of `index`.
    fn subtree_end(&self, index: usize) -> usize {
        let depth = self.rows[index].depth;
        self.rows[index + 1..]
            .iter()
            .position(|row| row.depth <= depth)
            .map_or(self.rows.len(), |offset| index + 1 + offset)
    }

    /// Loads the children of the selected row under it (task 1: lazily).
    pub fn expand(&mut self, provider: &dyn Provider) {
        let Some(row) = self.selected_row() else {
            return;
        };
        if row.expanded {
            return;
        }
        let (handle, depth) = (row.handle.clone(), row.depth);
        match self.load(provider, &handle, depth + 1, &HashSet::new()) {
            Ok(children) => {
                if children.is_empty() {
                    self.status = if self.rows[self.selected].node.child_count > 0 {
                        "every child is offscreen or invisible: `.` shows them".to_owned()
                    } else {
                        "no children".to_owned()
                    };
                }
                let at = self.selected + 1;
                self.rows[self.selected].expanded = true;
                self.rows.splice(at..at, children);
            }
            Err(err) => self.fail(&err),
        }
    }

    pub fn collapse(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        if !row.expanded {
            return;
        }
        let end = self.subtree_end(self.selected);
        self.rows.drain(self.selected + 1..end);
        self.rows[self.selected].expanded = false;
    }

    /// `←`: an open row closes, a closed one hands the selection to its parent.
    fn collapse_or_parent(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        if row.expanded {
            self.collapse();
            return;
        }
        let depth = row.depth;
        if let Some(parent) = self.rows[..self.selected]
            .iter()
            .rposition(|row| row.depth < depth)
        {
            self.select(parent);
        }
    }

    /// The children of `parent` as rows; the ones whose key is in `open` are
    /// expanded again, recursively (that is how `r` keeps what was open).
    fn load(
        &self,
        provider: &dyn Provider,
        parent: &Handle,
        depth: usize,
        open: &HashSet<String>,
    ) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        for (handle, node) in provider.children(parent)? {
            if !self.show_all && node.is_hidden() {
                continue;
            }
            self.push_row(provider, &mut rows, handle, node, depth, open);
        }
        Ok(rows)
    }

    fn push_row(
        &self,
        provider: &dyn Provider,
        rows: &mut Vec<Row>,
        handle: Handle,
        node: Node,
        depth: usize,
        open: &HashSet<String>,
    ) {
        let reopen = open.contains(handle.key());
        // A subtree that cannot be read now (gone, refused) stays closed: the
        // rest of the tree is still worth showing.
        let children = if reopen {
            self.load(provider, &handle, depth + 1, open).ok()
        } else {
            None
        };
        rows.push(Row {
            handle,
            node,
            depth,
            expanded: children.is_some(),
        });
        rows.extend(children.unwrap_or_default());
    }

    fn roots(&self, provider: &dyn Provider, open: &HashSet<String>) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        for (handle, node) in provider.apps()? {
            self.push_row(provider, &mut rows, handle, node, 0, open);
        }
        Ok(rows)
    }

    fn open_keys(rows: &[Row]) -> HashSet<String> {
        rows.iter()
            .filter(|row| row.expanded)
            .map(|row| row.handle.key().to_owned())
            .collect()
    }

    /// `r`: reads the selected node and its open subtree again (task 3).
    pub fn refresh(&mut self, provider: &dyn Provider) {
        let Some(row) = self.selected_row() else {
            self.reload(provider);
            return;
        };
        let (handle, depth, expanded) = (row.handle.clone(), row.depth, row.expanded);
        let end = self.subtree_end(self.selected);
        let open = Self::open_keys(&self.rows[self.selected..end]);
        self.selector = None;
        match provider.node(&handle) {
            Ok(node) => self.rows[self.selected].node = node,
            Err(err) => {
                // A dead element leaves the tree with its subtree.
                self.rows.drain(self.selected..end);
                self.select(self.selected.min(self.rows.len().saturating_sub(1)));
                self.fail(&err);
                return;
            }
        }
        if expanded {
            match self.load(provider, &handle, depth + 1, &open) {
                Ok(children) => {
                    self.rows.splice(self.selected + 1..end, children);
                }
                Err(err) => {
                    self.rows.drain(self.selected + 1..end);
                    self.rows[self.selected].expanded = false;
                    self.fail(&err);
                    return;
                }
            }
        }
        self.status = format!("refreshed {}", node_line(&self.rows[self.selected].node, 0));
    }

    /// `R`: every application again, keeping what was open and selected.
    pub fn reload(&mut self, provider: &dyn Provider) {
        let open = Self::open_keys(&self.rows);
        let selected = self.selected_row().map(|row| row.handle.clone());
        match self.roots(provider, &open) {
            Ok(rows) => {
                self.rows = rows;
                self.selector = None;
                self.selected = selected
                    .and_then(|handle| self.position(&handle))
                    .unwrap_or(0);
                self.status = format!("{} applications", self.count_roots());
            }
            Err(err) => self.fail(&err),
        }
    }

    fn count_roots(&self) -> usize {
        self.rows.iter().filter(|row| row.depth == 0).count()
    }

    fn position(&self, handle: &Handle) -> Option<usize> {
        self.rows.iter().position(|row| &row.handle == handle)
    }

    fn is_root(&self, handle: &Handle) -> bool {
        self.rows
            .iter()
            .any(|row| row.depth == 0 && &row.handle == handle)
    }

    /// Opens every ancestor of `handle` and selects it: how focus, cursor and
    /// search land in a tree that is loaded only as far as it was opened.
    pub fn reveal(&mut self, provider: &dyn Provider, handle: &Handle) -> Result<()> {
        if let Some(index) = self.position(handle) {
            self.select(index);
            return Ok(());
        }
        let mut chain = Vec::new();
        let mut current = provider.parent(handle)?;
        while let Some(parent) = current {
            current = provider.parent(&parent)?;
            chain.push(parent);
            if chain.len() > guiro_core::MAX_DEPTH {
                break; // parents that name each other
            }
        }
        chain.reverse();
        // An application that started after the tree was read is not a row
        // yet: read the applications once more.
        let top = chain.first().unwrap_or(handle);
        if self.position(top).is_none() {
            let keep = self.status.clone();
            self.reload(provider);
            self.status = keep;
        }
        let top = chain.first().unwrap_or(handle);
        if !self.is_root(top) {
            return Err(Error::not_found(format!(
                "{} is not under any application of the list: its chain of parents \
                 ends at {}",
                handle.key(),
                top.key()
            ))
            .with_fix("`R` reads the applications again"));
        }
        for ancestor in &chain {
            let index = self
                .position(ancestor)
                .ok_or_else(|| self.hidden(ancestor))?;
            self.select(index);
            self.expand(provider);
        }
        let index = self.position(handle).ok_or_else(|| self.hidden(handle))?;
        self.select(index);
        Ok(())
    }

    fn hidden(&self, handle: &Handle) -> Error {
        let message = format!("{} is not in the tree", handle.key());
        if self.show_all {
            Error::not_found(message)
        } else {
            Error::not_found(format!(
                "{message}: it or an ancestor is offscreen or invisible, `.` shows those"
            ))
        }
    }

    // ---- modes --------------------------------------------------------

    pub fn toggle_mode(&mut self, mode: Mode) {
        self.mode = if self.mode == mode {
            Mode::Manual
        } else {
            mode
        };
        self.tracked = None;
        self.status = match self.mode {
            Mode::Manual => "following nothing".to_owned(),
            Mode::Focus => "following the keyboard focus".to_owned(),
            Mode::Cursor => "following the element under the mouse pointer".to_owned(),
        };
    }

    /// One tick of the mode: when the focused element or the one under the
    /// pointer changed, select it. Returns whether the selection moved.
    pub fn track(&mut self, provider: &dyn Provider) -> bool {
        let found = match self.mode {
            Mode::Manual => return false,
            Mode::Focus => provider.focused(),
            Mode::Cursor => provider
                .pointer()
                .and_then(|(x, y)| provider.at_point(x, y)),
        };
        let (handle, node) = match found {
            Ok(Some(found)) => found,
            Ok(None) => return false,
            // No pointer (Wayland, the fixture) or no focus API: the mode
            // cannot work here, so it is switched off rather than retried
            // five times a second.
            Err(err) if err.code == ErrorCode::Unsupported => {
                self.mode = Mode::Manual;
                self.fail(&err);
                return false;
            }
            // The pointer is over a window guiro may not read, or the
            // element died between the two calls: wait for the next tick.
            Err(err) => {
                self.fail(&err);
                return false;
            }
        };
        if self.tracked.as_ref() == Some(&handle) {
            return false;
        }
        self.tracked = Some(handle.clone());
        match self.reveal(provider, &handle) {
            Ok(()) => {
                self.status = format!("{}: {}", self.mode_name(), node_line(&node, 0));
                true
            }
            Err(err) => {
                self.fail(&err);
                false
            }
        }
    }

    pub fn mode_name(&self) -> &'static str {
        match self.mode {
            Mode::Manual => "manual",
            Mode::Focus => "focus",
            Mode::Cursor => "cursor",
        }
    }

    // ---- selector, search, clipboard -----------------------------------

    /// The selector of the selected row, once `resolve_selector` computed it.
    pub fn selector(&self) -> Option<&std::result::Result<String, String>> {
        let row = self.selected_row()?;
        match &self.selector {
            Some((key, selector)) if key == row.handle.key() => Some(selector),
            _ => None,
        }
    }

    /// Builds the selector of the selected row (§8 `selector_for`) unless it
    /// is already there. Returns whether it did any work.
    pub fn resolve_selector(&mut self, provider: &dyn Provider) -> bool {
        if self.selector().is_some() {
            return false;
        }
        let Some(row) = self.selected_row() else {
            return false;
        };
        let selector = selector_for(provider, &row.handle, &row.node).map_err(|err| err.message);
        self.selector = Some((row.handle.key().to_owned(), selector));
        true
    }

    fn copy(&mut self, provider: &dyn Provider) -> Effect {
        self.resolve_selector(provider);
        match self.selector() {
            Some(Ok(selector)) => {
                let selector = selector.clone();
                self.status = format!("copied {selector}");
                Effect::Copy(selector)
            }
            Some(Err(why)) => {
                self.status = format!("no selector to copy: {why}");
                Effect::None
            }
            None => Effect::None,
        }
    }

    fn search_key(&mut self, provider: &dyn Provider, key: Key, mut text: String) {
        match key {
            Key::Enter => self.search(provider, &text),
            Key::Esc => {}
            Key::Backspace => {
                text.pop();
                self.prompt = Prompt::Search(text);
            }
            Key::Char(ch) => {
                text.push(ch);
                self.prompt = Prompt::Search(text);
            }
            _ => self.prompt = Prompt::Search(text),
        }
    }

    /// `/` + Enter: every match of a §3 selector; the first one is selected.
    pub fn search(&mut self, provider: &dyn Provider, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let matches = Selector::parse(text)
            .map_err(Error::from)
            .and_then(|parsed| find(provider, &parsed));
        match matches {
            Ok(found) if found.is_empty() => {
                self.search = None;
                self.status = format!("nothing matches {text}");
            }
            Ok(found) => {
                self.search = Some(Search {
                    matches: found
                        .into_iter()
                        .map(|matched| (matched.handle, matched.node))
                        .collect(),
                    index: 0,
                });
                self.show_match(provider);
            }
            Err(err) => self.fail(&err),
        }
    }

    fn next_match(&mut self, provider: &dyn Provider, step: isize) {
        let Some(search) = &mut self.search else {
            self.status = "no search yet: `/` and a selector".to_owned();
            return;
        };
        let count = search.matches.len();
        search.index = (search.index + count).saturating_add_signed(step) % count;
        self.show_match(provider);
    }

    fn show_match(&mut self, provider: &dyn Provider) {
        let Some(search) = &self.search else {
            return;
        };
        let (handle, node) = search.matches[search.index].clone();
        let place = format!("{}/{}", search.index + 1, search.matches.len());
        match self.reveal(provider, &handle) {
            Ok(()) => self.status = format!("match {place}: {}", node_line(&node, 0)),
            Err(err) => self.fail(&err),
        }
    }

    // ---- actions ------------------------------------------------------

    /// `a`: the actions the selected node lists (task 4, §4).
    pub fn open_menu(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        let mut actions: Vec<ActionKind> = Vec::new();
        for kind in &row.node.actions {
            if !actions.contains(kind) {
                actions.push(*kind);
            }
        }
        if actions.is_empty() {
            self.status = format!("{} lists no actions", node_line(&row.node, 0));
            return;
        }
        self.prompt = Prompt::Menu { actions, index: 0 };
    }

    fn menu_key(
        &mut self,
        provider: &dyn Provider,
        key: Key,
        actions: Vec<ActionKind>,
        index: usize,
    ) {
        let last = actions.len() - 1;
        match key {
            Key::Up | Key::Char('k') => {
                self.prompt = Prompt::Menu {
                    actions,
                    index: index.saturating_sub(1),
                };
            }
            Key::Down | Key::Char('j') => {
                self.prompt = Prompt::Menu {
                    actions,
                    index: (index + 1).min(last),
                };
            }
            Key::Enter => {
                let kind = actions[index];
                if kind == ActionKind::SetValue {
                    let text = self
                        .selected_row()
                        .and_then(|row| row.node.value.clone())
                        .unwrap_or_default();
                    self.prompt = Prompt::Value { kind, text };
                } else {
                    self.ask(provider, Action::new(kind));
                }
            }
            Key::Esc | Key::Char('q') => {}
            _ => self.prompt = Prompt::Menu { actions, index },
        }
    }

    fn value_key(&mut self, provider: &dyn Provider, key: Key, kind: ActionKind, mut text: String) {
        match key {
            Key::Enter => {
                let action = Action {
                    value: Some(text),
                    ..Action::new(kind)
                };
                self.ask(provider, action);
            }
            Key::Esc => {}
            Key::Backspace => {
                text.pop();
                self.prompt = Prompt::Value { kind, text };
            }
            Key::Char(ch) => {
                text.push(ch);
                self.prompt = Prompt::Value { kind, text };
            }
            _ => self.prompt = Prompt::Value { kind, text },
        }
    }

    /// The confirmation shows what `do --dry-run` would print: the call.
    fn ask(&mut self, provider: &dyn Provider, action: Action) {
        let Some(row) = self.selected_row() else {
            return;
        };
        match provider.plan(&row.handle, &action) {
            Ok(plan) => self.prompt = Prompt::Confirm { action, plan },
            Err(err) => self.fail(&err),
        }
    }

    fn confirm_key(&mut self, provider: &dyn Provider, key: Key, action: Action, plan: String) {
        match key {
            Key::Char('y' | 'Y') | Key::Enter => self.perform(provider, &action),
            Key::Char('n' | 'N' | 'q') | Key::Esc => {
                self.status = format!("{} cancelled", action.kind);
            }
            _ => self.prompt = Prompt::Confirm { action, plan },
        }
    }

    fn perform(&mut self, provider: &dyn Provider, action: &Action) {
        let Some(row) = self.selected_row() else {
            return;
        };
        match guiro_core::marks::perform(provider, &row.handle, action) {
            Ok(outcome) => {
                self.status = format!(
                    "ok  {} via {}  ->  {}",
                    outcome.action,
                    outcome.via,
                    node_line(&outcome.target, 0)
                );
                // §4: `target` is the node read back after the action.
                self.rows[self.selected].node = outcome.target;
                self.selector = None;
            }
            Err(err) => self.fail(&err),
        }
    }

    fn fail(&mut self, err: &Error) {
        self.status = error_text(err).replace('\n', " ");
    }

    // ---- panels -------------------------------------------------------

    /// The left panel: one §5 line per row, indented, with an open/closed mark.
    pub fn tree_lines(&self) -> Vec<String> {
        self.rows.iter().map(row_line).collect()
    }

    /// The right panel: every property of the selected node and its selector.
    pub fn detail_lines(&self) -> Vec<(String, String)> {
        let Some(row) = self.selected_row() else {
            return Vec::new();
        };
        let mut lines = properties(&row.node);
        let selector = match self.selector() {
            Some(Ok(selector)) => selector.clone(),
            Some(Err(why)) => format!("(none: {why})"),
            None => "…".to_owned(),
        };
        lines.push(("selector".to_owned(), selector));
        lines
    }
}

/// `▸ button "Scan" #scanButton (invoke,focus)`: `▸` closed with children,
/// `▾` open, nothing for a leaf.
pub fn row_line(row: &Row) -> String {
    let mark = if row.expanded {
        "▾ "
    } else if row.node.child_count > 0 {
        "▸ "
    } else {
        "  "
    };
    format!(
        "{}{mark}{}",
        "  ".repeat(row.depth),
        node_line(&row.node, 0)
    )
}

/// Every field of §1 the node has, in the §1 order, one `(name, value)` each.
pub fn properties(node: &Node) -> Vec<(String, String)> {
    fn text(rows: &mut Vec<(String, String)>, key: &str, value: Option<&String>) {
        if let Some(value) = value {
            rows.push((key.to_owned(), value.clone()));
        }
    }
    let mut rows: Vec<(String, String)> = vec![("role".to_owned(), node.role.to_string())];
    text(&mut rows, "name", node.name.as_ref());
    text(&mut rows, "native_role", node.native_role.as_ref());
    rows.push(("source".to_owned(), node.source.to_string()));
    if let Some(confidence) = node.confidence {
        rows.push(("confidence".to_owned(), confidence.to_string()));
    }
    text(&mut rows, "description", node.description.as_ref());
    text(&mut rows, "value", node.value.as_ref());
    text(&mut rows, "native_id", node.native_id.as_ref());
    text(&mut rows, "class", node.class.as_ref());
    text(&mut rows, "app", node.app.as_ref());
    if let Some(pid) = node.pid {
        rows.push(("pid".to_owned(), pid.to_string()));
    }
    for (key, bounds) in [
        ("bounds", &node.bounds),
        ("window_bounds", &node.window_bounds),
    ] {
        if let Some(b) = bounds {
            rows.push((
                key.to_owned(),
                format!("x={} y={} w={} h={}", b.x, b.y, b.w, b.h),
            ));
        }
    }
    if !node.states.is_empty() {
        let states: Vec<String> = node.states.iter().map(ToString::to_string).collect();
        rows.push(("states".to_owned(), states.join(", ")));
    }
    if !node.actions.is_empty() {
        let actions: Vec<String> = node.actions.iter().map(ToString::to_string).collect();
        rows.push(("actions".to_owned(), actions.join(", ")));
    }
    rows.push(("child_count".to_owned(), node.child_count.to_string()));
    rows
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::Duration;

    use guiro_core::{ActionOutcome, Check, Event, EventKind, FixtureProvider, find_one};

    use super::*;

    fn fixture(name: &str) -> FixtureProvider {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name);
        FixtureProvider::from_file(&path).unwrap()
    }

    fn handle_of(provider: &dyn Provider, selector: &str) -> Handle {
        find_one(provider, &Selector::parse(selector).unwrap())
            .unwrap()
            .handle
    }

    fn keys(inspector: &mut Inspector, provider: &dyn Provider, keys: &[Key]) -> Vec<Effect> {
        keys.iter()
            .map(|key| inspector.handle_key(provider, *key))
            .collect()
    }

    fn typed(text: &str) -> Vec<Key> {
        text.chars().map(Key::Char).collect()
    }

    /// The fixture with a mouse pointer: `at_point` answers with whatever
    /// the test put under it.
    struct Pointer {
        inner: FixtureProvider,
        under: Mutex<Option<Handle>>,
        /// A provider that loses the application above a window (the AT-SPI
        /// bug batch 09 found: the window's parent read as the desktop).
        orphan_windows: bool,
    }

    impl Provider for Pointer {
        fn apps(&self) -> Result<Vec<(Handle, Node)>> {
            self.inner.apps()
        }
        fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
            self.inner.children(of)
        }
        fn node(&self, handle: &Handle) -> Result<Node> {
            self.inner.node(handle)
        }
        fn at_point(&self, _x: i32, _y: i32) -> Result<Option<(Handle, Node)>> {
            let under = self.under.lock().unwrap().clone();
            match under {
                Some(handle) => Ok(Some((handle.clone(), self.inner.node(&handle)?))),
                None => Ok(None),
            }
        }
        fn focused(&self) -> Result<Option<(Handle, Node)>> {
            self.inner.focused()
        }
        fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
            if self.orphan_windows && handle.key().matches('/').count() == 1 {
                return Ok(None);
            }
            self.inner.parent(handle)
        }
        fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
            self.inner.perform(handle, action)
        }
        fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
            self.inner.subscribe(kinds)
        }
        fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
            self.inner.next_event(timeout)
        }
        fn pointer(&self) -> Result<(i32, i32)> {
            Ok((0, 0))
        }
        fn doctor(&self) -> Vec<Check> {
            Vec::new()
        }
    }

    #[test]
    fn the_tree_opens_lazily_on_enter() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        assert_eq!(
            inspector.tree_lines(),
            [r#"▸ application "sample-app" [focused]"#]
        );

        keys(&mut inspector, &provider, &[Key::Enter]);
        assert_eq!(inspector.rows().len(), 2);
        assert!(inspector.rows()[0].expanded);
        assert_eq!(
            inspector.tree_lines()[1],
            r#"  ▸ window "Sample Application" #mainWindow [focused]"#
        );

        // Down, open the window: its three children follow it, one level deeper.
        keys(&mut inspector, &provider, &[Key::Down, Key::Right]);
        let lines = inspector.tree_lines();
        assert_eq!(
            lines[2..],
            [
                "    ▸ menu_bar",
                "    ▸ tab_list #tabs",
                r#"    ▸ tab_panel "General""#,
                "    ▸ status_bar",
            ]
        );

        // Enter on an open row closes it with everything under it.
        keys(&mut inspector, &provider, &[Key::Up, Key::Enter]);
        assert_eq!(inspector.rows().len(), 1);
        assert!(!inspector.rows()[0].expanded);
    }

    #[test]
    fn left_closes_then_climbs_to_the_parent() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        keys(
            &mut inspector,
            &provider,
            &[Key::Enter, Key::Down, Key::Enter, Key::Down, Key::Down],
        );
        assert_eq!(
            inspector.selected_row().unwrap().node.native_id.as_deref(),
            Some("tabs")
        );
        keys(&mut inspector, &provider, &[Key::Left]);
        assert_eq!(inspector.selected(), 1, "the window");
        keys(&mut inspector, &provider, &[Key::Left]);
        assert_eq!(inspector.rows().len(), 2, "the window closed");
        keys(&mut inspector, &provider, &[Key::Left]);
        assert_eq!(inspector.selected(), 0, "the application");
    }

    #[test]
    fn hidden_nodes_appear_only_with_dot() {
        let provider = fixture("kesl-gui-probe.json");
        let all = find(&provider, &Selector::parse(r#"combo_box"#).unwrap()).unwrap();
        let offscreen = &all[0];
        assert!(offscreen.node.is_hidden());

        let mut inspector = Inspector::new(&provider).unwrap();
        let err = inspector.reveal(&provider, &offscreen.handle).unwrap_err();
        assert!(err.message.contains("`.` shows those"), "{}", err.message);

        keys(&mut inspector, &provider, &[Key::Char('.')]);
        assert!(inspector.show_all);
        inspector.reveal(&provider, &offscreen.handle).unwrap();
        assert_eq!(inspector.selected_row().unwrap().handle, offscreen.handle);
    }

    #[test]
    fn the_details_carry_every_property_and_the_selector() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        let scan = handle_of(&provider, r#"button[name="Scan"]"#);
        inspector.reveal(&provider, &scan).unwrap();

        let before = inspector.detail_lines();
        assert_eq!(
            before.last().unwrap(),
            &("selector".to_owned(), "…".to_owned())
        );
        assert!(inspector.resolve_selector(&provider));
        assert!(!inspector.resolve_selector(&provider), "cached");

        let lines = inspector.detail_lines();
        let get = |key: &str| {
            lines
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(get("role"), Some("button"));
        assert_eq!(get("name"), Some("Scan"));
        assert_eq!(get("native_id"), Some("scanButton"));
        assert_eq!(get("app"), Some("sample-app"));
        assert_eq!(get("pid"), Some("4242"));
        assert_eq!(get("actions"), Some("invoke, focus"));
        assert!(get("states").unwrap().contains("default"));
        assert!(get("bounds").unwrap().starts_with("x="));
        assert_eq!(get("child_count"), Some("0"));
        assert_eq!(
            get("selector"),
            Some(r#"application[name="sample-app"] >> *[id="scanButton"]"#)
        );

        // Moving on drops the cached selector of the old row.
        inspector.move_by(1);
        assert_eq!(inspector.detail_lines().last().unwrap().1, "…");
    }

    #[test]
    fn the_copied_selector_finds_exactly_that_node() {
        for (file, selector) in [
            ("sample-app.json", r#"button[name="Scan now"]"#),
            ("kesl-gui-probe.json", r#"button"#),
        ] {
            let provider = fixture(file);
            let target = find(&provider, &Selector::parse(selector).unwrap())
                .unwrap()
                .into_iter()
                .find(|matched| !matched.node.is_hidden())
                .unwrap();
            let mut inspector = Inspector::new(&provider).unwrap();
            inspector.reveal(&provider, &target.handle).unwrap();

            let Effect::Copy(copied) = inspector.handle_key(&provider, Key::Char('y')) else {
                panic!("{file}: nothing copied: {}", inspector.status);
            };
            let found = find(&provider, &Selector::parse(&copied).unwrap()).unwrap();
            assert_eq!(found.len(), 1, "{file}: {copied}");
            assert_eq!(found[0].handle, target.handle, "{file}: {copied}");
        }
    }

    #[test]
    fn search_selects_each_match_in_turn() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        keys(&mut inspector, &provider, &[Key::Char('/')]);
        keys(&mut inspector, &provider, &typed("tab_list > taX"));
        keys(&mut inspector, &provider, &[Key::Backspace, Key::Char('b')]);
        assert_eq!(
            inspector.prompt,
            Prompt::Search("tab_list > tab".to_owned())
        );
        keys(&mut inspector, &provider, &[Key::Enter]);
        assert_eq!(inspector.prompt, Prompt::None);
        assert!(
            inspector.status.starts_with("match 1/3"),
            "{}",
            inspector.status
        );
        assert_eq!(
            inspector.selected_row().unwrap().node.name.as_deref(),
            Some("General")
        );

        keys(&mut inspector, &provider, &[Key::Char('n'), Key::Char('n')]);
        assert_eq!(
            inspector.selected_row().unwrap().node.name.as_deref(),
            Some("About")
        );
        keys(&mut inspector, &provider, &[Key::Char('n')]);
        assert_eq!(
            inspector.selected_row().unwrap().node.name.as_deref(),
            Some("General")
        );
        keys(&mut inspector, &provider, &[Key::Char('N')]);
        assert_eq!(
            inspector.selected_row().unwrap().node.name.as_deref(),
            Some("About")
        );

        // `/` again starts empty; a bad selector is a status line.
        keys(&mut inspector, &provider, &[Key::Char('/')]);
        assert_eq!(inspector.prompt, Prompt::Search(String::new()));
        keys(&mut inspector, &provider, &[Key::Esc]);
        inspector.search(&provider, "button[name=Scan]");
        assert!(inspector.status.contains("usage"), "{}", inspector.status);
        inspector.search(&provider, r#"button[name="Nope"]"#);
        assert_eq!(inspector.status, r#"nothing matches button[name="Nope"]"#);
    }

    #[test]
    fn focus_mode_follows_the_focused_element() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        assert!(!inspector.track(&provider), "manual follows nothing");
        keys(&mut inspector, &provider, &[Key::Char('f')]);
        assert_eq!(inspector.mode, Mode::Focus);
        assert!(inspector.track(&provider));
        let focused = provider.focused().unwrap().unwrap();
        assert_eq!(inspector.selected_row().unwrap().handle, focused.0);

        // No change, no move: the user may walk away from it meanwhile.
        inspector.move_by(-1);
        assert!(!inspector.track(&provider));
        keys(&mut inspector, &provider, &[Key::Char('f')]);
        assert_eq!(inspector.mode, Mode::Manual);
    }

    #[test]
    fn cursor_mode_selects_what_is_under_the_pointer() {
        let inner = fixture("sample-app.json");
        let scan = handle_of(&inner, r#"button[name="Scan"]"#);
        let proxy = handle_of(&inner, r#"check_box"#);
        let provider = Pointer {
            inner,
            under: Mutex::new(Some(scan.clone())),
            orphan_windows: false,
        };
        let mut inspector = Inspector::new(&provider).unwrap();
        keys(&mut inspector, &provider, &[Key::Char('c')]);
        assert_eq!(inspector.mode, Mode::Cursor);
        assert!(inspector.track(&provider));
        assert_eq!(inspector.selected_row().unwrap().handle, scan);
        assert!(inspector.status.starts_with("cursor: button \"Scan\""));

        *provider.under.lock().unwrap() = Some(proxy.clone());
        assert!(inspector.track(&provider));
        assert_eq!(inspector.selected_row().unwrap().handle, proxy);

        // `f` swaps the mode, it does not add one.
        keys(&mut inspector, &provider, &[Key::Char('f')]);
        assert_eq!(inspector.mode, Mode::Focus);
    }

    #[test]
    fn a_chain_of_parents_that_misses_the_application_is_said_so() {
        let inner = fixture("sample-app.json");
        let scan = handle_of(&inner, r#"button[name="Scan"]"#);
        let provider = Pointer {
            inner,
            under: Mutex::new(None),
            orphan_windows: true,
        };
        let mut inspector = Inspector::new(&provider).unwrap();
        let err = inspector.reveal(&provider, &scan).unwrap_err();
        assert!(
            err.message.contains("not under any application"),
            "{}",
            err.message
        );
        assert_eq!(inspector.rows().len(), 1, "nothing was opened");
    }

    #[test]
    fn cursor_mode_switches_off_without_a_pointer() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        keys(&mut inspector, &provider, &[Key::Char('c')]);
        assert!(!inspector.track(&provider));
        assert_eq!(inspector.mode, Mode::Manual);
        assert!(
            inspector.status.contains("unsupported"),
            "{}",
            inspector.status
        );
    }

    #[test]
    fn an_action_runs_only_after_confirmation() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        let check = handle_of(&provider, "check_box");
        inspector.reveal(&provider, &check).unwrap();

        keys(&mut inspector, &provider, &[Key::Char('a')]);
        assert_eq!(
            inspector.prompt,
            Prompt::Menu {
                actions: vec![ActionKind::Toggle, ActionKind::Focus],
                index: 0
            }
        );
        // Enter asks, `n` cancels: nothing was performed.
        keys(&mut inspector, &provider, &[Key::Enter]);
        assert!(
            matches!(&inspector.prompt, Prompt::Confirm { action, .. } if action.kind == ActionKind::Toggle)
        );
        keys(&mut inspector, &provider, &[Key::Char('n')]);
        assert_eq!(inspector.prompt, Prompt::None);
        assert!(provider.journal().is_empty());
        assert_eq!(inspector.status, "toggle cancelled");

        keys(
            &mut inspector,
            &provider,
            &[Key::Char('a'), Key::Enter, Key::Char('y')],
        );
        assert_eq!(provider.journal().len(), 1);
        assert!(
            inspector.status.starts_with("ok  toggle via semantic"),
            "{}",
            inspector.status
        );
        assert!(
            inspector
                .selected_row()
                .unwrap()
                .node
                .has_state(guiro_core::State::Checked),
            "the row shows the node read back after the action"
        );
    }

    #[test]
    fn set_value_asks_for_the_value_first() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        inspector
            .reveal(&provider, &handle_of(&provider, r#"edit[id="hostInput"]"#))
            .unwrap();
        keys(&mut inspector, &provider, &[Key::Char('a'), Key::Enter]);
        // The field starts with the current value, to be edited.
        assert_eq!(
            inspector.prompt,
            Prompt::Value {
                kind: ActionKind::SetValue,
                text: "localhost".to_owned()
            }
        );
        keys(&mut inspector, &provider, &[Key::Backspace; 9]);
        keys(&mut inspector, &provider, &typed("example.org"));
        keys(&mut inspector, &provider, &[Key::Enter]);
        let Prompt::Confirm { action, .. } = &inspector.prompt else {
            panic!("{:?}", inspector.prompt);
        };
        assert_eq!(action.value.as_deref(), Some("example.org"));
        keys(&mut inspector, &provider, &[Key::Char('y')]);
        assert_eq!(
            inspector.selected_row().unwrap().node.value.as_deref(),
            Some("example.org")
        );
    }

    #[test]
    fn a_node_without_actions_has_no_menu() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        keys(&mut inspector, &provider, &[Key::Char('a')]);
        assert_eq!(inspector.prompt, Prompt::None);
        assert!(
            inspector.status.ends_with("lists no actions"),
            "{}",
            inspector.status
        );
    }

    #[test]
    fn refresh_keeps_what_was_open() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        inspector
            .reveal(&provider, &handle_of(&provider, "check_box"))
            .unwrap();
        let lines = inspector.tree_lines();

        inspector.select(0);
        keys(&mut inspector, &provider, &[Key::Char('r')]);
        assert_eq!(inspector.tree_lines(), lines);
        assert!(
            inspector.status.starts_with("refreshed"),
            "{}",
            inspector.status
        );

        keys(&mut inspector, &provider, &[Key::Char('R')]);
        assert_eq!(inspector.tree_lines(), lines);
        assert_eq!(inspector.selected(), 0);
    }

    #[test]
    fn refresh_of_a_dead_element_removes_its_row() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        keys(&mut inspector, &provider, &[Key::Enter]);
        // A row whose element no longer exists.
        inspector.rows.push(Row {
            handle: Handle::opaque("f0/9"),
            node: inspector.rows[1].node.clone(),
            depth: 1,
            expanded: false,
        });
        inspector.select(2);
        keys(&mut inspector, &provider, &[Key::Char('r')]);
        assert_eq!(inspector.rows().len(), 2);
        assert_eq!(inspector.selected(), 1);
        assert!(
            inspector.status.starts_with("guiro: "),
            "{}",
            inspector.status
        );
    }

    #[test]
    fn quit_from_browsing_but_not_from_a_prompt() {
        let provider = fixture("sample-app.json");
        let mut inspector = Inspector::new(&provider).unwrap();
        keys(&mut inspector, &provider, &[Key::Char('/')]);
        assert_eq!(
            inspector.handle_key(&provider, Key::Char('q')),
            Effect::None
        );
        assert_eq!(inspector.handle_key(&provider, Key::Esc), Effect::None);
        assert_eq!(
            inspector.handle_key(&provider, Key::Char('q')),
            Effect::Quit
        );
        keys(&mut inspector, &provider, &[Key::Char('/')]);
        assert_eq!(
            inspector.handle_key(&provider, Key::Interrupt),
            Effect::Quit
        );
    }
}

use std::collections::{HashMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorCode, Result};
use crate::node::{Node, Role, Source, State};
use crate::provider::{Handle, MAX_DEPTH, MAX_NODES, Provider, too_many_nodes};
use crate::render::label;
use crate::wire::wire_enum;

/// How two steps are related (§3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    /// `>` — direct child.
    Child,
    /// `>>` — descendant at any depth.
    Descendant,
}

/// Node attributes a filter can compare (§3 `attr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attr {
    Name,
    Id,
    Class,
    Value,
    Description,
    NativeRole,
    App,
    Pid,
    Source,
}

impl Attr {
    fn of(self, node: &Node) -> Option<&str> {
        match self {
            Attr::Name => node.name.as_deref(),
            Attr::Id => node.native_id.as_deref(),
            Attr::Class => node.class.as_deref(),
            Attr::Value => node.value.as_deref(),
            Attr::Description => node.description.as_deref(),
            Attr::NativeRole => node.native_role.as_deref(),
            Attr::App => node.app.as_deref(),
            // `pid` and `source` are not strings on the node; the caller
            // renders them first.
            Attr::Pid | Attr::Source => None,
        }
    }
}

wire_enum!(Attr);

/// Filter comparison (§3 `op`). Only `~=` ignores case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Exact,
    Contains,
    Prefix,
    Suffix,
}

impl Op {
    fn matches(self, actual: &str, expected: &str) -> bool {
        match self {
            Op::Exact => actual == expected,
            Op::Contains => actual.to_lowercase().contains(&expected.to_lowercase()),
            Op::Prefix => actual.starts_with(expected),
            Op::Suffix => actual.ends_with(expected),
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Op::Exact => "=",
            Op::Contains => "~=",
            Op::Prefix => "^=",
            Op::Suffix => "$=",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub attr: Attr,
    pub op: Op,
    pub value: String,
}

impl Filter {
    fn matches(&self, node: &Node) -> bool {
        match self.attr {
            Attr::Pid => node
                .pid
                .is_some_and(|pid| self.op.matches(&pid.to_string(), &self.value)),
            Attr::Source => self.op.matches(&node.source.to_string(), &self.value),
            attr => match attr.of(node) {
                Some(actual) => self.op.matches(actual, &self.value),
                None => false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pseudo {
    /// 1-based, counted among the siblings that already matched (§3).
    Nth(u32),
    Enabled,
    Focused,
    Visible,
    Checked,
    Selected,
}

impl Pseudo {
    fn matches(self, node: &Node) -> bool {
        match self {
            // Counted by the matcher, which knows the parent.
            Pseudo::Nth(_) => true,
            Pseudo::Enabled => node.has_state(State::Enabled),
            Pseudo::Focused => node.has_state(State::Focused),
            Pseudo::Visible => node.is_visible(),
            Pseudo::Checked => node.has_state(State::Checked),
            Pseudo::Selected => node.has_state(State::Selected),
        }
    }
}

/// One `step` of §3: a role (or `*`), filters, pseudo-classes.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub role: Option<Role>,
    pub filters: Vec<Filter>,
    pub pseudos: Vec<Pseudo>,
}

impl Step {
    /// §3: the head step addresses applications when it names the role or
    /// filters by `app`/`pid`; otherwise the search covers every app.
    #[must_use]
    pub fn targets_apps(&self) -> bool {
        self.role == Some(Role::Application)
            || self
                .filters
                .iter()
                .any(|filter| matches!(filter.attr, Attr::App | Attr::Pid))
    }

    fn matches(&self, node: &Node) -> bool {
        self.role.is_none_or(|role| role == node.role)
            && self.filters.iter().all(|filter| filter.matches(node))
            && self.pseudos.iter().all(|pseudo| pseudo.matches(node))
    }

    fn nth(&self) -> Option<u32> {
        self.pseudos.iter().find_map(|pseudo| match pseudo {
            Pseudo::Nth(n) => Some(*n),
            _ => None,
        })
    }
}

/// A parsed selector. `input` is kept so errors can quote what was written.
#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    pub input: String,
    pub head: Step,
    pub tail: Vec<(Combinator, Step)>,
}

/// Why a selector did not parse: where, and what was expected there (§3).
#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub input: String,
    pub position: usize,
    pub expected: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid selector {:?}: at position {}: expected {}",
            self.input, self.position, self.expected
        )
    }
}

impl std::error::Error for ParseError {}

impl From<ParseError> for Error {
    fn from(err: ParseError) -> Self {
        Error::usage(err.to_string())
    }
}

struct Parser {
    input: String,
    chars: Vec<char>,
    pos: usize,
}

/// Parser results are separate from the §6 error type until the caller
/// decides which code they deserve (the CLI maps them to `usage`).
type Parsed<T> = std::result::Result<T, ParseError>;

const ATTRS: &str = "name, id, class, value, description, native_role, app, pid, source";
const PSEUDOS: &str = ":nth(N), :enabled, :focused, :visible, :checked, :selected";

impl Parser {
    fn new(input: &str) -> Self {
        Self {
            input: input.to_owned(),
            chars: input.chars().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek();
        if ch.is_some() {
            self.pos += 1;
        }
        ch
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn error(&self, expected: &str) -> ParseError {
        self.error_at(self.pos, expected)
    }

    fn error_at(&self, position: usize, expected: &str) -> ParseError {
        ParseError {
            input: self.input.clone(),
            position,
            expected: expected.to_owned(),
        }
    }

    fn expect(&mut self, ch: char) -> Parsed<()> {
        if self.peek() == Some(ch) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error(&format!("{ch:?}")))
        }
    }

    fn identifier(&mut self, expected: &str) -> Parsed<String> {
        let start = self.pos;
        let mut text = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                text.push(ch);
                self.pos += 1;
            } else {
                break;
            }
        }
        if text.is_empty() {
            return Err(self.error_at(start, expected));
        }
        Ok(text)
    }

    fn quoted(&mut self) -> Parsed<String> {
        let start = self.pos;
        self.expect('"')?;
        let mut value = String::new();
        loop {
            match self.bump() {
                Some('"') => return Ok(value),
                // §3: `\"` is a quote, `\\` a backslash; nothing else follows a backslash.
                Some('\\') => match self.bump() {
                    Some(ch @ ('"' | '\\')) => value.push(ch),
                    _ => {
                        return Err(
                            self.error_at(self.pos - 1, "`\\\"` or `\\\\` after a backslash")
                        );
                    }
                },
                Some(ch) => value.push(ch),
                None => return Err(self.error_at(start, "a closing '\"'")),
            }
        }
    }

    fn combinator(&mut self) -> Option<Combinator> {
        if self.peek() != Some('>') {
            return None;
        }
        self.pos += 1;
        if self.peek() == Some('>') {
            self.pos += 1;
            Some(Combinator::Descendant)
        } else {
            Some(Combinator::Child)
        }
    }

    fn step(&mut self) -> Parsed<Step> {
        let role = if self.peek() == Some('*') {
            self.pos += 1;
            None
        } else {
            let start = self.pos;
            let name = self.identifier("a role or `*`")?;
            Some(name.parse::<Role>().map_err(|why| {
                self.error_at(start, &format!("a role from contracts.md §2 ({why})"))
            })?)
        };

        let mut filters = Vec::new();
        let mut pseudos = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some('[') => filters.push(self.filter()?),
                Some(':') => {
                    let start = self.pos;
                    let pseudo = self.pseudo()?;
                    if matches!(pseudo, Pseudo::Nth(_))
                        && pseudos.iter().any(|p| matches!(p, Pseudo::Nth(_)))
                    {
                        return Err(self.error_at(start, "at most one :nth per step"));
                    }
                    pseudos.push(pseudo);
                }
                _ => break,
            }
        }
        Ok(Step {
            role,
            filters,
            pseudos,
        })
    }

    fn filter(&mut self) -> Parsed<Filter> {
        self.pos += 1; // '['
        self.skip_ws();
        let start = self.pos;
        let name = self.identifier(&format!("an attribute ({ATTRS})"))?;
        let attr = name
            .parse::<Attr>()
            .map_err(|_| self.error_at(start, &format!("an attribute ({ATTRS})")))?;
        self.skip_ws();
        let op = self.op()?;
        self.skip_ws();
        let value = self.quoted()?;
        self.skip_ws();
        self.expect(']')?;
        Ok(Filter { attr, op, value })
    }

    fn op(&mut self) -> Parsed<Op> {
        let expected = "one of =, ~=, ^=, $=";
        let start = self.pos;
        let first = match self.bump() {
            Some(ch) => ch,
            None => return Err(self.error_at(start, expected)),
        };
        let op = match first {
            '=' => Op::Exact,
            '~' | '^' | '$' => {
                let second = self.bump();
                if second != Some('=') {
                    return Err(self.error_at(start, expected));
                }
                match first {
                    '~' => Op::Contains,
                    '^' => Op::Prefix,
                    _ => Op::Suffix,
                }
            }
            _ => return Err(self.error_at(start, expected)),
        };
        Ok(op)
    }

    fn pseudo(&mut self) -> Parsed<Pseudo> {
        self.pos += 1; // ':'
        let start = self.pos - 1;
        let name = self.identifier(&format!("a pseudo-class ({PSEUDOS})"))?;
        let state_pseudo = match name.as_str() {
            "enabled" => Some(Pseudo::Enabled),
            "focused" => Some(Pseudo::Focused),
            "visible" => Some(Pseudo::Visible),
            "checked" => Some(Pseudo::Checked),
            "selected" => Some(Pseudo::Selected),
            "nth" => None,
            _ => return Err(self.error_at(start, &format!("a pseudo-class ({PSEUDOS})"))),
        };
        if let Some(pseudo) = state_pseudo {
            return Ok(pseudo);
        }
        self.expect('(')?;
        let digits_start = self.pos;
        let mut digits = String::new();
        while let Some(ch) = self.peek() {
            if !ch.is_ascii_digit() {
                break;
            }
            digits.push(ch);
            self.pos += 1;
        }
        if digits.is_empty() {
            return Err(self.error_at(digits_start, "a number, counting from 1"));
        }
        self.expect(')')?;
        let index: u32 = digits
            .parse()
            .map_err(|_| self.error_at(digits_start, "a number that fits in 32 bits"))?;
        if index == 0 {
            return Err(self.error_at(digits_start, "a number from 1, not 0"));
        }
        Ok(Pseudo::Nth(index))
    }
}

impl Selector {
    /// Parses the §3 grammar. Whitespace around combinators is allowed;
    /// in a filter value `\"` is a quote and `\\` a backslash.
    pub fn parse(input: &str) -> Parsed<Self> {
        let mut parser = Parser::new(input);
        parser.skip_ws();
        let head = parser.step()?;
        let mut tail = Vec::new();
        loop {
            parser.skip_ws();
            let Some(combinator) = parser.combinator() else {
                break;
            };
            parser.skip_ws();
            tail.push((combinator, parser.step()?));
        }
        parser.skip_ws();
        if parser.peek().is_some() {
            return Err(parser.error("`>`, `>>` or the end of the selector"));
        }
        Ok(Self {
            input: input.to_owned(),
            head,
            tail,
        })
    }

    /// The same selector, matching only nodes of `source` at its last step
    /// (`--source`, §10.3 `source?`): a source that has no tree for the
    /// application finds nothing, instead of the next rung's node.
    #[must_use]
    pub fn only_from(mut self, source: Source) -> Self {
        let last = match self.tail.last_mut() {
            Some((_, step)) => step,
            None => &mut self.head,
        };
        last.filters.push(Filter {
            attr: Attr::Source,
            op: Op::Exact,
            value: source.to_string(),
        });
        self
    }
}

/// One element of the ancestor chain, enough to tell matches apart (§6
/// `ambiguous`) without carrying whole nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct PathStep {
    pub role: Role,
    pub name: Option<String>,
}

impl PathStep {
    fn of(node: &Node) -> Self {
        Self {
            role: node.role,
            name: node.name.clone(),
        }
    }
}

/// A node that matched, with the handle to act on it and the path it was
/// found by.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub handle: Handle,
    pub node: Node,
    pub path: Vec<PathStep>,
}

impl Match {
    /// `window "Sample" > tab_list > tab "Network"` — the §5 line format,
    /// joined with ` > `.
    #[must_use]
    pub fn path_string(&self) -> String {
        self.path
            .iter()
            .map(|step| label(step.role, step.name.as_deref()))
            .collect::<Vec<_>>()
            .join(" > ")
    }
}

/// Matches per parent, so `:nth(N)` counts siblings only (§3).
type Counters = HashMap<String, u32>;

fn nth_ok(step: &Step, counters: &mut Counters, parent: &Handle) -> bool {
    let Some(want) = step.nth() else {
        return true;
    };
    let seen = counters.entry(parent.key().to_owned()).or_insert(0);
    *seen += 1;
    *seen == want
}

/// Every node `selector` matches, in document order.
///
/// Traversal is lazy: a provider is only asked for the children it needs, so
/// `application[name="x"] > window` never reads below the windows.
pub fn find(provider: &dyn Provider, selector: &Selector) -> Result<Vec<Match>> {
    find_in(provider, selector, &|_| true)
}

/// [`find`] over the applications `scope` keeps. A head step that does not
/// address applications walks every application's whole tree; a caller that
/// already knows where its element lives (`wait` re-checking the same
/// selector) passes that application here instead of re-reading the desktop.
///
/// A head step that addresses applications is not scoped: it reads nothing
/// below the applications it names anyway, and `:nth` counts all of them.
pub fn find_in(
    provider: &dyn Provider,
    selector: &Selector,
    scope: &dyn Fn(&Node) -> bool,
) -> Result<Vec<Match>> {
    let mut matches = Vec::new();
    let mut counters = Counters::new();
    let apps = provider.apps()?;

    if selector.head.targets_apps() {
        for (handle, node) in apps {
            if selector.head.matches(&node) && nth_ok(&selector.head, &mut counters, &ROOT) {
                matches.push(Match {
                    path: vec![PathStep::of(&node)],
                    handle,
                    node,
                });
            }
        }
    } else {
        let mut seen = HashSet::new();
        for (handle, node) in apps.iter().filter(|(_, node)| scope(node)) {
            let mut path = vec![PathStep::of(node)];
            let walked = walk(
                provider,
                handle,
                &mut path,
                &selector.head,
                &mut counters,
                &mut seen,
                &mut matches,
            );
            // An application the OS will not let us read (UIPI on Windows)
            // is skipped by a search that did not name it: it must not hide
            // the others, and `wait` must keep waiting through it. Naming it
            // (`application[…] >> …`) reports `permission_denied`. One that
            // has exited is skipped inside `walk` (`children_unless_gone`).
            match walked {
                Err(err) if err.code == ErrorCode::PermissionDenied => {}
                other => other?,
            }
        }
    }

    for (combinator, step) in &selector.tail {
        matches = expand(provider, matches, *combinator, step)?;
    }
    Ok(matches)
}

/// The desktop is the shared parent of every application, so `:nth` on an
/// app-scoped head step counts applications in one group.
static ROOT: Handle = Handle::ROOT;

/// Depth-first, in document order. A node already in `seen` is skipped with
/// its whole subtree: `a >> b` with `a` nested in another `a` would otherwise
/// reach every `b` once per matching ancestor and report one node as several
/// (`ambiguous` with identical candidates), and `:nth` would count it twice.
fn walk(
    provider: &dyn Provider,
    parent: &Handle,
    path: &mut Vec<PathStep>,
    step: &Step,
    counters: &mut Counters,
    seen: &mut HashSet<Handle>,
    out: &mut Vec<Match>,
) -> Result<()> {
    if path.len() > MAX_DEPTH {
        return Ok(());
    }
    for (handle, node) in children_unless_gone(provider, parent, path)? {
        if !seen.insert(handle.clone()) {
            continue;
        }
        if seen.len() > MAX_NODES {
            return Err(too_many_nodes());
        }
        path.push(PathStep::of(&node));
        if step.matches(&node) && nth_ok(step, counters, parent) {
            out.push(Match {
                handle: handle.clone(),
                node: node.clone(),
                path: path.clone(),
            });
        }
        walk(provider, &handle, path, step, counters, seen, out)?;
        path.pop();
    }
    Ok(())
}

/// The children of `parent`, where `path` is the path down to it. An
/// application that has exited may still be listed by the registry for a few
/// seconds (WSLg keeps a killed one), and reading it answers `stale`: it has
/// no children, so a search skips it instead of stopping, and the other
/// applications, or the new instance of the same one, still answer. `stale`
/// below an application is not skipped: there it means an element moved
/// while the search read a live application, and an empty answer would be a
/// wrong `not_found`.
fn children_unless_gone(
    provider: &dyn Provider,
    parent: &Handle,
    path: &[PathStep],
) -> Result<Vec<(Handle, Node)>> {
    // A path of one step is the application itself: `find_in` starts every
    // path with the application.
    let is_application = path.len() == 1;
    match provider.children(parent) {
        Err(err) if err.code == ErrorCode::Stale && is_application => Ok(Vec::new()),
        other => other,
    }
}

fn expand(
    provider: &dyn Provider,
    current: Vec<Match>,
    combinator: Combinator,
    step: &Step,
) -> Result<Vec<Match>> {
    let mut out = Vec::new();
    let mut counters = Counters::new();
    // Shared by every match: `current` is in document order, so an ancestor
    // is walked before the matches nested in it, which then add nothing.
    let mut seen = HashSet::new();
    for matched in current {
        match combinator {
            Combinator::Child => {
                for (handle, node) in
                    children_unless_gone(provider, &matched.handle, &matched.path)?
                {
                    if step.matches(&node) && nth_ok(step, &mut counters, &matched.handle) {
                        let mut path = matched.path.clone();
                        path.push(PathStep::of(&node));
                        out.push(Match { handle, node, path });
                    }
                }
            }
            Combinator::Descendant => {
                let mut path = matched.path.clone();
                walk(
                    provider,
                    &matched.handle,
                    &mut path,
                    step,
                    &mut counters,
                    &mut seen,
                    &mut out,
                )?;
            }
        }
    }
    Ok(out)
}

/// Exactly one match, or `not_found` / `ambiguous` with every candidate (§3).
pub fn find_one(provider: &dyn Provider, selector: &Selector) -> Result<Match> {
    exactly_one(selector, find(provider, selector)?)
}

/// What [`find_one`] makes of a result: one match, or the §6 error that says
/// why not. Public for callers that search with [`find_in`].
pub fn exactly_one(selector: &Selector, matches: Vec<Match>) -> Result<Match> {
    match matches.len() {
        0 => Err(
            Error::not_found(format!("nothing matches {:?}", selector.input))
                .with_fix("look at what is there: `guiro tree --all` or `guiro find '*'`"),
        ),
        1 => Ok(matches
            .into_iter()
            .next()
            .expect("matches.len() == 1 was just checked")),
        count => Err(Error::ambiguous(
            format!("{count} nodes match {:?}", selector.input),
            matches.iter().map(Match::path_string).collect(),
        )),
    }
}

/// The shortest selector that addresses `node` and nothing else (batch 03):
/// `id`, then `name`, then a path of `:nth` steps.
///
/// The selector is scoped to the node's application: that is how a test
/// addresses an element (§11.3 `Locator`), and it keeps the uniqueness check
/// to one tree instead of the whole desktop.
pub fn selector_for(provider: &dyn Provider, handle: &Handle, node: &Node) -> Result<String> {
    let head = app_head(provider, node)?;
    if node.role == Role::Application {
        return Ok(head);
    }
    for text in short_candidates(&head, node).into_iter().flatten() {
        if addresses_exactly(provider, &text, handle)? {
            return Ok(text);
        }
    }
    path_selector(provider, &head, handle, node)
}

/// Every selector [`selector_for`] would consider that addresses exactly
/// this node, best first: the `id`, the role and `name`, the `:nth` path
/// (always unique, so the list is never empty). §10.3 `selector` answers the
/// first and lists the rest as `alternatives`.
pub fn selector_candidates(
    provider: &dyn Provider,
    handle: &Handle,
    node: &Node,
) -> Result<Vec<String>> {
    let head = app_head(provider, node)?;
    if node.role == Role::Application {
        return Ok(vec![head]);
    }
    let mut out = Vec::new();
    for text in short_candidates(&head, node).into_iter().flatten() {
        if addresses_exactly(provider, &text, handle)? {
            out.push(text);
        }
    }
    out.push(path_selector(provider, &head, handle, node)?);
    Ok(out)
}

/// `head >> *[id="…"]` and `head >> role[name="…"]`, values escaped (§3).
fn short_candidates(head: &str, node: &Node) -> [Option<String>; 2] {
    let by_id = node
        .native_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(|id| format!("{head} >> *[id={}]", quote(id)));
    let by_name = node
        .name
        .as_deref()
        .filter(|name| !name.is_empty())
        .map(|name| format!("{head} >> {}[name={}]", node.role, quote(name)));
    [by_id, by_name]
}

/// A filter value as §3 writes it: in double quotes, with `"` and `\`
/// escaped by a backslash. `Selector::parse` reads it back unchanged.
#[must_use]
pub fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        if matches!(ch, '"' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// `application[name="…"]`, or `application[pid="…"]` when the name is not
/// unique — a pid is stable for one run, a name is stable across runs (§11.3).
fn app_head(provider: &dyn Provider, node: &Node) -> Result<String> {
    if let Some(name) = node.app.as_deref()
        && provider
            .apps()?
            .iter()
            .filter(|(_, app)| app.name.as_deref() == Some(name))
            .count()
            == 1
    {
        return Ok(format!("application[name={}]", quote(name)));
    }
    if let Some(pid) = node.pid {
        return Ok(format!("application[pid=\"{pid}\"]"));
    }
    Ok("application".to_owned())
}

/// Whether `text` matches exactly one node, and that node is `handle`.
fn addresses_exactly(provider: &dyn Provider, text: &str, handle: &Handle) -> Result<bool> {
    let matches = find(provider, &Selector::parse(text)?)?;
    Ok(matches.len() == 1 && matches[0].handle == *handle)
}

/// The fallback: `application[…] > *:nth(2) > *:nth(1) > …`. `:nth` counts
/// among the siblings a step matches (§3), and `*` matches all of them, so one
/// index per level is enough — no sibling has to be re-read by role.
fn path_selector(
    provider: &dyn Provider,
    head: &str,
    handle: &Handle,
    node: &Node,
) -> Result<String> {
    // From the node up to (but not including) the application.
    let mut chain: Vec<(Handle, Node)> = vec![(handle.clone(), node.clone())];
    let mut current = handle.clone();
    while let Some(parent) = provider.parent(&current)? {
        if parent == Handle::ROOT {
            break;
        }
        // The application names the parents: two may name each other.
        if chain.len() > MAX_DEPTH {
            return Err(Error::unsupported(
                "the element is too deep in its tree for a selector",
            ));
        }
        let parent_node = provider.node(&parent)?;
        chain.push((parent.clone(), parent_node));
        current = parent;
    }
    chain.reverse();

    let mut out = head.to_owned();
    // `chain[0]` is the application, which `head` already names.
    for (level, (child, _)) in chain.iter().enumerate().skip(1) {
        let parent = &chain[level - 1].0;
        let siblings = provider.children(parent)?;
        let nth = siblings
            .iter()
            .position(|(sibling, _)| sibling == child)
            .map(|index| index + 1)
            .ok_or_else(|| Error::stale("the element moved while its path was built"))?;
        out.push_str(&format!(" > *:nth({nth})"));
    }
    Ok(out)
}

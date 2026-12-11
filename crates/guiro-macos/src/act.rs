//! The §4 semantic actions over the Accessibility API (batch 14 task 1):
//! `AXPress`, `AXPick`, `AXShowMenu`, `AXRaise`, `AXScrollToVisible`,
//! `AXCancel`, and settable attributes — `AXValue`, `AXFocused`,
//! `AXSelected`, `AXSelectedRows`, `AXDisclosing`, `AXExpanded`.
//!
//! The call is chosen from a fresh read of the element (§4: re-read,
//! `disabled` without `enabled`) and made on a thread of its own: `AXPress`
//! on a button that opens a modal panel, or `AXShowMenu` on a pop-up, does
//! not return until the panel or the menu closes — the call then times out
//! inside the application's modal loop, which means it was done.

use std::sync::mpsc;
use std::time::Duration;

use hangui_core::{Action, ActionKind, Error, ErrorCode, Node, Result, Role, State, label};
use objc2_application_services::AXError;
use objc2_core_foundation::{CFNumber, CFString};

use crate::ax::{self, Ax, Elem};
use crate::map::{self, Attrs, Value};

/// How long a call may take before it is taken to be inside the modal loop
/// it opened.
const CALL_TIMEOUT: Duration = Duration::from_secs(2);

/// What an action comes down to.
#[derive(Clone)]
pub(crate) enum Call {
    /// `AXUIElementPerformAction`.
    Perform(&'static str),
    /// A boolean attribute set to a value.
    SetBool(&'static str, bool),
    SetText(String),
    SetNumber(f64),
    /// `AXSelectedRows` of the table or outline that holds the row.
    SelectRow(Ax),
    /// The application forward, the window raised and made main, then
    /// `AXFocused` when the element takes it.
    Focus {
        window: Option<Ax>,
        set_focused: bool,
    },
    /// Already where the action would bring it.
    Nothing(&'static str),
}

impl Call {
    /// What `--dry-run` prints.
    pub(crate) fn describe(&self) -> String {
        match self {
            Call::Perform(name) => format!("AXUIElementPerformAction({name})"),
            Call::SetBool(name, on) => format!("set {name} = {on}"),
            Call::SetText(value) => format!("set AXValue = {value:?}"),
            Call::SetNumber(value) => format!("set AXValue = {value}"),
            Call::SelectRow(_) => "set AXSelectedRows of the table = [the row]".to_owned(),
            Call::Focus { set_focused, .. } => format!(
                "AXFrontmost on the application, AXRaise + AXMain on the window{}",
                if *set_focused {
                    ", set AXFocused = true"
                } else {
                    ""
                }
            ),
            Call::Nothing(why) => format!("nothing to do: {why}"),
        }
    }

    fn run(&self, elem: &Elem) -> AXError {
        let target = &elem.ax;
        match self {
            Call::Perform(name) => ax::perform(target, name),
            Call::SetBool(name, on) => ax::set_bool(target, name, *on),
            Call::SetText(value) => ax::set(target, "AXValue", &CFString::from_str(value)),
            Call::SetNumber(value) => ax::set(target, "AXValue", &CFNumber::new_f64(*value)),
            Call::SelectRow(table) => {
                let rows = ax::element_array(std::slice::from_ref(target));
                ax::set(table, "AXSelectedRows", &rows)
            }
            Call::Focus {
                window,
                set_focused,
            } => {
                crate::input::activate(elem.pid, window.as_ref());
                if *set_focused {
                    ax::set_bool(target, "AXFocused", true)
                } else {
                    AXError::Success
                }
            }
            Call::Nothing(_) => AXError::Success,
        }
    }
}

/// Reads the element afresh, refuses a disabled one (§4) and picks the call.
/// `unsupported` when the element has nothing for it: the caller may fall
/// back to input (§4).
pub(crate) fn prepare(elem: &Elem, action: &Action) -> Result<(Node, Call)> {
    action.validate()?;
    let attrs = ax::read(&elem.ax)?;
    let node = map::node(&attrs, Some(elem.app.to_string()), Some(elem.pid));
    if !node.is_enabled() {
        return Err(Error::disabled(&node, &action.kind.to_string()));
    }
    let call = choose(elem, &attrs, &node, action)?;
    Ok((node, call))
}

fn has(attrs: &Attrs, action: &str) -> bool {
    attrs.actions.iter().any(|name| name == action)
}

fn choose(elem: &Elem, attrs: &Attrs, node: &Node, action: &Action) -> Result<Call> {
    let what = label(node.role, node.name.as_deref());
    let missing = |what_for: &str| -> Error {
        Error::unsupported(format!("{what} has no {what_for}")).with_fix(
            "`hangui inspect` lists the actions the element supports; `hangui click` sends \
             a mouse click instead",
        )
    };
    let target = &elem.ax;
    Ok(match action.kind {
        ActionKind::Invoke if has(attrs, "AXPress") => Call::Perform("AXPress"),
        ActionKind::Invoke if has(attrs, "AXPick") => Call::Perform("AXPick"),
        ActionKind::Invoke if has(attrs, "AXConfirm") => Call::Perform("AXConfirm"),
        ActionKind::Invoke => return Err(missing("AXPress action")),
        ActionKind::Focus => {
            let is_window = matches!(node.role, Role::Window | Role::Dialog);
            let set_focused = !is_window && ax::settable(target, "AXFocused");
            if !is_window && !set_focused {
                return Err(missing("settable AXFocused"));
            }
            let window = if is_window {
                Some(target.clone())
            } else {
                ax::element(target, "AXWindow").ok().flatten()
            };
            Call::Focus {
                window,
                set_focused,
            }
        }
        ActionKind::SetValue => {
            let value = action.value.clone().unwrap_or_default();
            if !ax::settable(target, "AXValue") {
                return Err(if attrs.value.is_some() {
                    Error::unsupported(format!("{what} is read-only"))
                } else {
                    missing("settable AXValue")
                });
            }
            match attrs.value {
                Some(Value::Number(_)) => {
                    let number: f64 = value.trim().parse().map_err(|_| {
                        Error::usage(format!("{what} takes a number, not {value:?}"))
                    })?;
                    Call::SetNumber(number)
                }
                _ => Call::SetText(value),
            }
        }
        ActionKind::Toggle if node.has_state(State::Checkable) && has(attrs, "AXPress") => {
            Call::Perform("AXPress")
        }
        ActionKind::Toggle => return Err(missing("check state to toggle")),
        ActionKind::Expand | ActionKind::Collapse => expansion(target, attrs, node, action, &what)?,
        ActionKind::Select => {
            if matches!(node.role, Role::Tab | Role::RadioButton) && has(attrs, "AXPress") {
                Call::Perform("AXPress")
            } else if node.has_state(State::Selected) {
                Call::Nothing("already selected")
            } else if ax::settable(target, "AXSelected") {
                Call::SetBool("AXSelected", true)
            } else if let Some(table) = row_holder(target, node) {
                Call::SelectRow(table)
            } else if has(attrs, "AXPick") {
                Call::Perform("AXPick")
            } else {
                return Err(missing("settable AXSelected or AXSelectedRows"));
            }
        }
        ActionKind::ScrollIntoView if has(attrs, "AXScrollToVisible") => {
            Call::Perform("AXScrollToVisible")
        }
        // The caller's goal — see it — is already met.
        ActionKind::ScrollIntoView if node.is_visible() => Call::Nothing("already on screen"),
        ActionKind::ScrollIntoView => return Err(missing("AXScrollToVisible action")),
        kind => {
            return Err(
                Error::unsupported(format!("`{kind}` is OS input, not a semantic action"))
                    .with_fix("OS input is `hangui click`, `hangui type` and `hangui key`"),
            );
        }
    })
}

/// `expand`/`collapse`: an outline row opens with `AXDisclosing`, others
/// with `AXExpanded`; a pop-up or menu opens with `AXShowMenu` (or the
/// press that opens it) and closes with `AXCancel`.
fn expansion(target: &Ax, attrs: &Attrs, node: &Node, action: &Action, what: &str) -> Result<Call> {
    let wanted = action.kind == ActionKind::Expand;
    if node.has_state(State::Expandable) && node.has_state(State::Expanded) == wanted {
        return Ok(Call::Nothing(if wanted {
            "already expanded"
        } else {
            "already collapsed"
        }));
    }
    if attrs.disclosing.is_some() && ax::settable(target, "AXDisclosing") {
        return Ok(Call::SetBool("AXDisclosing", wanted));
    }
    if attrs.expanded.is_some() && ax::settable(target, "AXExpanded") {
        return Ok(Call::SetBool("AXExpanded", wanted));
    }
    if wanted {
        if has(attrs, "AXShowMenu") {
            return Ok(Call::Perform("AXShowMenu"));
        }
        // A menu bar item or a menu item with a submenu opens on a press.
        if matches!(node.role, Role::MenuItem | Role::ComboBox) && has(attrs, "AXPress") {
            return Ok(Call::Perform("AXPress"));
        }
    } else if has(attrs, "AXCancel") {
        return Ok(Call::Perform("AXCancel"));
    }
    Err(Error::unsupported(format!(
        "{what} cannot be {}",
        if wanted { "expanded" } else { "collapsed" }
    ))
    .with_fix("`hangui inspect` lists the actions the element supports"))
}

/// The table or outline whose `AXSelectedRows` can select this row.
fn row_holder(target: &Ax, node: &Node) -> Option<Ax> {
    if !matches!(node.role, Role::Row | Role::TreeItem | Role::ListItem) {
        return None;
    }
    let parent = ax::element(target, "AXParent").ok().flatten()?;
    ax::settable(&parent, "AXSelectedRows").then_some(parent)
}

/// Makes the call on a thread of its own and waits for it at most
/// [`CALL_TIMEOUT`]; a call still running then is inside the modal loop it
/// opened, so it was done.
pub(crate) fn execute(elem: &Elem, call: &Call) -> Result<()> {
    let (done, answer) = mpsc::sync_channel(1);
    let elem = elem.clone();
    let call = call.clone();
    std::thread::Builder::new()
        .name("hangui-ax-act".to_owned())
        .spawn(move || {
            let _ = done.send(call.run(&elem));
        })
        .map_err(|err| Error::internal(format!("starting the action thread: {err}")))?;
    match answer.recv_timeout(CALL_TIMEOUT) {
        Ok(err) if err == AXError::Success => Ok(()),
        // The messaging timeout ran out inside the modal loop the action
        // opened (a menu, a panel): the action was done.
        Ok(err) if err == AXError::CannotComplete => Ok(()),
        Err(mpsc::RecvTimeoutError::Timeout) => Ok(()),
        Ok(err) => Err(call_error(err)),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err(Error::internal("the action thread ended without an answer"))
        }
    }
}

/// A refused call: what the element cannot do is `unsupported` (the caller
/// may fall back to input), the rest as any AX failure.
fn call_error(err: AXError) -> Error {
    if err == AXError::ActionUnsupported
        || err == AXError::AttributeUnsupported
        || err == AXError::IllegalArgument
        || err == AXError::NotImplemented
        || err == AXError::Failure
    {
        Error::new(
            ErrorCode::Unsupported,
            format!("the application refused the action (AXError {})", err.0),
        )
    } else {
        ax::ax_error("performing the action", err)
    }
}

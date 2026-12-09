//! The §4 semantic actions over UIA patterns (batch 12 task 1): Invoke,
//! Value/RangeValue, Toggle, ExpandCollapse, SelectionItem, ScrollItem and
//! `SetFocus`; `LegacyIAccessible.DoDefaultAction` where an element has no
//! Invoke pattern.
//!
//! The pattern is chosen on the COM thread from a fresh read of the element
//! (§4: re-read, `disabled` without `enabled`) and called on a thread of its
//! own: a Win32 button whose click opens a modal dialog does not return from
//! `Invoke` until the dialog closes, and the COM thread must stay free.

use std::sync::mpsc;
use std::time::Duration;

use hangui_core::{Action, ActionKind, Error, ErrorCode, Node, Result, State, label};
use windows::Win32::Foundation::{E_NOTIMPL, E_INVALIDARG};
use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationLegacyIAccessiblePattern, IUIAutomationRangeValuePattern,
    IUIAutomationScrollItemPattern, IUIAutomationSelectionItemPattern,
    IUIAutomationTogglePattern, IUIAutomationValuePattern, UIA_E_ELEMENTNOTENABLED,
    UIA_E_INVALIDOPERATION, UIA_E_NOTSUPPORTED, UIA_ExpandCollapsePatternId,
    UIA_InvokePatternId, UIA_LegacyIAccessiblePatternId, UIA_PATTERN_ID,
    UIA_RangeValuePatternId, UIA_ScrollItemPatternId, UIA_SelectionItemPatternId,
    UIA_TogglePatternId, UIA_ValuePatternId,
};
use windows::core::{BSTR, Interface};

use crate::com::com_error;
use crate::map::Props;
use crate::uia::Uia;

/// How long a pattern call may take before it is taken to be stuck in the
/// application's modal loop — which means it was done.
const CALL_TIMEOUT: Duration = Duration::from_secs(3);

/// The pattern call an action comes down to.
pub(crate) enum Call {
    Invoke(IUIAutomationInvokePattern),
    DefaultAction(IUIAutomationLegacyIAccessiblePattern, String),
    Focus(IUIAutomationElement),
    Value(IUIAutomationValuePattern, String),
    Range(IUIAutomationRangeValuePattern, f64),
    Toggle(IUIAutomationTogglePattern),
    Expand(IUIAutomationExpandCollapsePattern),
    Collapse(IUIAutomationExpandCollapsePattern),
    Select(IUIAutomationSelectionItemPattern),
    ScrollIntoView(IUIAutomationScrollItemPattern),
    /// Already where the action would bring it (`expand` on an expanded
    /// element, `scroll_into_view` on one that is showing).
    Nothing(&'static str),
}

/// A [`Call`] that may cross to the thread that makes it.
///
/// SAFETY: the pattern objects come from `CUIAutomation8`, which is
/// free-threaded, and the process keeps a multithreaded apartment for the
/// provider's lifetime (`com.rs`), so the calling thread is an implicit
/// member of it.
pub(crate) struct Pending(pub Call);

unsafe impl Send for Pending {}

impl Call {
    /// What `--dry-run` prints.
    pub fn describe(&self) -> String {
        match self {
            Call::Invoke(_) => "InvokePattern.Invoke".to_owned(),
            Call::DefaultAction(_, name) => {
                format!("LegacyIAccessible.DoDefaultAction ({name:?})")
            }
            Call::Focus(_) => "IUIAutomationElement.SetFocus".to_owned(),
            Call::Value(_, value) => format!("ValuePattern.SetValue({value:?})"),
            Call::Range(_, value) => format!("RangeValuePattern.SetValue({value})"),
            Call::Toggle(_) => "TogglePattern.Toggle".to_owned(),
            Call::Expand(_) => "ExpandCollapsePattern.Expand".to_owned(),
            Call::Collapse(_) => "ExpandCollapsePattern.Collapse".to_owned(),
            Call::Select(_) => "SelectionItemPattern.Select".to_owned(),
            Call::ScrollIntoView(_) => "ScrollItemPattern.ScrollIntoView".to_owned(),
            Call::Nothing(why) => format!("nothing to do: {why}"),
        }
    }

    fn run(self) -> windows::core::Result<()> {
        // SAFETY: calls on live pattern objects of a free-threaded client.
        unsafe {
            match self {
                Call::Invoke(pattern) => pattern.Invoke(),
                Call::DefaultAction(pattern, _) => pattern.DoDefaultAction(),
                Call::Focus(element) => element.SetFocus(),
                Call::Value(pattern, value) => pattern.SetValue(&BSTR::from(value)),
                Call::Range(pattern, value) => pattern.SetValue(value),
                Call::Toggle(pattern) => pattern.Toggle(),
                Call::Expand(pattern) => pattern.Expand(),
                Call::Collapse(pattern) => pattern.Collapse(),
                Call::Select(pattern) => pattern.Select(),
                Call::ScrollIntoView(pattern) => pattern.ScrollIntoView(),
                Call::Nothing(_) => Ok(()),
            }
        }
    }
}

/// On the COM thread: re-reads the element, refuses a disabled one (§4) and
/// picks the call. `unsupported` when the element has no pattern for it
/// (the caller may fall back to input, §4).
pub(crate) fn prepare(
    uia: &Uia,
    element: &IUIAutomationElement,
    action: &Action,
) -> Result<(Node, Pending)> {
    action.validate()?;
    let (props, node) = uia.fresh(element)?;
    if let Some(pid) = props.pid {
        uia.check_readable(pid)?;
    }
    if !node.is_enabled() {
        return Err(Error::disabled(&node, &action.kind.to_string()));
    }
    let call = choose(element, &props, &node, action)?;
    Ok((node, Pending(call)))
}

fn pattern<T: Interface>(element: &IUIAutomationElement, id: UIA_PATTERN_ID) -> Result<T> {
    // SAFETY: UIA call on the COM thread with a live object.
    unsafe { element.GetCurrentPatternAs::<T>(id) }
        .map_err(|err| com_error("reading a pattern of the element", &err))
}

fn choose(
    element: &IUIAutomationElement,
    props: &Props,
    node: &Node,
    action: &Action,
) -> Result<Call> {
    let what = label(node.role, node.name.as_deref());
    let missing = |pattern: &str| -> Error {
        Error::unsupported(format!("{what} has no {pattern} pattern")).with_fix(
            "`hangui inspect` lists the actions the element supports; `hangui click` sends \
             a mouse click instead",
        )
    };
    Ok(match action.kind {
        ActionKind::Invoke if props.invoke => {
            Call::Invoke(pattern(element, UIA_InvokePatternId)?)
        }
        ActionKind::Invoke => match props.legacy_default_action.as_deref() {
            Some(name) if !name.trim().is_empty() => Call::DefaultAction(
                pattern(element, UIA_LegacyIAccessiblePatternId)?,
                name.to_owned(),
            ),
            _ => return Err(missing("Invoke (or MSAA default action)")),
        },
        ActionKind::Focus => Call::Focus(element.clone()),
        ActionKind::SetValue => {
            let value = action.value.clone().unwrap_or_default();
            if props.value && !props.value_read_only {
                Call::Value(pattern(element, UIA_ValuePatternId)?, value)
            } else if props.range_value && !props.range_read_only {
                let number: f64 = value.trim().parse().map_err(|_| {
                    Error::usage(format!("{what} takes a number, not {value:?}"))
                })?;
                Call::Range(pattern(element, UIA_RangeValuePatternId)?, number)
            } else if props.value || props.range_value {
                return Err(Error::unsupported(format!("{what} is read-only")));
            } else {
                return Err(missing("Value or RangeValue"));
            }
        }
        ActionKind::Toggle if props.toggle => {
            Call::Toggle(pattern(element, UIA_TogglePatternId)?)
        }
        ActionKind::Toggle => return Err(missing("Toggle")),
        ActionKind::Expand | ActionKind::Collapse => {
            if !props.expand_collapse {
                return Err(missing("ExpandCollapse"));
            }
            let wanted = action.kind == ActionKind::Expand;
            if node.has_state(State::Expanded) == wanted {
                Call::Nothing(if wanted {
                    "already expanded"
                } else {
                    "already collapsed"
                })
            } else {
                let pattern = pattern(element, UIA_ExpandCollapsePatternId)?;
                if wanted {
                    Call::Expand(pattern)
                } else {
                    Call::Collapse(pattern)
                }
            }
        }
        ActionKind::Select if props.selection_item => {
            Call::Select(pattern(element, UIA_SelectionItemPatternId)?)
        }
        ActionKind::Select => return Err(missing("SelectionItem")),
        ActionKind::ScrollIntoView if props.scroll_item => {
            Call::ScrollIntoView(pattern(element, UIA_ScrollItemPatternId)?)
        }
        // The caller's goal — see it — is already met.
        ActionKind::ScrollIntoView if node.is_visible() => Call::Nothing("already on screen"),
        ActionKind::ScrollIntoView => return Err(missing("ScrollItem")),
        kind => {
            return Err(
                Error::unsupported(format!("`{kind}` is OS input, not a semantic action"))
                    .with_fix("OS input is `hangui click`, `hangui type` and `hangui key`"),
            );
        }
    })
}

/// Makes the call on a thread of its own and waits for it at most
/// [`CALL_TIMEOUT`]; a call still running then is inside the modal loop it
/// opened, so it was done.
pub(crate) fn execute(pending: Pending) -> Result<()> {
    let (done, answer) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("hangui-uia-act".to_owned())
        .spawn(move || {
            let pending = pending;
            let _ = done.send(pending.0.run());
        })
        .map_err(|err| Error::internal(format!("starting the action thread: {err}")))?;
    match answer.recv_timeout(CALL_TIMEOUT) {
        Ok(Ok(())) | Err(mpsc::RecvTimeoutError::Timeout) => Ok(()),
        Ok(Err(err)) => Err(call_error(&err)),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err(Error::internal("the action thread ended without an answer"))
        }
    }
}

/// A refused pattern call: the element said no (it cannot do that now) is
/// `unsupported`, a disabled one `disabled`, the rest as any UIA failure.
fn call_error(err: &windows::core::Error) -> Error {
    // HRESULT bit patterns, compared as unsigned.
    #[allow(clippy::cast_sign_loss)]
    let raw = err.code().0 as u32;
    let message = format!(
        "the application refused the action: {} (0x{raw:08X})",
        err.message().trim()
    );
    if raw == UIA_E_ELEMENTNOTENABLED {
        Error::new(ErrorCode::Disabled, message)
    } else if raw == UIA_E_NOTSUPPORTED
        || raw == UIA_E_INVALIDOPERATION
        || err.code() == E_NOTIMPL
        || err.code() == E_INVALIDARG
    {
        Error::unsupported(message)
    } else {
        com_error("performing the action", err)
    }
}

/// Batch 04 task 2 (as on Linux): an action whose visible effect did not
/// happen is an error, not an "ok". `None` when `after` shows the effect.
pub(crate) fn unmet(action: &Action, before: &Node, after: &Node) -> Option<Error> {
    let what = label(after.role, after.name.as_deref());
    match action.kind {
        ActionKind::Toggle
            if before.has_state(State::Checked) == after.has_state(State::Checked)
                && before.has_state(State::Mixed) == after.has_state(State::Mixed) =>
        {
            Some(
                Error::internal(format!("`toggle` did not change `checked` on {what}")).with_fix(
                    "the element reports the same state as before; `hangui inspect` shows its \
                     states and actions",
                ),
            )
        }
        ActionKind::Expand | ActionKind::Collapse
            if after.has_state(State::Expanded) != (action.kind == ActionKind::Expand) =>
        {
            Some(Error::internal(format!(
                "`{}` did not change `expanded` on {what}",
                action.kind
            )))
        }
        ActionKind::SetValue => {
            let expected = action.value.as_deref().unwrap_or_default();
            let got = after.value.as_deref().unwrap_or_default();
            (!same_value(got, expected)).then(|| {
                Error::internal(format!(
                    "`set_value` left {what} at {got:?}, not {expected:?}"
                ))
            })
        }
        _ => None,
    }
}

/// A number comes back formatted by the application (`2` vs `2.0`), and a
/// multi-line edit control reports `\r\n` for `\n`.
pub(crate) fn same_value(got: &str, expected: &str) -> bool {
    if got == expected || got.replace("\r\n", "\n") == expected.replace("\r\n", "\n") {
        return true;
    }
    match (got.trim().parse::<f64>(), expected.trim().parse::<f64>()) {
        (Ok(got), Ok(expected)) => (got - expected).abs() < 1e-9,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_compare_as_the_application_prints_them() {
        assert!(same_value("2", "2.0"));
        assert!(same_value("a\r\nb", "a\nb"));
        assert!(!same_value("ab", "a"));
    }
}

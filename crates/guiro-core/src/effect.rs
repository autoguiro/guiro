//! Whether a semantic action had its visible effect (batch 04 task 2): an
//! action the element accepted but whose result does not show is an error,
//! not an "ok". Shared by the Windows and macOS providers (batches 12, 14).

use crate::action::{Action, ActionKind};
use crate::error::Error;
use crate::node::{Node, State};
use crate::render::label;

/// `None` when `after` shows the effect of `action` on the element that was
/// `before`; otherwise the error to report.
#[must_use]
pub fn unmet_effect(action: &Action, before: &Node, after: &Node) -> Option<Error> {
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
/// multi-line edit control reports `\r\n` (Windows) or `\r` for `\n`.
#[must_use]
pub fn same_value(got: &str, expected: &str) -> bool {
    let lines = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
    if got == expected || lines(got) == lines(expected) {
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
        assert!(same_value("a\rb", "a\nb"));
        assert!(!same_value("ab", "a"));
    }
}

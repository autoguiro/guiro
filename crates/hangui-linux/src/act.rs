//! The §4 semantic actions over AT-SPI (batch 04). Everything here is
//! `via: semantic` — OS input arrives with batch 06.

use atspi::proxy::accessible::ObjectRefExt;
use atspi::proxy::action::ActionProxy;
use atspi::proxy::component::ComponentProxy;
use atspi::proxy::editable_text::EditableTextProxy;
use atspi::proxy::selection::SelectionProxy;
use atspi::proxy::value::ValueProxy;
use atspi::{Interface, ScrollType};
use hangui_core::{Action, ActionKind, ActionOutcome, Error, Node, Result, State, Via, label};

use crate::bus::{Bus, zbus_error};
use crate::map;
use crate::node::{self, Obj, proxy};

/// Performs one semantic action.
///
/// §4: the element is re-read first — a node without `enabled` is an error
/// (D9), never a silent "ok" — and read again afterwards, so the caller sees
/// the state the action left behind.
pub(crate) async fn perform(bus: &Bus, obj: &Obj, action: &Action) -> Result<ActionOutcome> {
    action.validate()?;
    let conn = bus.connection().connection();
    let before = node::read(conn, obj, bus.session()).await?;
    if !before.is_enabled() {
        return Err(Error::disabled(&before, &action.kind.to_string()));
    }

    match action.kind {
        ActionKind::Invoke => activate(conn, obj, None).await?,
        ActionKind::Toggle => activate(conn, obj, None).await?,
        ActionKind::Expand | ActionKind::Collapse => {
            // Idempotent: GTK's expander offers only `Activate`, which would
            // toggle an element that is already in the wanted state back.
            let wanted = action.kind == ActionKind::Expand;
            if before.has_state(State::Expanded) != wanted {
                let names: &[&str] = if wanted {
                    &EXPAND_NAMES
                } else {
                    &COLLAPSE_NAMES
                };
                activate(conn, obj, Some(names)).await?;
            }
        }
        ActionKind::Focus => focus(conn, obj).await?,
        ActionKind::SetValue => set_value(conn, obj, action.value.as_deref()).await?,
        ActionKind::Select => select(conn, obj).await?,
        ActionKind::ScrollIntoView => scroll_into_view(conn, obj, &before).await?,
        kind => {
            return Err(
                Error::unsupported(format!("`{kind}` is OS input, not a semantic action"))
                    .with_fix(
                        "batch 06 adds X11 and portal input; until then use the semantic actions",
                    ),
            );
        }
    }

    let target = node::read(conn, obj, bus.session()).await?;
    verify(action, &before, &target)?;
    Ok(ActionOutcome {
        ok: true,
        action: action.kind,
        via: Via::Semantic,
        target,
    })
}

/// Names that expand or collapse an element, in the order they are tried:
/// an explicit `expand`/`collapse` first, then whatever activates the element
/// — GTK3 answers `Activate` on an expander, GTK4 and Qt answer `click` or
/// `press`. Case does not matter (batch 02).
const EXPAND_NAMES: [&str; 5] = ["expand", "open", "activate", "click", "press"];
const COLLAPSE_NAMES: [&str; 5] = ["collapse", "close", "activate", "click", "press"];

/// `Action.DoAction` on the native action that means what the caller asked
/// for. `preferred` overrides the §4 order (`click`, `press`, `activate`,
/// `jump` — batch 02 fixed it in `map::INVOKE_NAMES`).
async fn activate(
    conn: &atspi::zbus::Connection,
    obj: &Obj,
    preferred: Option<&[&str]>,
) -> Result<()> {
    let action =
        proxy!(ActionProxy, conn, obj).map_err(|err| zbus_error("the action interface", err))?;
    let actions = action
        .get_actions()
        .await
        .map_err(|err| zbus_error("the actions of the element", err))?;
    let names: Vec<String> = actions.into_iter().map(|item| item.name).collect();
    let index = match preferred {
        Some(wanted) => wanted.iter().find_map(|name| {
            names
                .iter()
                .position(|have| have.eq_ignore_ascii_case(name))
                .map(|index| i32::try_from(index).unwrap_or(i32::MAX))
        }),
        None => map::invoke_index(&names),
    };
    let Some(index) = index else {
        return Err(no_action(obj, &names));
    };
    let done = action
        .do_action(index)
        .await
        .map_err(|err| zbus_error("performing the action", err))?;
    if !done {
        return Err(Error::internal(format!(
            "the application refused DoAction({index}) {:?}",
            names.get(usize::try_from(index).unwrap_or(0))
        )));
    }
    Ok(())
}

fn no_action(obj: &Obj, names: &[String]) -> Error {
    let available = if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    };
    let _ = obj;
    Error::unsupported("the element has no action that does this").with_fix(format!(
        "native actions of the element: {available}; `hangui inspect` shows what it supports"
    ))
}

/// `Component.GrabFocus`. GTK4 answers an error here (batch 00) — that is
/// `unsupported`, not a silent success (D9).
async fn focus(conn: &atspi::zbus::Connection, obj: &Obj) -> Result<()> {
    let component = proxy!(ComponentProxy, conn, obj)
        .map_err(|err| zbus_error("the component interface", err))?;
    match component.grab_focus().await {
        Ok(true) => Ok(()),
        Ok(false) => Err(Error::unsupported(
            "the application refused to move the focus to this element",
        )),
        Err(err) => Err(
            Error::unsupported(format!("GrabFocus is not available: {err}")).with_fix(
                "GTK4 returns an error for Component.GrabFocus (batch 00): activate the element \
                 with `hangui do invoke` instead",
            ),
        ),
    }
}

/// `EditableText.SetTextContents` for text, `Value.SetCurrentValue` for
/// numbers (batch 04 task 1). Which one applies is decided by trying the text
/// interface first: a slider does not implement it and says so.
async fn set_value(conn: &atspi::zbus::Connection, obj: &Obj, value: Option<&str>) -> Result<()> {
    let value = value.ok_or_else(|| Error::usage("`set_value` needs `--value`"))?;
    if let Ok(text) = proxy!(EditableTextProxy, conn, obj) {
        match text.set_text_contents(value).await {
            Ok(true) => return Ok(()),
            Ok(false) => {
                return Err(Error::internal(
                    "the application refused SetTextContents".to_owned(),
                ));
            }
            Err(_) => {} // no EditableText: try Value below
        }
    }
    let number: f64 = value.parse().map_err(|_| {
        Error::unsupported(format!(
            "`{value}` is not a number and the element takes no text"
        ))
        .with_fix("Value.SetCurrentValue needs a number; text needs the EditableText interface")
    })?;
    let value_proxy =
        proxy!(ValueProxy, conn, obj).map_err(|err| zbus_error("the value interface", err))?;
    value_proxy
        .set_current_value(number)
        .await
        .map_err(|err| zbus_error("setting the value", err))
}

/// `Selection.SelectChild` lives on the parent, so the child is addressed by
/// its index there (batch 04 task 1).
async fn select(conn: &atspi::zbus::Connection, obj: &Obj) -> Result<()> {
    let accessible = obj
        .object
        .as_accessible_proxy(conn)
        .await
        .map_err(|err| zbus_error("the element", crate::provider::into_zbus(err)))?;
    let index = accessible
        .get_index_in_parent()
        .await
        .map_err(|err| zbus_error("the index of the element", err))?;
    let parent = accessible
        .parent()
        .await
        .map_err(|err| zbus_error("the parent of the element", err))?;
    if parent.is_null() || index < 0 {
        return Err(Error::unsupported(
            "the element has no parent that could select it",
        ));
    }
    let Some(parent) = Obj::new(parent, obj.app.clone()) else {
        return Err(Error::unsupported(
            "the parent of the element is not addressable",
        ));
    };
    let selection = proxy!(SelectionProxy, conn, &parent)
        .map_err(|err| zbus_error("the selection interface of the parent", err))?;
    let done = selection
        .select_child(index)
        .await
        .map_err(|err| zbus_error("selecting the element", err))?;
    if done {
        return Ok(());
    }
    Err(Error::unsupported(
        "the parent refused SelectChild: it does not select this element",
    ))
}

/// `Component.ScrollTo`. A toolkit answers `false` when there is nothing to
/// scroll — an element that is already showing is then a success, not an
/// error, because the caller's goal (see it) is already met.
async fn scroll_into_view(conn: &atspi::zbus::Connection, obj: &Obj, before: &Node) -> Result<()> {
    let component = proxy!(ComponentProxy, conn, obj)
        .map_err(|err| zbus_error("the component interface", err))?;
    let done = component
        .scroll_to(ScrollType::Anywhere)
        .await
        .map_err(|err| zbus_error("scrolling to the element", err))?;
    if done || before.is_visible() {
        return Ok(());
    }
    Err(Error::unsupported(
        "the application refused to scroll the element into view",
    ))
}

/// Batch 04 task 2: an action whose visible effect did not happen is an
/// error, not an "ok" — the PoC of batch 00 clicked a disabled menu and was
/// told it succeeded.
fn verify(action: &Action, before: &Node, after: &Node) -> Result<()> {
    let what = label(after.role, after.name.as_deref());
    match action.kind {
        ActionKind::Toggle => {
            if before.has_state(State::Checked) == after.has_state(State::Checked) {
                return Err(Error::internal(format!(
                    "`toggle` did not change `checked` on {what}"
                ))
                .with_fix(
                    "the element reports the same state as before; it may not be a checkable \
                     element — `hangui inspect` shows its states and actions",
                ));
            }
        }
        ActionKind::Expand | ActionKind::Collapse => {
            let wanted = action.kind == ActionKind::Expand;
            if after.has_state(State::Expanded) != wanted {
                return Err(Error::internal(format!(
                    "`{}` did not change `expanded` on {what}",
                    action.kind
                )));
            }
        }
        ActionKind::SetValue => {
            let expected = action.value.as_deref().unwrap_or_default();
            let got = after.value.as_deref().unwrap_or_default();
            // A number comes back formatted by the toolkit (`2` vs `2.0`).
            let same = got == expected
                || match (got.parse::<f64>(), expected.parse::<f64>()) {
                    (Ok(got), Ok(expected)) => (got - expected).abs() < f64::EPSILON,
                    _ => false,
                };
            if !same {
                return Err(Error::internal(format!(
                    "`set_value` left {what} at {got:?}, not {expected:?}"
                )));
            }
        }
        _ => {}
    }
    Ok(())
}

/// What `perform` would do, for `--dry-run` (§5, batch 04 task 3).
pub(crate) async fn plan(bus: &Bus, obj: &Obj, action: &Action) -> Result<String> {
    action.validate()?;
    let conn = bus.connection().connection();
    let accessible = obj
        .object
        .as_accessible_proxy(conn)
        .await
        .map_err(|err| zbus_error("the element", crate::provider::into_zbus(err)))?;
    let interfaces = accessible.get_interfaces().await.unwrap_or_default();
    Ok(match action.kind {
        ActionKind::Invoke | ActionKind::Toggle => planned_action(conn, obj, None).await?,
        ActionKind::Expand => planned_action(conn, obj, Some(&EXPAND_NAMES)).await?,
        ActionKind::Collapse => planned_action(conn, obj, Some(&COLLAPSE_NAMES)).await?,
        ActionKind::Focus => "Component.GrabFocus".to_owned(),
        ActionKind::SetValue => {
            let value = action.value.as_deref().unwrap_or("");
            if interfaces.contains(Interface::EditableText) {
                format!("EditableText.SetTextContents({value:?})")
            } else if interfaces.contains(Interface::Value) {
                format!("Value.SetCurrentValue({value})")
            } else {
                return Err(Error::unsupported(
                    "the element takes neither text nor a number",
                ));
            }
        }
        ActionKind::Select => {
            let index = accessible.get_index_in_parent().await.unwrap_or(-1);
            format!("Selection.SelectChild({index}) on the parent")
        }
        ActionKind::ScrollIntoView => "Component.ScrollTo(anywhere)".to_owned(),
        kind => {
            return Err(Error::unsupported(format!(
                "`{kind}` is OS input and arrives with batch 06"
            )));
        }
    })
}

async fn planned_action(
    conn: &atspi::zbus::Connection,
    obj: &Obj,
    preferred: Option<&[&str]>,
) -> Result<String> {
    let action =
        proxy!(ActionProxy, conn, obj).map_err(|err| zbus_error("the action interface", err))?;
    let actions = action
        .get_actions()
        .await
        .map_err(|err| zbus_error("the actions of the element", err))?;
    let names: Vec<String> = actions.into_iter().map(|item| item.name).collect();
    let index = match preferred {
        Some(wanted) => wanted.iter().find_map(|name| {
            names
                .iter()
                .position(|have| have.eq_ignore_ascii_case(name))
                .map(|index| i32::try_from(index).unwrap_or(i32::MAX))
        }),
        None => map::invoke_index(&names),
    };
    let Some(index) = index else {
        return Err(no_action(obj, &names));
    };
    Ok(format!(
        "Action.DoAction({index}) {:?}",
        names.get(usize::try_from(index).unwrap_or(0))
    ))
}

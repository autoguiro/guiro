//! Waiting for a selector (§5 `wait`, §7 `wait_for`, §10.4): shared by the
//! CLI, the MCP server and the HTTP API so they give up for the same reasons.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::error::{Error, ErrorCode, Result};
use crate::node::{Node, State};
use crate::provider::{EventKind, Handle, Provider};
use crate::render::label;
use crate::selector::{Match, Selector, exactly_one, find, find_in};

/// What `wait_for` waits for.
#[derive(Debug, Clone)]
pub struct WaitOptions {
    /// Wait until nothing matches instead of exactly one match.
    pub gone: bool,
    /// The one match must also have this state.
    pub state: Option<State>,
    pub timeout: Duration,
}

/// Events make it answer as soon as the tree changes; polling every 250 ms is
/// the safety net for toolkits that do not report everything (batch 04 task 4).
///
/// Returns the node once it is there (and in `state`), or `None` once it is
/// gone. A `timeout` carries the last reason it did not succeed as `cause`
/// (§6).
pub fn wait_for(
    provider: &dyn Provider,
    selector: &Selector,
    options: &WaitOptions,
) -> Result<Option<(Handle, Node)>> {
    // A provider without events still works: the poll below carries it.
    let _ = provider.subscribe(&[
        EventKind::Focus,
        EventKind::Name,
        EventKind::State,
        EventKind::Children,
    ]);

    let poll = Duration::from_millis(250);
    let deadline = Instant::now() + options.timeout;
    let mut scope = Scope::Desktop;
    loop {
        let cause = match wait_once(provider, selector, options, &mut scope) {
            Ok(found) => return Ok(found),
            Err(err) if !worth_waiting(&err) => return Err(err),
            Err(err) => err,
        };
        if Instant::now() >= deadline {
            let mut err = Error::new(
                ErrorCode::Timeout,
                format!(
                    "`{}` was not reached in {} ms",
                    selector.input,
                    options.timeout.as_millis()
                ),
            )
            .with_cause(cause);
            if !selector.head.targets_apps() {
                err = err.with_fix(
                    "start the selector with `application[name=\"…\"]`: until the element \
                     appears, every check reads the tree of every application",
                );
            }
            return Err(err);
        }
        let slice = deadline.saturating_duration_since(Instant::now()).min(poll);
        let started = Instant::now();
        // A provider without events (the fixture, one that cannot subscribe)
        // answers at once: sleep the rest of the slice instead of spinning.
        if !matches!(provider.next_event(slice), Ok(Some(_))) {
            std::thread::sleep(slice.saturating_sub(started.elapsed()));
        }
    }
}

fn wait_once(
    provider: &dyn Provider,
    selector: &Selector,
    options: &WaitOptions,
    scope: &mut Scope,
) -> Result<Option<(Handle, Node)>> {
    let matches = scope.find(provider, selector)?;
    if options.gone {
        return if matches.is_empty() {
            Ok(None)
        } else {
            Err(Error::not_found(format!(
                "{} node(s) still match",
                matches.len()
            )))
        };
    }
    let matched = exactly_one(selector, matches)?;
    let node = provider.node(&matched.handle)?;
    if let Some(state) = options.state
        && !node.has_state(state)
    {
        return Err(Error::not_found(format!(
            "{} is not `{state}`",
            label(node.role, node.name.as_deref())
        )));
    }
    Ok(Some((matched.handle, node)))
}

/// Errors a wait keeps waiting through: the element is not there yet (or not
/// in the state yet), or it went away while it was being read. Anything else
/// — an ambiguous selector, a bus that cannot be reached, a toolkit that
/// cannot answer — does not get better with time, so the wait ends at once
/// with that error's own §6 code instead of a `timeout` five seconds later.
#[must_use]
pub fn worth_waiting(err: &Error) -> bool {
    matches!(err.code, ErrorCode::NotFound | ErrorCode::Stale)
}

/// Where a wait looks. A selector whose head does not name an application
/// searches every application's tree, which on a desktop takes seconds; once
/// it has matched, the next checks read only the applications it matched in.
/// An empty answer there is confirmed over the whole desktop, since the
/// element may have moved or its application restarted under a new pid.
enum Scope {
    Desktop,
    Apps(HashSet<u32>),
}

impl Scope {
    fn find(&mut self, provider: &dyn Provider, selector: &Selector) -> Result<Vec<Match>> {
        if let Scope::Apps(pids) = self {
            let pids = pids.clone();
            let found = find_in(provider, selector, &|app| {
                app.pid.is_some_and(|pid| pids.contains(&pid))
            })?;
            if !found.is_empty() {
                return Ok(found);
            }
            *self = Scope::Desktop;
        }
        let found = find(provider, selector)?;
        // Scoping needs a pid on every match; a provider without pids keeps
        // searching everything.
        let pids: Option<HashSet<u32>> = found.iter().map(|matched| matched.node.pid).collect();
        if let Some(pids) = pids
            && !pids.is_empty()
            && !selector.head.targets_apps()
        {
            *self = Scope::Apps(pids);
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::FixtureProvider;

    fn sample() -> FixtureProvider {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sample-app.json");
        FixtureProvider::from_file(&path).unwrap()
    }

    #[test]
    fn only_absence_is_worth_waiting_for() {
        assert!(worth_waiting(&Error::not_found("x")));
        assert!(worth_waiting(&Error::stale("x")));
        assert!(!worth_waiting(&Error::ambiguous("x", Vec::new())));
        assert!(!worth_waiting(&Error::unsupported("x")));
        assert!(!worth_waiting(&Error::internal("x")));
        assert!(!worth_waiting(&Error::new(
            ErrorCode::PermissionDenied,
            "x"
        )));
    }

    #[test]
    fn wait_narrows_to_the_application_it_matched_in() {
        let provider = sample();
        let selector = Selector::parse(r#"button[name="Scan"]"#).unwrap();
        let mut scope = Scope::Desktop;
        assert_eq!(scope.find(&provider, &selector).unwrap().len(), 1);
        assert!(matches!(&scope, Scope::Apps(pids) if pids.contains(&4242)));

        // A stale pid finds nothing in scope and falls back to the desktop.
        let mut scope = Scope::Apps(HashSet::from([1]));
        assert_eq!(scope.find(&provider, &selector).unwrap().len(), 1);
        assert!(matches!(&scope, Scope::Apps(pids) if pids.contains(&4242)));

        // A head that names the application is never narrowed further.
        let app =
            Selector::parse(r#"application[name="sample-app"] >> button[name="Scan"]"#).unwrap();
        let mut scope = Scope::Desktop;
        assert_eq!(scope.find(&provider, &app).unwrap().len(), 1);
        assert!(matches!(scope, Scope::Desktop));
    }

    #[test]
    fn a_wait_that_cannot_succeed_says_why() {
        let provider = sample();
        let options = WaitOptions {
            gone: false,
            state: None,
            timeout: Duration::from_millis(0),
        };
        let missing = Selector::parse(r#"button[name="Nope"]"#).unwrap();
        let err = wait_for(&provider, &missing, &options).unwrap_err();
        assert_eq!(err.code, ErrorCode::Timeout);
        assert_eq!(err.cause.unwrap().code, ErrorCode::NotFound);

        let present = Selector::parse(r#"button[name="Scan"]"#).unwrap();
        let (_, node) = wait_for(&provider, &present, &options).unwrap().unwrap();
        assert_eq!(node.name.as_deref(), Some("Scan"));

        let gone = WaitOptions {
            gone: true,
            ..options
        };
        assert!(wait_for(&provider, &missing, &gone).unwrap().is_none());
    }
}

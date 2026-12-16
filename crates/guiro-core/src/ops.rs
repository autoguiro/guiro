//! Operations shared by the MCP server (§7) and the HTTP API (§10), batch 16
//! task 1: the platform seam (`Host`), how a request names its target, and
//! the auto-wait of §10.4. Synchronous, like the providers (D6): the servers
//! call them through `spawn_blocking`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::action::ActionKind;
use crate::error::{Error, ErrorCode, Result};
use crate::node::{Node, Source, State};
use crate::provider::{Check, Handle, Provider};
use crate::render::label;
use crate::selector::{Match, Selector, exactly_one, find, find_in, selector_candidates};

/// What a server needs from the binary it runs in: the platform provider,
/// `launch`, `close` and `doctor` stay in `apps/guiro`, where the `cfg`s are.
pub trait Host: Send + Sync + 'static {
    /// The provider. Opened at the first request that needs a tree, so a
    /// server answers even where there is none.
    fn open(&self) -> Result<Box<dyn Provider>>;
    /// The provider for a snapshot of one `source` (batch 07): an
    /// application that has several sources shows that one. Its handles must
    /// route like those of `open` (the same ladder): actions on its refs go
    /// through `open`'s provider.
    fn open_for(&self, source: Source) -> Result<Box<dyn Provider>> {
        let _ = source;
        self.open()
    }
    /// §5 `launch`: start a program, with a probe when the request asks.
    fn launch(&self, request: &LaunchRequest) -> Result<Launched>;
    /// §5 `doctor [app]`.
    fn doctor(&self, app: Option<&str>) -> Vec<Check>;
    /// §10.3 `close`: ask the process to quit, kill it after `timeout`.
    /// `Ok(true)` when it had to be killed.
    fn close(&self, pid: u32, timeout: Duration) -> Result<bool> {
        let _ = (pid, timeout);
        Err(Error::unsupported(format!(
            "closing applications is not implemented for {}",
            std::env::consts::OS
        )))
    }
    /// Whether the process still runs (a launched application that exited
    /// before its window appeared, `--exit-with`).
    fn alive(&self, pid: u32) -> bool {
        let _ = pid;
        true
    }
}

/// `launch` as the MCP tool and `POST /v1/launch` ask for it.
#[derive(Debug, Clone)]
pub struct LaunchRequest {
    /// Program and its arguments.
    pub command: Vec<String>,
    /// `auto`, `qt5`, `qt6` or `none` (§5).
    pub probe: String,
    /// Added to the environment the program inherits.
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    /// How long to wait for the probe (and, over HTTP, for the window).
    pub timeout: Duration,
    /// Start with a DevTools port for the CDP rung (§5 `--cdp`, batch 10).
    pub cdp: bool,
}

impl LaunchRequest {
    #[must_use]
    pub fn new(command: Vec<String>) -> Self {
        Self {
            command,
            probe: "auto".to_owned(),
            env: Vec::new(),
            cwd: None,
            timeout: Duration::from_millis(10_000),
            cdp: false,
        }
    }
}

/// What `launch` reports.
#[derive(Debug, Clone)]
pub struct Launched {
    /// The process that answered (a launcher may fork).
    pub pid: u32,
    /// The application as `tree` will show it, when a probe answered.
    pub app: Option<Node>,
    /// Where the application's stdout and stderr go.
    pub log: Option<String>,
    /// Why there is no probe, when `auto` decided to start without one.
    pub note: Option<String>,
}

// ---- parsing request fields ---------------------------------------------------

/// An action name of §4, with the list in `fix`.
pub fn parse_action(text: &str) -> Result<ActionKind> {
    text.parse().map_err(|why| {
        Error::usage(format!("unknown action {text:?}: {why}")).with_fix(
            "one of: invoke, focus, set_value, toggle, expand, collapse, select, \
             scroll_into_view, click, type, key",
        )
    })
}

/// A source of the ladder (`tree --source`).
pub fn parse_source(text: &str) -> Result<Source> {
    text.parse().map_err(|_| {
        Error::usage(format!("unknown source {text:?}"))
            .with_fix("one of: a11y, probe, cdp, vision")
    })
}

/// A state of §1 (`wait --state`).
pub fn parse_state(text: &str) -> Result<State> {
    text.parse()
        .map_err(|err| Error::usage(format!("unknown state {text:?}: {err}")))
}

/// `app` names an application by name or by pid.
#[must_use]
pub fn is_app(node: &Node, app: &str) -> bool {
    node.name.as_deref() == Some(app) || node.pid.is_some_and(|pid| pid.to_string() == app)
}

// ---- targets -------------------------------------------------------------------

/// The nodes a tree starts from: every application, one, or what a selector
/// matches (in one application, if `app` is given too).
pub fn roots(
    provider: &dyn Provider,
    app: Option<&str>,
    selector: Option<&str>,
) -> Result<Vec<(Handle, Node)>> {
    let roots: Vec<(Handle, Node)> = match (app, selector) {
        (None, None) => provider.apps()?,
        (Some(app), None) => provider
            .apps()?
            .into_iter()
            .filter(|(_, node)| is_app(node, app))
            .collect(),
        (app, Some(text)) => {
            let parsed = Selector::parse(text)?;
            let found = match app {
                Some(app) => find_in(provider, &parsed, &|node| is_app(node, app))?,
                None => find(provider, &parsed)?,
            };
            found
                .into_iter()
                .map(|matched| (matched.handle, matched.node))
                .collect()
        }
    };
    if roots.is_empty() {
        return Err(match (app, selector) {
            (_, Some(text)) => Error::not_found(format!("nothing matches {text:?}")),
            (Some(app), None) => Error::not_found(format!("no application {app:?}"))
                .with_fix("`list_apps` (MCP) or `GET /v1/apps` shows the running applications"),
            (None, None) => {
                Error::not_found("no applications are running").with_fix("start one with `launch`")
            }
        });
    }
    Ok(roots)
}

/// Every match of `selector`; nothing is `not_found` (§5 `find`).
pub fn find_some(provider: &dyn Provider, selector: &Selector) -> Result<Vec<Match>> {
    let matches = find(provider, selector)?;
    if matches.is_empty() {
        return Err(Error::not_found(format!(
            "nothing matches {:?}",
            selector.input
        )));
    }
    Ok(matches)
}

/// The one element `selector` matches, read again (§4: before an action the
/// node is re-read). With `actionable`, it must also be visible and enabled
/// (§10.4 `act`).
pub fn one(
    provider: &dyn Provider,
    selector: &Selector,
    actionable: bool,
    action: &str,
) -> Result<(Handle, Node)> {
    let matched = exactly_one(selector, find(provider, selector)?)?;
    let node = provider.node(&matched.handle)?;
    if actionable {
        if !node.is_visible() {
            return Err(Error::not_found(format!(
                "{} is not visible",
                label(node.role, node.name.as_deref())
            )));
        }
        if !node.is_enabled() {
            return Err(Error::disabled(&node, action));
        }
    }
    Ok((matched.handle, node))
}

/// The longest wait a client may ask for: a server answers one request at a
/// time, so an endless one would lock everybody else out.
pub const MAX_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// `timeout_ms` of a request, `default` without one.
///
/// # Errors
/// `usage` above [`MAX_TIMEOUT`].
pub fn timeout(ms: Option<u64>, default: u64) -> Result<Duration> {
    let timeout = Duration::from_millis(ms.unwrap_or(default));
    if timeout > MAX_TIMEOUT {
        return Err(
            Error::usage(format!("a wait of {} ms is too long", timeout.as_millis()))
                .with_fix(format!("at most {} ms", MAX_TIMEOUT.as_millis())),
        );
    }
    Ok(timeout)
}

// ---- auto-wait (§10.4) ---------------------------------------------------------

/// How often an auto-wait reads the tree again (§10.4).
pub const AUTO_WAIT_POLL: Duration = Duration::from_millis(100);

/// Errors an auto-wait keeps trying through (§10.4): the element is not there
/// yet, went away while it was read, matches more than once (a list still
/// filling), or is not enabled yet. Anything else ends the wait at once.
#[must_use]
pub fn retry_worthy(err: &Error) -> bool {
    matches!(
        err.code,
        ErrorCode::NotFound | ErrorCode::Stale | ErrorCode::Ambiguous | ErrorCode::Disabled
    )
}

/// §10.4: runs `attempt` every [`AUTO_WAIT_POLL`] until it succeeds or
/// `timeout` passes. `timeout` zero is one attempt whose error comes back as
/// it is; after a longer wait the error is `timeout` with the last reason as
/// `cause`.
pub fn auto_wait<T>(
    what: &str,
    timeout: Duration,
    mut attempt: impl FnMut() -> Result<T>,
) -> Result<T> {
    let deadline = Instant::now() + timeout;
    loop {
        let cause = match attempt() {
            Ok(value) => return Ok(value),
            Err(err) if timeout.is_zero() || !retry_worthy(&err) => return Err(err),
            Err(err) => err,
        };
        let now = Instant::now();
        if now >= deadline {
            return Err(Error::new(
                ErrorCode::Timeout,
                format!("{what} was not reached in {} ms", timeout.as_millis()),
            )
            .with_cause(cause));
        }
        std::thread::sleep(deadline.saturating_duration_since(now).min(AUTO_WAIT_POLL));
    }
}

// ---- selectors for tests (§10.3 `selector`, §7 `selector_for`) ------------------

/// The selector a test should use for an element, and the other ones that
/// also address exactly it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SelectorReport {
    pub selector: String,
    /// The selector matches this element and nothing else.
    pub unique: bool,
    pub alternatives: Vec<String>,
}

/// `id` → `name` + role → path with `:nth` (batch 16 task 8).
pub fn selector_report(
    provider: &dyn Provider,
    handle: &Handle,
    node: &Node,
) -> Result<SelectorReport> {
    let mut candidates = selector_candidates(provider, handle, node)?.into_iter();
    let selector = candidates
        .next()
        .ok_or_else(|| Error::internal("no selector could be built"))?;
    let matches = find(provider, &Selector::parse(&selector)?)?;
    Ok(SelectorReport {
        unique: matches.len() == 1 && matches[0].handle == *handle,
        selector,
        alternatives: candidates.collect(),
    })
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
    fn auto_wait_with_zero_timeout_returns_the_error_itself() {
        let err =
            auto_wait::<()>("x", Duration::ZERO, || Err(Error::not_found("gone"))).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn a_wait_has_an_upper_bound() {
        assert_eq!(timeout(None, 5000).unwrap(), Duration::from_secs(5));
        assert_eq!(timeout(Some(0), 5000).unwrap(), Duration::ZERO);
        assert_eq!(timeout(Some(3_600_000), 5000).unwrap(), MAX_TIMEOUT);
        let err = timeout(Some(u64::MAX), 5000).unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage);
    }

    #[test]
    fn auto_wait_times_out_with_the_last_cause() {
        let mut tries = 0;
        let err = auto_wait::<()>("x", Duration::from_millis(250), || {
            tries += 1;
            Err(if tries == 1 {
                Error::not_found("missing")
            } else {
                Error::ambiguous("two", vec!["a".into(), "b".into()])
            })
        })
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Timeout);
        let cause = err.cause.unwrap();
        assert_eq!(cause.code, ErrorCode::Ambiguous);
        assert_eq!(cause.candidates.unwrap().len(), 2);
        assert!((2..=5).contains(&tries), "{tries}");
    }

    #[test]
    fn auto_wait_does_not_wait_through_what_time_cannot_fix() {
        let started = Instant::now();
        let err = auto_wait::<()>("x", Duration::from_secs(5), || {
            Err(Error::unsupported("no"))
        })
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Unsupported);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn an_actionable_element_is_visible_and_enabled() {
        let provider = sample();
        let scan = Selector::parse(r#"button[name="Scan"]"#).unwrap();
        assert!(one(&provider, &scan, true, "invoke").is_ok());
        let reports = Selector::parse(r#"button[name="Reports"]"#).unwrap();
        assert_eq!(
            one(&provider, &reports, true, "invoke").unwrap_err().code,
            ErrorCode::Disabled
        );
        assert!(one(&provider, &reports, false, "inspect").is_ok());
    }

    #[test]
    fn the_report_prefers_the_id_and_lists_the_others() {
        let provider = sample();
        let scan = Selector::parse(r#"button[name="Scan"]"#).unwrap();
        let (handle, node) = one(&provider, &scan, false, "inspect").unwrap();
        let report = selector_report(&provider, &handle, &node).unwrap();
        assert_eq!(
            report.selector,
            r#"application[name="sample-app"] >> *[id="scanButton"]"#
        );
        assert!(report.unique);
        assert_eq!(
            report.alternatives,
            vec![
                r#"application[name="sample-app"] >> button[name="Scan"]"#.to_owned(),
                r#"application[name="sample-app"] > *:nth(1) > *:nth(3) > *:nth(1) > *:nth(4)"#
                    .to_owned()
            ]
        );
    }
}

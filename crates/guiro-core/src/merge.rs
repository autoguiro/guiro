//! Several providers as one (batch 05 task 5): `apps` lists the applications
//! of every source; an application that two sources know (the same pid)
//! appears once — the a11y tree, unless it is empty and another source has
//! one (the probe), or the caller asked for a source (`--source`).

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::action::{Action, ActionKind, ActionOutcome, Via};
use crate::error::{Error, ErrorCode, Result};
use crate::frames::FrameSource;
use crate::image::Image;
use crate::node::{Node, Source};
use crate::provider::{Check, Event, EventKind, Handle, Provider, Shot};

/// The provider a handle came from, and the handle that provider gave.
struct Routed {
    index: usize,
    inner: Handle,
}

pub struct MergedProvider {
    providers: Vec<Box<dyn Provider>>,
    prefer: Option<Source>,
}

impl MergedProvider {
    /// `providers` in ladder order (a11y first); `prefer` is the source to
    /// show for an application that has several (`tree --source`).
    #[must_use]
    pub fn new(providers: Vec<Box<dyn Provider>>, prefer: Option<Source>) -> Self {
        Self { providers, prefer }
    }

    fn wrap(index: usize, (handle, node): (Handle, Node)) -> (Handle, Node) {
        (Self::wrap_handle(index, handle), node.without_secret())
    }

    fn wrap_handle(index: usize, handle: Handle) -> Handle {
        let key = format!("{index}|{}", handle.key());
        let data: Arc<dyn Any + Send + Sync> = Arc::new(Routed {
            index,
            inner: handle,
        });
        Handle::with_data(key, data)
    }

    fn wrap_event(index: usize, mut event: Event) -> Event {
        event.handle = Self::wrap_handle(index, event.handle);
        event.node = event.node.without_secret();
        event
    }

    /// The provider and its own handle. A handle that lost its data (built
    /// from a key alone) is routed by the key's prefix.
    fn route(&self, handle: &Handle) -> Result<(&dyn Provider, Handle)> {
        let (index, inner) = match handle.data::<Routed>() {
            Some(routed) => (routed.index, routed.inner.clone()),
            None => {
                let (index, key) = handle
                    .key()
                    .split_once('|')
                    .and_then(|(index, key)| Some((index.parse::<usize>().ok()?, key)))
                    .ok_or_else(|| Error::stale(format!("{handle:?} belongs to no source")))?;
                (index, Handle::opaque(key))
            }
        };
        let provider = self
            .providers
            .get(index)
            .ok_or_else(|| Error::stale(format!("{handle:?} belongs to no source")))?;
        Ok((provider.as_ref(), inner))
    }

    /// Which of several nodes of one application to show.
    fn choose(&self, candidates: &[(usize, Handle, Node)]) -> usize {
        if let Some(wanted) = self.prefer
            && let Some(at) = candidates
                .iter()
                .position(|(_, _, node)| node.source == wanted)
        {
            return at;
        }
        // The first source (a11y) unless its tree is empty and a later one
        // has a tree.
        candidates
            .iter()
            .position(|(_, _, node)| node.child_count > 0)
            .unwrap_or(0)
    }

    /// Asks every provider in turn; the first answer wins, `None` goes on to
    /// the next, and errors are returned only when nobody answered.
    fn first<T>(
        &self,
        order: &[usize],
        mut ask: impl FnMut(&dyn Provider) -> Result<Option<T>>,
    ) -> Result<Option<(usize, T)>> {
        let mut error = None;
        let mut answered = false;
        for &index in order {
            match ask(self.providers[index].as_ref()) {
                Ok(Some(found)) => return Ok(Some((index, found))),
                Ok(None) => answered = true,
                Err(err) => {
                    error.get_or_insert(err);
                }
            }
        }
        match error {
            Some(err) if !answered => Err(err),
            _ => Ok(None),
        }
    }

    /// Later sources first: the probe answers only for applications started
    /// with it, and those are the ones a user points at; a11y hit-testing
    /// does not follow the stacking order either.
    fn probe_first(&self) -> Vec<usize> {
        (0..self.providers.len()).rev().collect()
    }
}

impl Provider for MergedProvider {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        let mut order: Vec<Option<u32>> = Vec::new();
        let mut by_pid: HashMap<u32, Vec<(usize, Handle, Node)>> = HashMap::new();
        let mut without_pid = Vec::new();
        let mut errors = Vec::new();
        for (index, provider) in self.providers.iter().enumerate() {
            let apps = match provider.apps() {
                Ok(apps) => apps,
                Err(err) => {
                    errors.push(err);
                    continue;
                }
            };
            for (handle, node) in apps {
                match node.pid {
                    Some(pid) => {
                        let entry = by_pid.entry(pid).or_default();
                        if entry.is_empty() {
                            order.push(Some(pid));
                        }
                        entry.push((index, handle, node));
                    }
                    None => {
                        order.push(None);
                        without_pid.push((index, handle, node));
                    }
                }
            }
        }
        if errors.len() == self.providers.len()
            && let Some(err) = errors.into_iter().next()
        {
            return Err(err);
        }
        let mut without_pid = without_pid.into_iter();
        let mut out = Vec::new();
        for slot in order {
            let (index, handle, node) = match slot {
                Some(pid) => {
                    let mut candidates = by_pid.remove(&pid).unwrap_or_default();
                    if candidates.is_empty() {
                        continue;
                    }
                    let at = self.choose(&candidates);
                    candidates.swap_remove(at)
                }
                None => match without_pid.next() {
                    Some(found) => found,
                    None => continue,
                },
            };
            out.push(Self::wrap(index, (handle, node)));
        }
        Ok(out)
    }

    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        if of.key().is_empty() {
            return self.apps();
        }
        let (provider, inner) = self.route(of)?;
        let index = self.index_of(of)?;
        Ok(provider
            .children(&inner)?
            .into_iter()
            .map(|found| Self::wrap(index, found))
            .collect())
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        let (provider, inner) = self.route(handle)?;
        provider.node(&inner).map(Node::without_secret)
    }

    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
        Ok(self
            .first(&self.probe_first(), |provider| provider.at_point(x, y))?
            .map(|(index, found)| Self::wrap(index, found)))
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        // The probe reports a focus only while a window of its application is
        // active, so asking it first cannot hide another application's focus.
        Ok(self
            .first(&self.probe_first(), |provider| provider.focused())?
            .map(|(index, found)| Self::wrap(index, found)))
    }

    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        let (provider, inner) = self.route(handle)?;
        let index = self.index_of(handle)?;
        Ok(provider
            .parent(&inner)?
            .map(|parent| Self::wrap_handle(index, parent)))
    }

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        let (provider, inner) = self.route(handle)?;
        let mut outcome = match provider.perform(&inner, action) {
            Err(err) if err.code == ErrorCode::Unsupported && action.kind == ActionKind::Click => {
                self.click_for_probe(provider, &inner, action, err)?
            }
            answer => answer?,
        };
        outcome.target = outcome.target.without_secret();
        Ok(outcome)
    }

    fn plan(&self, handle: &Handle, action: &Action) -> Result<String> {
        let (provider, inner) = self.route(handle)?;
        if action.kind == ActionKind::Click {
            let node = provider.node(&inner)?;
            if node.source == Source::Probe {
                return Ok("OS input: a click at the element's centre".to_owned());
            }
        }
        provider.plan(&inner, action)
    }

    fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        let mut first_error = None;
        let mut any = false;
        for provider in &self.providers {
            match provider.subscribe(kinds) {
                Ok(()) => any = true,
                Err(err) => {
                    first_error.get_or_insert(err);
                }
            }
        }
        match first_error {
            Some(err) if !any => Err(err),
            _ => Ok(()),
        }
    }

    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        if let [only] = self.providers.as_slice() {
            return Ok(only
                .next_event(timeout)?
                .map(|event| Self::wrap_event(0, event)));
        }
        // Each source gets a short turn until the time is up.
        let slice = Duration::from_millis(50);
        let deadline = Instant::now() + timeout;
        loop {
            for (index, provider) in self.providers.iter().enumerate() {
                let left = deadline.saturating_duration_since(Instant::now());
                match provider.next_event(left.min(slice)) {
                    Ok(Some(event)) => return Ok(Some(Self::wrap_event(index, event))),
                    Ok(None) => {}
                    // A source without events must not end `watch` for the others.
                    Err(err) if err.code == ErrorCode::Unsupported => {}
                    Err(err) => return Err(err),
                }
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }

    fn pointer(&self) -> Result<(i32, i32)> {
        let mut first_error = None;
        for provider in &self.providers {
            match provider.pointer() {
                Ok(point) => return Ok(point),
                Err(err) => {
                    first_error.get_or_insert(err);
                }
            }
        }
        Err(first_error.unwrap_or_else(|| Error::unsupported("no source reports the pointer")))
    }

    fn doctor(&self) -> Vec<Check> {
        self.providers
            .iter()
            .flat_map(|provider| provider.doctor())
            .collect()
    }

    /// OS input belongs to no tree: the first source that can send it does.
    fn input(&self, action: &Action, at: Option<(i32, i32)>) -> Result<()> {
        self.first_capable(|provider| provider.input(action, at))
    }

    /// An element goes to the source it came from; an application or the
    /// screen to the first source that can capture it.
    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        if let Shot::Element(handle) = shot {
            let (provider, inner) = self.route(handle)?;
            return provider.screenshot(&Shot::Element(inner));
        }
        self.first_capable(|provider| provider.screenshot(shot))
    }

    fn screenshot_at(&self, shot: &Shot) -> Result<(Image, Option<(i32, i32)>)> {
        if let Shot::Element(handle) = shot {
            let (provider, inner) = self.route(handle)?;
            return provider.screenshot_at(&Shot::Element(inner));
        }
        self.first_capable(|provider| provider.screenshot_at(shot))
    }

    /// An element's stream from its source; an application or the screen
    /// from the first source with a stream of its own. A source that fails
    /// to open one is passed over: polling `screenshot_at` then answers with
    /// the same error a screenshot would.
    fn frames(&self, shot: &Shot, fps: u32) -> Result<Option<Box<dyn FrameSource + '_>>> {
        if let Shot::Element(handle) = shot {
            let (provider, inner) = self.route(handle)?;
            return provider.frames(&Shot::Element(inner), fps);
        }
        Ok(self
            .providers
            .iter()
            .find_map(|provider| provider.frames(shot, fps).ok().flatten()))
    }
}

impl MergedProvider {
    /// A click on an element of the Qt probe, which has no pointer: the
    /// platform clicks where the probe says the element is. `refused` is the
    /// probe's answer. Other sources click by themselves, and their
    /// `unsupported` (no coordinates, a covered window) is final.
    fn click_for_probe(
        &self,
        provider: &dyn Provider,
        inner: &Handle,
        action: &Action,
        refused: Error,
    ) -> Result<ActionOutcome> {
        action.validate()?;
        let before = provider.node(inner)?;
        if before.source != Source::Probe {
            return Err(refused);
        }
        if !before.is_enabled() {
            return Err(Error::disabled(&before, &action.kind.to_string()));
        }
        self.first_capable(|platform| platform.click_node(&before, action))?;
        // Let the application handle the click before reading it back.
        std::thread::sleep(Duration::from_millis(100));
        let target = match provider.node(inner) {
            Ok(after) => after,
            // The click closed what it was on (a dialog button, a menu item).
            Err(err) if err.code == ErrorCode::Stale => before,
            Err(err) => return Err(err),
        };
        Ok(ActionOutcome {
            ok: true,
            action: action.kind,
            via: Via::Input,
            target,
        })
    }

    /// The answer of the first source that does not reply `unsupported`;
    /// when none can, the first `unsupported` that says what to do (`fix`),
    /// else the first one: "CDP captures pages" must not hide the desktop's
    /// "no ScreenCast portal, log in to GNOME".
    fn first_capable<T>(&self, mut ask: impl FnMut(&dyn Provider) -> Result<T>) -> Result<T> {
        let mut unsupported: Option<Error> = None;
        for provider in &self.providers {
            match ask(provider.as_ref()) {
                Err(err) if err.code == ErrorCode::Unsupported => {
                    if unsupported
                        .as_ref()
                        .is_none_or(|kept| kept.fix.is_none() && err.fix.is_some())
                    {
                        unsupported = Some(err);
                    }
                }
                answer => return answer,
            }
        }
        Err(unsupported.unwrap_or_else(|| Error::unsupported("no source is connected")))
    }

    fn index_of(&self, handle: &Handle) -> Result<usize> {
        match handle.data::<Routed>() {
            Some(routed) => Ok(routed.index),
            None => handle
                .key()
                .split_once('|')
                .and_then(|(index, _)| index.parse().ok())
                .ok_or_else(|| Error::stale(format!("{handle:?} belongs to no source"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::FixtureProvider;
    use crate::node::{Role, State};
    use crate::selector::{Selector, find_one};

    fn fixture(json: &str) -> Box<dyn Provider> {
        Box::new(FixtureProvider::from_json(json).unwrap())
    }

    const A11Y: &str =
        r#"{"role":"application","source":"a11y","name":"kesl-gui","pid":7,"children":[]}"#;
    const A11Y_FULL: &str = r#"{"role":"application","source":"a11y","name":"calc","pid":8,"children":[
        {"role":"window","source":"a11y","name":"Calc","states":["enabled","visible"],"children":[]}]}"#;
    const PROBE: &str = r#"{"role":"application","source":"probe","name":"kesl-gui","pid":7,"children":[
        {"role":"window","source":"probe","name":"KESL","states":["enabled","visible"],"children":[
          {"role":"button","source":"probe","name":"View","states":["enabled","visible"],"actions":["invoke"]}]}]}"#;

    #[test]
    fn an_empty_a11y_tree_gives_way_to_the_probe() {
        let merged = MergedProvider::new(vec![fixture(A11Y), fixture(PROBE)], None);
        let apps = merged.apps().unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].1.source, Source::Probe);

        let view = find_one(
            &merged,
            &Selector::parse(r#"application[name="kesl-gui"] >> button[name="View"]"#).unwrap(),
        )
        .unwrap();
        assert_eq!(view.node.source, Source::Probe);
        // The handle routes back to the probe: re-reading and parents work.
        assert_eq!(
            merged.node(&view.handle).unwrap().name.as_deref(),
            Some("View")
        );
        assert!(merged.parent(&view.handle).unwrap().is_some());
    }

    /// Batch 30: whatever an application answers for a password field, its
    /// text does not leave the merged provider.
    #[test]
    fn a_password_has_no_value() {
        /// Platform providers do not hide it themselves.
        struct Raw(Node);
        impl Provider for Raw {
            fn apps(&self) -> Result<Vec<(Handle, Node)>> {
                Ok(vec![(Handle::opaque("a"), self.0.clone())])
            }
            fn children(&self, _of: &Handle) -> Result<Vec<(Handle, Node)>> {
                self.apps()
            }
            fn node(&self, _handle: &Handle) -> Result<Node> {
                Ok(self.0.clone())
            }
            fn at_point(&self, _x: i32, _y: i32) -> Result<Option<(Handle, Node)>> {
                Ok(self.apps()?.pop())
            }
            fn focused(&self) -> Result<Option<(Handle, Node)>> {
                Ok(self.apps()?.pop())
            }
            fn parent(&self, _handle: &Handle) -> Result<Option<Handle>> {
                Ok(None)
            }
            fn perform(&self, _handle: &Handle, action: &Action) -> Result<ActionOutcome> {
                Ok(ActionOutcome {
                    ok: true,
                    action: action.kind,
                    via: crate::action::Via::Input,
                    target: self.0.clone(),
                })
            }
            fn subscribe(&self, _kinds: &[EventKind]) -> Result<()> {
                Ok(())
            }
            fn next_event(&self, _timeout: Duration) -> Result<Option<Event>> {
                Ok(Some(Event {
                    kind: EventKind::Focus,
                    detail: None,
                    handle: Handle::opaque("a"),
                    node: self.0.clone(),
                }))
            }
            fn pointer(&self) -> Result<(i32, i32)> {
                Ok((0, 0))
            }
            fn doctor(&self) -> Vec<Check> {
                Vec::new()
            }
        }

        let mut field = Node::new(Role::Edit, Source::A11y);
        field.value = Some("hunter2".to_owned());
        let open = MergedProvider::new(vec![Box::new(Raw(field.clone()))], None);
        assert_eq!(open.apps().unwrap()[0].1.value, field.value);

        field.states.insert(State::Protected);
        let merged = MergedProvider::new(vec![Box::new(Raw(field))], None);
        let (handle, app) = merged.apps().unwrap().remove(0);
        let event = merged.next_event(Duration::ZERO).unwrap().unwrap();
        // The event's handle goes through the merge as any other.
        assert!(merged.node(&event.handle).is_ok());
        for node in [
            app,
            event.node,
            merged.node(&handle).unwrap(),
            merged.children(&handle).unwrap().remove(0).1,
            merged.at_point(0, 0).unwrap().unwrap().1,
            merged.focused().unwrap().unwrap().1,
            merged
                .perform(&handle, &Action::new(crate::ActionKind::Focus))
                .unwrap()
                .target,
        ] {
            assert_eq!(node.value, None);
        }
    }

    #[test]
    fn a_full_a11y_tree_stays_unless_a_source_is_asked_for() {
        let probe_calc = PROBE
            .replace("kesl-gui", "calc")
            .replace("\"pid\":7", "\"pid\":8");
        let both = || vec![fixture(A11Y_FULL), fixture(&probe_calc)];
        let apps = MergedProvider::new(both(), None).apps().unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].1.source, Source::A11y);
        let apps = MergedProvider::new(both(), Some(Source::Probe))
            .apps()
            .unwrap();
        assert_eq!(apps[0].1.source, Source::Probe);
    }

    #[test]
    fn applications_of_different_sources_are_all_listed() {
        let merged = MergedProvider::new(vec![fixture(A11Y_FULL), fixture(PROBE)], None);
        let names: Vec<_> = merged
            .apps()
            .unwrap()
            .into_iter()
            .filter_map(|(_, node)| node.name)
            .collect();
        assert_eq!(names, ["calc", "kesl-gui"]);
    }

    /// A source with no tree that sends input and captures the screen, like
    /// the batch 06 desktop without an accessibility bus.
    struct Desktop(Arc<std::sync::Mutex<Vec<String>>>);

    impl Provider for Desktop {
        fn apps(&self) -> Result<Vec<(Handle, Node)>> {
            Err(Error::unsupported("no tree"))
        }
        fn children(&self, _: &Handle) -> Result<Vec<(Handle, Node)>> {
            Err(Error::unsupported("no tree"))
        }
        fn node(&self, _: &Handle) -> Result<Node> {
            Err(Error::unsupported("no tree"))
        }
        fn at_point(&self, _: i32, _: i32) -> Result<Option<(Handle, Node)>> {
            Ok(None)
        }
        fn focused(&self) -> Result<Option<(Handle, Node)>> {
            Ok(None)
        }
        fn parent(&self, _: &Handle) -> Result<Option<Handle>> {
            Ok(None)
        }
        fn perform(&self, _: &Handle, _: &Action) -> Result<ActionOutcome> {
            Err(Error::unsupported("no tree"))
        }
        fn subscribe(&self, _: &[EventKind]) -> Result<()> {
            Ok(())
        }
        fn next_event(&self, _: Duration) -> Result<Option<Event>> {
            Ok(None)
        }
        fn pointer(&self) -> Result<(i32, i32)> {
            Ok((0, 0))
        }
        fn doctor(&self) -> Vec<Check> {
            Vec::new()
        }
        fn input(&self, action: &Action, _: Option<(i32, i32)>) -> Result<()> {
            self.0.lock().unwrap().push(action.kind.to_string());
            Ok(())
        }
        fn screenshot(&self, shot: &Shot) -> Result<Image> {
            match shot {
                Shot::Element(_) => Err(Error::unsupported("no tree")),
                _ => Image::new(1, 1, vec![0; 4]),
            }
        }
    }

    #[test]
    fn input_and_capture_reach_the_source_that_can_do_them() {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        // The probe first: input still skips it for the desktop.
        let merged = MergedProvider::new(
            vec![fixture(PROBE), Box::new(Desktop(Arc::clone(&sent)))],
            None,
        );
        let mut key = Action::new(crate::ActionKind::Key);
        key.chord = Some("ctrl+a".into());
        merged.input(&key, None).unwrap();
        assert_eq!(*sent.lock().unwrap(), ["key"]);
        assert_eq!(merged.screenshot(&Shot::Screen).unwrap().width, 1);

        // Nobody can: the `unsupported` of the first source comes back.
        let alone = MergedProvider::new(vec![fixture(PROBE)], None);
        let err = alone.input(&key, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::Unsupported);
    }

    /// No source can capture the screen: the answer that says what to do
    /// wins over an earlier bare `unsupported` (CDP before the desktop).
    #[test]
    fn the_unsupported_with_a_fix_is_reported() {
        struct Cannot(Error);
        impl Provider for Cannot {
            fn apps(&self) -> Result<Vec<(Handle, Node)>> {
                Ok(Vec::new())
            }
            fn children(&self, _: &Handle) -> Result<Vec<(Handle, Node)>> {
                Ok(Vec::new())
            }
            fn node(&self, _: &Handle) -> Result<Node> {
                Err(Error::unsupported("no tree"))
            }
            fn at_point(&self, _: i32, _: i32) -> Result<Option<(Handle, Node)>> {
                Ok(None)
            }
            fn focused(&self) -> Result<Option<(Handle, Node)>> {
                Ok(None)
            }
            fn parent(&self, _: &Handle) -> Result<Option<Handle>> {
                Ok(None)
            }
            fn perform(&self, _: &Handle, _: &Action) -> Result<ActionOutcome> {
                Err(Error::unsupported("no tree"))
            }
            fn subscribe(&self, _: &[EventKind]) -> Result<()> {
                Ok(())
            }
            fn next_event(&self, _: Duration) -> Result<Option<Event>> {
                Ok(None)
            }
            fn pointer(&self) -> Result<(i32, i32)> {
                Ok((0, 0))
            }
            fn doctor(&self) -> Vec<Check> {
                Vec::new()
            }
            fn screenshot(&self, _: &Shot) -> Result<Image> {
                Err(self.0.clone())
            }
        }
        let merged = MergedProvider::new(
            vec![
                Box::new(Cannot(Error::unsupported("CDP captures pages"))),
                Box::new(Cannot(
                    Error::unsupported("no ScreenCast portal").with_fix("log in to GNOME"),
                )),
            ],
            None,
        );
        let err = merged.screenshot(&Shot::Screen).unwrap_err();
        assert_eq!(err.message, "no ScreenCast portal");
    }
}

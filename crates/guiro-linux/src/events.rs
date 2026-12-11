//! AT-SPI events behind `Provider::subscribe`/`next_event` (batch 03 task 3).
//!
//! The pump runs as a task on the provider's runtime and forwards raw events
//! into a channel; `next_event` waits on that channel with a timeout, so the
//! synchronous `Provider` trait (D6) never blocks the bus.

use std::collections::HashSet;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use atspi::events::event_wrappers::{ObjectEvents, WindowEvents};
use atspi::events::focus::FocusEvent;
use atspi::events::object::{ChildrenChangedEvent, PropertyChangeEvent, StateChangedEvent};
use atspi::events::window::ActivateEvent;
use atspi::events::{Event as AtspiEvent, EventProperties};
use atspi::{AccessibilityConnection, AtspiError, ObjectRefOwned, State as AtspiState};
use futures_lite::StreamExt;
use hangui_core::{EventKind, Result};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::bus::zbus_error;
use crate::provider::into_zbus;

/// One event as the bus reported it, before the node is read.
pub(crate) struct Raw {
    pub(crate) kind: EventKind,
    pub(crate) detail: Option<String>,
    pub(crate) object: ObjectRefOwned,
}

type Kinds = Arc<Mutex<HashSet<EventKind>>>;

pub(crate) struct Events {
    sender: UnboundedSender<Raw>,
    /// A tokio mutex: the receiver is held across an await while waiting.
    receiver: tokio::sync::Mutex<UnboundedReceiver<Raw>>,
    wanted: Kinds,
    /// Which D-Bus signals are already registered: registering one twice
    /// would deliver every event twice.
    signals: Mutex<HashSet<&'static str>>,
    pumping: AtomicBool,
}

impl Events {
    pub(crate) fn new() -> Self {
        let (sender, receiver) = unbounded_channel();
        Self {
            sender,
            receiver: tokio::sync::Mutex::new(receiver),
            wanted: Arc::new(Mutex::new(HashSet::new())),
            signals: Mutex::new(HashSet::new()),
            pumping: AtomicBool::new(false),
        }
    }

    /// Registers `kinds` with the registry and starts the pump once. Called
    /// inside the runtime.
    pub(crate) async fn start(
        &self,
        connection: &AccessibilityConnection,
        kinds: &[EventKind],
    ) -> Result<()> {
        {
            let mut wanted = lock(&self.wanted);
            wanted.extend(kinds.iter().copied());
        }
        // A focus change arrives as `object:focus` from some toolkits and as
        // `object:state-changed:focused` from GTK, so both are registered;
        // the pump keeps only what was asked for.
        for kind in kinds {
            match kind {
                EventKind::Focus => {
                    register_once::<FocusEvent>(self, connection, "focus").await?;
                    register_once::<ActivateEvent>(self, connection, "window-activate").await?;
                    register_once::<StateChangedEvent>(self, connection, "state-changed").await?;
                }
                EventKind::State => {
                    register_once::<StateChangedEvent>(self, connection, "state-changed").await?;
                }
                EventKind::Name => {
                    register_once::<PropertyChangeEvent>(self, connection, "property-change")
                        .await?;
                }
                EventKind::Children => {
                    register_once::<ChildrenChangedEvent>(self, connection, "children-changed")
                        .await?;
                }
            }
        }
        if !self.pumping.swap(true, Ordering::SeqCst) {
            let connection = connection.clone();
            let sender = self.sender.clone();
            let wanted = self.wanted.clone();
            tokio::spawn(async move { pump(connection, sender, wanted).await });
        }
        Ok(())
    }

    /// Waits up to `timeout` for the next wanted event. Called inside the
    /// runtime.
    pub(crate) async fn next(&self, timeout: Duration) -> Option<Raw> {
        let mut receiver = self.receiver.lock().await;
        tokio::time::timeout(timeout, receiver.recv())
            .await
            .ok()
            .flatten()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn register_once<T>(
    events: &Events,
    connection: &AccessibilityConnection,
    signal: &'static str,
) -> Result<()>
where
    T: atspi::events::RegistryEventString + atspi::events::DBusMatchRule,
{
    once(&events.signals, signal, || async {
        connection
            .register_event::<T>()
            .await
            .map_err(|err: AtspiError| zbus_error("registering for events", into_zbus(err)))
    })
    .await
}

/// Runs `register` unless `signal` is registered already, and records it only
/// once the registry accepted it: a failed registration is tried again by the
/// next `subscribe` instead of being remembered as done.
async fn once<F>(
    signals: &Mutex<HashSet<&'static str>>,
    signal: &'static str,
    register: impl FnOnce() -> F,
) -> Result<()>
where
    F: Future<Output = Result<()>>,
{
    if lock(signals).contains(signal) {
        return Ok(());
    }
    register().await?;
    lock(signals).insert(signal);
    Ok(())
}

/// Forwards every wanted event until the receiver is gone. An event that
/// cannot be parsed is dropped: a broken signal must not stop the stream.
async fn pump(connection: AccessibilityConnection, sender: UnboundedSender<Raw>, wanted: Kinds) {
    let mut stream = connection.event_stream();
    while let Some(received) = stream.next().await {
        let Ok(event) = received else {
            continue;
        };
        let Some(raw) = Raw::of(&event) else {
            continue;
        };
        if !lock(&wanted).contains(&raw.kind) {
            continue;
        }
        if sender.send(raw).is_err() {
            break;
        }
    }
}

impl Raw {
    fn of(event: &AtspiEvent) -> Option<Self> {
        let object = ObjectRefOwned::from(event.object_ref());
        if object.is_null() {
            return None;
        }
        let (kind, detail) = match event {
            AtspiEvent::Focus(_) => (EventKind::Focus, None),
            AtspiEvent::Window(WindowEvents::Activate(_)) => {
                (EventKind::Focus, Some("window activated".to_owned()))
            }
            AtspiEvent::Object(ObjectEvents::StateChanged(inner)) => {
                // GTK reports a focus move as `state-changed:focused`, not as
                // `object:focus` (measured on the WSL stand).
                if inner.state == AtspiState::Focused {
                    (EventKind::Focus, Some(format!("focused={}", inner.enabled)))
                } else if inner.enabled {
                    (
                        EventKind::State,
                        Some(format!("{:?}={}", inner.state, inner.enabled)),
                    )
                } else {
                    return None; // a cleared state is noise for `watch`
                }
            }
            AtspiEvent::Object(ObjectEvents::PropertyChange(inner)) => {
                // ATK also reports `accessible-description`, `parent` and
                // others; only the name is a change worth printing.
                if !inner.property.contains("name") {
                    return None;
                }
                (EventKind::Name, Some(inner.property.clone()))
            }
            AtspiEvent::Object(ObjectEvents::ChildrenChanged(_)) => {
                (EventKind::Children, Some("children changed".to_owned()))
            }
            _ => return None,
        };
        Some(Self {
            kind,
            detail,
            object,
        })
    }
}

#[cfg(test)]
mod tests {
    use hangui_core::Error;

    use super::*;

    #[tokio::test]
    async fn a_failed_registration_is_tried_again() {
        let signals = Mutex::new(HashSet::new());
        let failed = once(&signals, "focus", || async {
            Err(Error::internal("the registry did not answer"))
        })
        .await;
        assert!(failed.is_err());
        assert!(
            lock(&signals).is_empty(),
            "a failure must not be remembered"
        );

        let mut calls = 0;
        for _ in 0..2 {
            once(&signals, "focus", || {
                calls += 1;
                async { Ok(()) }
            })
            .await
            .unwrap();
        }
        // Registered by the first success, skipped by the second call.
        assert_eq!(calls, 1);
        assert!(lock(&signals).contains("focus"));
    }
}

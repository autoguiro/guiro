//! The boxes of the sources beside AT-SPI (CDP, the Qt probe) in screen
//! coordinates. CDP counts in X11 pixels and the probe in Qt's own units,
//! while captures and input speak screen units (`scale`).

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use guiro_core::{
    Action, ActionOutcome, Bounds, Check, Event, EventKind, FrameSource, Handle, Image, Node,
    Provider, Result, Shot,
};

use crate::scale::{self, Factors, Units};

/// What a source beside AT-SPI counts its boxes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boxes {
    /// X11 pixels: CDP.
    X11Pixels,
    /// The toolkit's own units, told by its windows: the Qt probe (Qt 6
    /// scales by `Xft.dpi` on its own, Qt 5 does not unless told).
    Toolkit,
}

/// `provider` with its boxes in screen coordinates. Only a session whose
/// toolkits are told to scale needs it; any other gets `provider` back.
#[must_use]
pub fn in_screen_units(provider: Box<dyn Provider>, boxes: Boxes) -> Box<dyn Provider> {
    if scale::factors() == Factors::UNSCALED {
        return provider;
    }
    Box::new(Rescaled {
        inner: provider,
        boxes,
        known: Mutex::default(),
    })
}

struct Rescaled {
    inner: Box<dyn Provider>,
    boxes: Boxes,
    /// Units already told, by pid, with the factors they were told under:
    /// `guiro serve` outlives a change of the scale.
    known: Mutex<HashMap<u32, (Factors, Units)>>,
}

impl Rescaled {
    fn units_of(&self, pid: u32) -> Units {
        let factors = scale::factors();
        let known = self
            .known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&pid)
            .copied();
        if let Some((under, units)) = known
            && under == factors
        {
            return units;
        }
        // An application without an X11 window has no screen coordinates to
        // convert, and may get one later: nothing is remembered.
        let x11 = crate::x11::window_widths(pid);
        if x11.is_empty() {
            return Units::SAME;
        }
        let units = match self.boxes {
            Boxes::X11Pixels => Units::pixels(factors),
            Boxes::Toolkit => {
                let own = self.window_widths(pid);
                let units = Units::of(factors, &own, &x11);
                // No window to tell by: the guess is not remembered.
                if own.is_empty() {
                    return units;
                }
                units
            }
        };
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(pid, (factors, units));
        units
    }

    /// Widths of the application's windows as the source has them.
    fn window_widths(&self, pid: u32) -> Vec<i32> {
        self.inner
            .apps()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, app)| app.pid == Some(pid))
            .flat_map(|(handle, _)| self.inner.children(&handle).unwrap_or_default())
            .filter_map(|(_, window)| window.window_bounds.map(|bounds| bounds.w))
            .collect()
    }

    fn converted(&self, mut node: Node) -> Node {
        if let Some(pid) = node.pid
            && (node.bounds.is_some() || node.window_bounds.is_some())
        {
            let units = self.units_of(pid);
            node.bounds = node.bounds.map(|bounds| units.rect(bounds));
            node.window_bounds = node.window_bounds.map(|bounds| units.rect(bounds));
        }
        node
    }

    fn all(&self, found: Vec<(Handle, Node)>) -> Vec<(Handle, Node)> {
        found
            .into_iter()
            .map(|(handle, node)| (handle, self.converted(node)))
            .collect()
    }
}

fn holds(bounds: Option<Bounds>, x: i32, y: i32) -> bool {
    bounds.is_some_and(|b| x >= b.x && y >= b.y && x < b.x + b.w && y < b.y + b.h)
}

impl Provider for Rescaled {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        Ok(self.all(self.inner.apps()?))
    }

    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        Ok(self.all(self.inner.children(of)?))
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        Ok(self.converted(self.inner.node(handle)?))
    }

    /// The source takes the point in its own units, which depend on the
    /// application under it: both readings are asked, and the answer is the
    /// one whose box holds the point.
    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
        let pixels = scale::factors().x11;
        for by in [pixels, 1] {
            let found = self
                .inner
                .at_point(x.saturating_mul(by), y.saturating_mul(by))?;
            if let Some((handle, node)) = found {
                let node = self.converted(node);
                if holds(node.bounds, x, y) {
                    return Ok(Some((handle, node)));
                }
            }
            if pixels == 1 {
                break;
            }
        }
        Ok(None)
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        Ok(self
            .inner
            .focused()?
            .map(|(handle, node)| (handle, self.converted(node))))
    }

    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        self.inner.parent(handle)
    }

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        let mut outcome = self.inner.perform(handle, action)?;
        outcome.target = self.converted(outcome.target);
        Ok(outcome)
    }

    fn plan(&self, handle: &Handle, action: &Action) -> Result<String> {
        self.inner.plan(handle, action)
    }

    fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        self.inner.subscribe(kinds)
    }

    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        Ok(self.inner.next_event(timeout)?.map(|mut event| {
            event.node = self.converted(event.node);
            event
        }))
    }

    fn pointer(&self) -> Result<(i32, i32)> {
        self.inner.pointer()
    }

    fn doctor(&self) -> Vec<Check> {
        self.inner.doctor()
    }

    fn input(&self, action: &Action, at: Option<(i32, i32)>) -> Result<()> {
        self.inner.input(action, at)
    }

    // Pictures stay as the source takes them: marks are scaled by the ratio
    // of the picture to the converted box (`marks::origin_of`).
    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        self.inner.screenshot(shot)
    }

    fn screenshot_at(&self, shot: &Shot) -> Result<(Image, Option<(i32, i32)>)> {
        self.inner.screenshot_at(shot)
    }

    fn frames(&self, shot: &Shot, fps: u32) -> Result<Option<Box<dyn FrameSource + '_>>> {
        self.inner.frames(shot, fps)
    }
}

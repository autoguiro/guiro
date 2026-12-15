//! What a scaled GNOME Wayland session does to coordinates. Screen
//! coordinates are logical: what `bounds` say (§1). Three things count in
//! other units, and Mutter tells by how much. Elsewhere (an X11 session, a
//! compositor that is not Mutter) every factor is 1.
//!
//! * The RemoteDesktop portal takes a pointer position in pixels of the
//!   monitor's stream: screen × the monitor's scale (`stream`).
//! * Under `xwayland-native-scaling` XWayland windows are measured in X11
//!   pixels: screen × `UiScalingFactor`, the largest monitor scale rounded up
//!   (`x11`).
//! * An XWayland application answers AT-SPI in X11 pixels divided by the
//!   factor its toolkit scales itself by: GTK by `UiScalingFactor`, Qt 5
//!   without high-DPI scaling by 1 (`units`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use atspi::zbus::{self, zvariant};
use guiro_core::Bounds;
use zvariant::OwnedValue;

use crate::bus::Session;

/// Mutter answers in a millisecond or two; a bus that does not is not asked
/// twice as long.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(1);

/// How long an answer about the factors is kept: a tree walk asks once for
/// every application, and `guiro serve` outlives a change of the scale.
const FACTORS_LAST: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Factors {
    /// What XWayland toolkits are told to scale themselves by.
    pub(crate) toolkit: i32,
    /// X11 pixels per screen unit.
    pub(crate) x11: i32,
}

impl Factors {
    pub(crate) const UNSCALED: Self = Self { toolkit: 1, x11: 1 };
}

pub(crate) fn factors() -> Factors {
    static KEPT: Mutex<Option<(Instant, Factors)>> = Mutex::new(None);
    if Session::detect() == Session::X11 {
        return Factors::UNSCALED;
    }
    let mut kept = KEPT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, factors)) = *kept
        && at.elapsed() < FACTORS_LAST
    {
        return factors;
    }
    let factors = ask_factors();
    *kept = Some((Instant::now(), factors));
    factors
}

fn ask_factors() -> Factors {
    let toolkit = call(
        "org.gnome.Mutter.X11",
        "/org/gnome/Mutter/X11",
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(("org.gnome.Mutter.X11", "UiScalingFactor")),
    )
    .and_then(|reply| reply.body().deserialize::<OwnedValue>().ok())
    .and_then(|value| i32::try_from(value).ok())
    .map_or(1, |factor| factor.max(1));
    if toolkit == 1 {
        return Factors::UNSCALED;
    }
    // In Mutter's physical layout the screen is the X11 one: toolkits scale
    // themselves, nothing else does.
    let x11 = match display() {
        Some((_, true)) => 1,
        _ => toolkit,
    };
    Factors { toolkit, x11 }
}

/// X11 pixels per screen unit.
pub(crate) fn x11() -> i32 {
    factors().x11
}

/// Screen units in one unit of an application's AT-SPI extents: `mul / div`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Units {
    mul: i32,
    div: i32,
}

impl Units {
    pub(crate) const SAME: Self = Self { mul: 1, div: 1 };

    /// An XWayland application's units, told by its windows: their widths as
    /// AT-SPI answers them and as the X server has them.
    pub(crate) fn of(factors: Factors, accessible: &[i32], x11: &[i32]) -> Self {
        Self {
            mul: toolkit_scale(factors.toolkit, accessible, x11),
            div: factors.x11,
        }
    }

    /// X11 pixels, as CDP counts them.
    pub(crate) fn pixels(factors: Factors) -> Self {
        Self {
            mul: 1,
            div: factors.x11,
        }
    }

    /// The units of a web page in an application whose own are `self`: Blink
    /// counts in X11 pixels.
    pub(crate) fn page(self) -> Self {
        Self { mul: 1, ..self }
    }

    /// A coordinate or a length of the application in screen units.
    pub(crate) fn screen(self, value: i32) -> i32 {
        value.saturating_mul(self.mul).div_euclid(self.div)
    }

    /// A screen coordinate in the application's units.
    pub(crate) fn app(self, value: i32) -> i32 {
        value.saturating_mul(self.div).div_euclid(self.mul)
    }

    /// The window-relative box of an element of a Chromium page, from its box
    /// on the screen (`at`) and the two extents Chromium answered, `self`
    /// being the units of the application's own views. Chromium takes the
    /// window's corner in those units from a page position in pixels, so the
    /// corner is what the two answers differ by.
    pub(crate) fn page_window(
        self,
        at: Bounds,
        screen: (i32, i32, i32, i32),
        window: (i32, i32, i32, i32),
    ) -> Bounds {
        Bounds {
            x: at.x - self.screen(screen.0 - window.0),
            y: at.y - self.screen(screen.1 - window.1),
            ..at
        }
    }

    pub(crate) fn rect(self, rect: Bounds) -> Bounds {
        Bounds {
            x: self.screen(rect.x),
            y: self.screen(rect.y),
            w: self.screen(rect.w),
            h: self.screen(rect.h),
        }
    }
}

/// Whether an element is part of a web page shown by a Chromium application:
/// Chromium's own views name their class and no HTML tag, a page's elements
/// have a tag and its text runs neither.
pub(crate) fn chromium_page(attributes: &HashMap<String, String>) -> bool {
    attributes.contains_key("tag") || !attributes.contains_key("class")
}

/// X11 pixels in one AT-SPI unit: 1 or `factor`, whichever explains one of
/// the application's windows best. Widths only: a title bar the window
/// manager draws adds to one side's height and not the other's. A toolkit
/// that scales is assumed where there is nothing to compare.
fn toolkit_scale(factor: i32, accessible: &[i32], x11: &[i32]) -> i32 {
    let mut best = (f64::MAX, factor);
    for &ours in accessible.iter().filter(|width| **width > 1) {
        for &theirs in x11 {
            let ratio = f64::from(theirs) / f64::from(ours);
            for scale in [1, factor] {
                let error = (ratio / f64::from(scale) - 1.0).abs();
                if error < best.0 {
                    best = (error, scale);
                }
            }
        }
    }
    best.1
}

/// `(connector, vendor, product, serial)` of a monitor.
type Spec = (String, String, String, String);
/// `(id, width, height, refresh, preferred scale, scales, properties)`.
type Mode = (
    String,
    i32,
    i32,
    f64,
    f64,
    Vec<f64>,
    HashMap<String, OwnedValue>,
);
type Monitor = (Spec, Vec<Mode>, HashMap<String, OwnedValue>);
/// `(x, y, scale, transform, primary, monitors, properties)`.
type Logical = (
    i32,
    i32,
    f64,
    u32,
    bool,
    Vec<Spec>,
    HashMap<String, OwnedValue>,
);
/// The answer of `org.gnome.Mutter.DisplayConfig.GetCurrentState`.
type State = (u32, Vec<Monitor>, Vec<Logical>, HashMap<String, OwnedValue>);

/// `(x, y, scale)` of every logical monitor, and whether Mutter's layout is
/// the physical one (screen coordinates are stream pixels there).
type Layout = (Vec<(i32, i32, f64)>, bool);

fn display() -> Option<Layout> {
    let (_, _, monitors, properties) = call(
        "org.gnome.Mutter.DisplayConfig",
        "/org/gnome/Mutter/DisplayConfig",
        "org.gnome.Mutter.DisplayConfig",
        "GetCurrentState",
        None,
    )?
    .body()
    .deserialize::<State>()
    .ok()?;
    // `layout-mode`: 1 logical, 2 physical.
    let physical = properties
        .get("layout-mode")
        .and_then(|value| u32::try_from(value).ok())
        == Some(2);
    let monitors = monitors
        .iter()
        .map(|monitor| (monitor.0, monitor.1, monitor.2))
        .collect();
    Some((monitors, physical))
}

/// Stream pixels per screen unit of the monitor whose top left corner is at
/// the screen point `x,y`.
pub(crate) fn stream(x: i32, y: i32) -> f64 {
    display().map_or(1.0, |(monitors, physical)| {
        monitor_scale(&monitors, physical, x, y)
    })
}

fn monitor_scale(monitors: &[(i32, i32, f64)], physical: bool, x: i32, y: i32) -> f64 {
    monitors
        .iter()
        .find(|(left, top, _)| (*left, *top) == (x, y))
        .filter(|(_, _, scale)| !physical && *scale > 0.0)
        .map_or(1.0, |(_, _, scale)| *scale)
}

/// An X11 rectangle in screen coordinates.
pub(crate) fn from_x11(rect: Bounds, factor: i32) -> Bounds {
    Bounds {
        x: rect.x.div_euclid(factor),
        y: rect.y.div_euclid(factor),
        w: rect.w.div_euclid(factor),
        h: rect.h.div_euclid(factor),
    }
}

/// One method call on the session bus, without arguments or with the two
/// strings of `Properties.Get`. It runs on a thread of its own: some callers
/// are already inside a tokio runtime, where another cannot `block_on`.
fn call(
    destination: &str,
    path: &str,
    interface: &str,
    method: &str,
    property: Option<(&str, &str)>,
) -> Option<zbus::Message> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()?;
                runtime.block_on(async {
                    tokio::time::timeout(ANSWER_TIMEOUT, async {
                        let connection = zbus::Connection::session().await.ok()?;
                        let to = Some(destination);
                        let on = Some(interface);
                        match property {
                            Some(body) => connection.call_method(to, path, on, method, &body).await,
                            None => connection.call_method(to, path, on, method, &()).await,
                        }
                        .ok()
                    })
                    .await
                    .ok()
                    .flatten()
                })
            })
            .join()
            .ok()
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_monitor_scales_its_stream_in_the_logical_layout_only() {
        let monitors = [(0, 0, 2.0), (859, 0, 1.25)];
        assert!((monitor_scale(&monitors, false, 0, 0) - 2.0).abs() < f64::EPSILON);
        assert!((monitor_scale(&monitors, false, 859, 0) - 1.25).abs() < f64::EPSILON);
        assert!((monitor_scale(&monitors, true, 0, 0) - 1.0).abs() < f64::EPSILON);
        assert!((monitor_scale(&monitors, false, 5, 5) - 1.0).abs() < f64::EPSILON);
    }

    /// Widths measured on GNOME 48 at 200 % and 125 %: gtk3-sample, Firefox
    /// and Electron answer half of their X11 width, the Qt 5 test application
    /// all of it.
    #[test]
    fn an_application_is_read_in_the_units_it_answers_in() {
        let native = Factors { toolkit: 2, x11: 2 };
        let gtk = Units::of(native, &[680], &[1360]);
        assert_eq!((gtk.screen(120), gtk.app(120)), (120, 120));
        let qt = Units::of(native, &[272], &[272]);
        assert_eq!((qt.screen(122), qt.app(61)), (61, 122));
        // Other windows of the application do not sway the answer.
        assert_eq!(toolkit_scale(2, &[1280], &[2, 2560, 20]), 2);
        assert_eq!(toolkit_scale(2, &[200], &[200, 2]), 1);
        assert_eq!(toolkit_scale(2, &[], &[884]), 2);
        // Mutter's physical layout: GTK answers in halves of screen units.
        let physical = Factors { toolkit: 2, x11: 1 };
        assert_eq!(Units::of(physical, &[680], &[1360]).screen(120), 240);
        assert_eq!(Units::of(physical, &[271], &[271]).screen(122), 122);
    }

    /// Attribute names Electron answered on GNOME 48 at 200 %.
    #[test]
    fn a_chromium_page_is_read_apart_from_the_views_around_it() {
        let has = |names: &[&str]| {
            chromium_page(
                &names
                    .iter()
                    .map(|name| ((*name).to_owned(), String::new()))
                    .collect(),
            )
        };
        assert!(!has(&["class"]));
        assert!(!has(&["class", "explicit-name", "name-from"]));
        assert!(has(&["tag", "text-align", "name-from"]));
        assert!(has(&["tag", "class"]));
        // A text run has neither.
        assert!(has(&["name-from"]));
        let app = Units::of(Factors { toolkit: 2, x11: 2 }, &[640], &[1280]);
        assert_eq!((app.screen(120), app.page().screen(240)), (120, 120));
        // A hit-test point goes in X11 pixels at every level, the window's
        // views included: the Greet button at screen 365,141.
        assert_eq!((app.page().app(365), app.page().app(141)), (730, 282));
        // A button of the page, in a window at 109,63.
        let at = app.page().rect(Bounds {
            x: 683,
            y: 262,
            w: 99,
            h: 43,
        });
        let inside = app.page_window(at, (683, 262, 99, 43), (574, 199, 99, 43));
        assert_eq!((inside.x, inside.y, inside.w, inside.h), (232, 68, 49, 21));
    }

    #[test]
    fn an_x11_window_comes_back_in_screen_coordinates() {
        let rect = Bounds {
            x: 100,
            y: -4,
            w: 1360,
            h: 1120,
        };
        let logical = from_x11(rect, 2);
        assert_eq!(
            (logical.x, logical.y, logical.w, logical.h),
            (50, -2, 680, 560)
        );
        assert_eq!(from_x11(rect, 1), rect);
    }
}

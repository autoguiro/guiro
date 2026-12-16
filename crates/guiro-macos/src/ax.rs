//! The Accessibility API (`AXUIElement`) behind safe wrappers: one batched
//! attribute read per element, children, hit-test, the focused element.
//!
//! AX calls are synchronous IPC to the target application; every one is
//! bounded by the messaging timeout set on the system-wide element
//! ([`set_timeout`]), so a hung application cannot hang a walk.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;

use guiro_core::{Error, ErrorCode, Result};
use objc2_application_services::{
    AXCopyMultipleAttributeOptions, AXError, AXUIElement, AXValue, AXValueType,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFHash, CFNumber, CFRetained, CFString, CFType, CGPoint, CGSize, Type,
};

use crate::map::{ATTRIBUTES, Attrs, Value};

/// How long one AX call may wait for an application, in seconds (D9: a hung
/// application must not hang guiro).
pub(crate) const TIMEOUT_SECONDS: f32 = 3.0;

/// An `AXUIElementRef`. AX elements are immutable CF objects and the API is
/// callable from any thread (Apple's AX client contract), so the handle may
/// travel between threads.
#[derive(Clone)]
pub(crate) struct Ax(pub CFRetained<AXUIElement>);

// SAFETY: see the type's documentation; nothing mutates the element.
unsafe impl Send for Ax {}
// SAFETY: as above.
unsafe impl Sync for Ax {}

/// What a `Handle` carries on macOS: the element, its process and the name of
/// its application (the `app` of every node, §1).
#[derive(Clone)]
pub(crate) struct Elem {
    pub ax: Ax,
    pub pid: u32,
    pub app: Arc<str>,
}

impl Elem {
    /// `ax:<pid>:<CFHash>`. Two reads of one element give equal `AXUIElement`s
    /// (`CFEqual`) and so the same hash: the key is stable between calls.
    pub(crate) fn key(&self) -> String {
        format!("ax:{}:{:x}", self.pid, hash(&self.ax))
    }
}

/// Two references to one element (`CFEqual`).
pub(crate) fn same(a: &Ax, b: &Ax) -> bool {
    objc2_core_foundation::CFEqual(Some(&a.0), Some(&b.0))
}

pub(crate) fn hash(ax: &Ax) -> usize {
    CFHash(Some(&ax.0))
}

/// `permission_denied` with the way to grant Accessibility (§6).
pub(crate) fn permission_denied() -> Error {
    Error::new(
        ErrorCode::PermissionDenied,
        "macOS has not given this process the Accessibility permission",
    )
    .with_fix(crate::doctor::grant_fix())
}

pub(crate) fn ax_error(what: &str, err: AXError) -> Error {
    if err == AXError::InvalidUIElement {
        Error::stale(format!("{what}: the element no longer exists"))
    } else if err == AXError::APIDisabled {
        permission_denied()
    } else if err == AXError::CannotComplete {
        Error::internal(format!(
            "{what}: the application did not answer within {TIMEOUT_SECONDS} s \
             (kAXErrorCannotComplete)"
        ))
    } else {
        Error::internal(format!("{what}: AXError {}", err.0))
    }
}

pub(crate) fn trusted() -> bool {
    // SAFETY: a plain query of this process's own TCC state.
    unsafe { objc2_application_services::AXIsProcessTrusted() }
}

pub(crate) fn system_wide() -> Ax {
    // SAFETY: creates a new reference to the system-wide element.
    Ax(unsafe { AXUIElement::new_system_wide() })
}

pub(crate) fn application(pid: u32) -> Ax {
    #[allow(clippy::cast_possible_wrap)]
    let pid = pid as libc::pid_t;
    // SAFETY: any pid is accepted; a dead one gives an element whose calls fail.
    Ax(unsafe { AXUIElement::new_application(pid) })
}

/// Sets the messaging timeout of every element (set on the system-wide one).
pub(crate) fn set_timeout(system: &Ax) {
    // SAFETY: a plain setter on a valid element.
    let _ = unsafe { system.0.set_messaging_timeout(TIMEOUT_SECONDS) };
}

fn cf_string(name: &str) -> CFRetained<CFString> {
    CFString::from_str(name)
}

/// One attribute; `Ok(None)` when the element does not have it.
pub(crate) fn attribute(
    ax: &Ax,
    name: &str,
) -> std::result::Result<Option<CFRetained<CFType>>, AXError> {
    let name = cf_string(name);
    let mut out: *const CFType = std::ptr::null();
    // SAFETY: `out` is a valid out-pointer; on success it holds a +1 reference.
    let err = unsafe { ax.0.copy_attribute_value(&name, NonNull::from(&mut out)) };
    if err == AXError::Success {
        // SAFETY: a +1 reference from a Copy function, owned from here.
        Ok(NonNull::new(out.cast_mut()).map(|ptr| unsafe { CFRetained::from_raw(ptr) }))
    } else if err == AXError::NoValue || err == AXError::AttributeUnsupported {
        Ok(None)
    } else {
        Err(err)
    }
}

/// A child-like attribute (`AXChildren`, `AXParent`, `AXFocusedUIElement`) as
/// elements.
pub(crate) fn elements(ax: &Ax, name: &str) -> std::result::Result<Vec<Ax>, AXError> {
    let Some(value) = attribute(ax, name)? else {
        return Ok(Vec::new());
    };
    Ok(as_elements(&value))
}

fn as_elements(value: &CFType) -> Vec<Ax> {
    if let Some(element) = value.downcast_ref::<AXUIElement>() {
        return vec![Ax(element.retain())];
    }
    let Some(array) = value.downcast_ref::<CFArray>() else {
        return Vec::new();
    };
    // SAFETY: the array holds CF objects; each is checked before use.
    let array: &CFArray<CFType> = unsafe { &*std::ptr::from_ref(array).cast() };
    array
        .iter()
        .filter_map(|item| item.downcast_ref::<AXUIElement>().map(|e| Ax(e.retain())))
        .collect()
}

pub(crate) fn element(ax: &Ax, name: &str) -> std::result::Result<Option<Ax>, AXError> {
    Ok(elements(ax, name)?.into_iter().next())
}

pub(crate) fn pid(ax: &Ax) -> std::result::Result<u32, AXError> {
    let mut pid: libc::pid_t = 0;
    // SAFETY: `pid` is a valid out-pointer.
    let err = unsafe { ax.0.pid(NonNull::from(&mut pid)) };
    if err == AXError::Success {
        Ok(u32::try_from(pid).unwrap_or(0))
    } else {
        Err(err)
    }
}

fn text(value: &CFType) -> Option<String> {
    value.downcast_ref::<CFString>().map(ToString::to_string)
}

fn boolean(value: &CFType) -> Option<bool> {
    if let Some(flag) = value.downcast_ref::<CFBoolean>() {
        return Some(flag.as_bool());
    }
    value
        .downcast_ref::<CFNumber>()
        .and_then(CFNumber::as_i64)
        .map(|n| n != 0)
}

fn value(value: &CFType) -> Option<Value> {
    if let Some(text) = text(value) {
        return Some(Value::Text(text));
    }
    if let Some(flag) = value.downcast_ref::<CFBoolean>() {
        return Some(Value::Bool(flag.as_bool()));
    }
    value
        .downcast_ref::<CFNumber>()
        .and_then(CFNumber::as_f64)
        .map(Value::Number)
}

fn point(value: &CFType) -> Option<(f64, f64)> {
    let value = value.downcast_ref::<AXValue>()?;
    let mut point = CGPoint::new(0.0, 0.0);
    // SAFETY: `point` matches the requested type; a mismatch returns false.
    let ok = unsafe {
        value.value(
            AXValueType::CGPoint,
            NonNull::from(&mut point).cast::<c_void>(),
        )
    };
    ok.then_some((point.x, point.y))
}

fn size(value: &CFType) -> Option<(f64, f64)> {
    let value = value.downcast_ref::<AXValue>()?;
    let mut size = CGSize::new(0.0, 0.0);
    // SAFETY: as in `point`.
    let ok = unsafe {
        value.value(
            AXValueType::CGSize,
            NonNull::from(&mut size).cast::<c_void>(),
        )
    };
    ok.then_some((size.width, size.height))
}

/// The children in `AXChildren`, without the element itself (an application
/// without windows lists itself).
fn child_count(value: &CFType, of: &Ax) -> usize {
    as_elements(value)
        .iter()
        .filter(|child| !same(child, of))
        .count()
}

/// The attribute names of [`ATTRIBUTES`] as one CF array, built once per call.
fn attribute_names() -> CFRetained<CFArray<CFString>> {
    let names: Vec<CFRetained<CFString>> = ATTRIBUTES.iter().map(|name| cf_string(name)).collect();
    CFArray::from_retained_objects(&names)
}

/// Every attribute guiro shows, in one round trip, plus `AXActionNames`.
pub(crate) fn read(ax: &Ax) -> Result<Attrs> {
    let names = attribute_names();
    let mut out: *const CFArray = std::ptr::null();
    // SAFETY: `names` holds CFStrings; `out` is a valid out-pointer.
    let err = unsafe {
        ax.0.copy_multiple_attribute_values(
            names.as_ref(),
            AXCopyMultipleAttributeOptions(0),
            NonNull::from(&mut out),
        )
    };
    if err != AXError::Success {
        return Err(ax_error("reading an element", err));
    }
    let Some(values) = NonNull::new(out.cast_mut()) else {
        return Err(Error::stale("the element answered no attributes"));
    };
    // SAFETY: a +1 reference from a Copy function; its items are CF objects
    // (a missing attribute is an `AXValue` of type `AXError`).
    let values: CFRetained<CFArray<CFType>> =
        unsafe { CFRetained::cast_unchecked(CFRetained::from_raw(values)) };
    let get = |index: usize| -> Option<CFRetained<CFType>> {
        let item = values.get(index)?;
        // An `AXValue` of type `AXError` stands for "no such attribute".
        if let Some(ax_value) = item.downcast_ref::<AXValue>() {
            // SAFETY: a plain getter.
            if unsafe { ax_value.r#type() } == AXValueType::AXError {
                return None;
            }
        }
        Some(item)
    };
    let invalid = values.get(0).is_some_and(|item| {
        item.downcast_ref::<AXValue>().is_some_and(|ax_value| {
            let mut code = AXError(0);
            // SAFETY: `code` matches the requested type.
            let read = unsafe {
                ax_value.value(
                    AXValueType::AXError,
                    NonNull::from(&mut code).cast::<c_void>(),
                )
            };
            read && code == AXError::InvalidUIElement
        })
    });
    if invalid {
        return Err(Error::stale("the element no longer exists"));
    }
    let string = |index: usize| get(index).and_then(|v| text(&v));
    let flag = |index: usize| get(index).and_then(|v| boolean(&v));
    Ok(Attrs {
        role: string(0),
        subrole: string(1),
        title: string(2),
        description: string(3),
        help: string(4),
        value: get(5).and_then(|v| value(&v)),
        identifier: string(6),
        position: get(7).and_then(|v| point(&v)),
        size: get(8).and_then(|v| size(&v)),
        enabled: flag(9),
        focused: flag(10),
        selected: flag(11),
        expanded: flag(12),
        disclosing: flag(13),
        modal: flag(14),
        minimized: flag(15),
        busy: flag(16),
        child_count: get(17).map_or(0, |v| child_count(&v, ax)),
        actions: action_names(ax),
    })
}

/// `AXUIElementCopyActionNames`; an element without actions gives none.
pub(crate) fn action_names(ax: &Ax) -> Vec<String> {
    let mut out: *const CFArray = std::ptr::null();
    // SAFETY: `out` is a valid out-pointer.
    let err = unsafe { ax.0.copy_action_names(NonNull::from(&mut out)) };
    if err != AXError::Success {
        return Vec::new();
    }
    let Some(names) = NonNull::new(out.cast_mut()) else {
        return Vec::new();
    };
    // SAFETY: a +1 reference to an array of CFStrings.
    let names: CFRetained<CFArray<CFType>> =
        unsafe { CFRetained::cast_unchecked(CFRetained::from_raw(names)) };
    names.iter().filter_map(|name| text(&name)).collect()
}

/// `AXUIElementSetAttributeValue(element, name, kCFBooleanTrue)`.
pub(crate) fn set_true(ax: &Ax, name: &str) -> AXError {
    set_bool(ax, name, true)
}

/// Whether an application element is the active application (`AXFrontmost`).
pub(crate) fn is_frontmost(app: &Ax) -> bool {
    attribute(app, "AXFrontmost")
        .ok()
        .flatten()
        .is_some_and(|v| v.downcast_ref::<CFBoolean>().is_some_and(|b| b.as_bool()))
}

/// `AXUIElementSetAttributeValue` with any CF value.
pub(crate) fn set(ax: &Ax, name: &str, value: &CFType) -> AXError {
    let name = cf_string(name);
    // SAFETY: a CF value; the application checks its type and answers an
    // error for a wrong one.
    unsafe { ax.0.set_attribute_value(&name, value) }
}

/// `AXUIElementSetAttributeValue(element, name, kCFBoolean…)`.
pub(crate) fn set_bool(ax: &Ax, name: &str, on: bool) -> AXError {
    set(ax, name, CFBoolean::new(on))
}

/// Whether the application lets `name` be set on the element.
pub(crate) fn settable(ax: &Ax, name: &str) -> bool {
    let name = cf_string(name);
    let mut out: u8 = 0;
    // SAFETY: `out` is a valid out-pointer.
    let err = unsafe { ax.0.is_attribute_settable(&name, NonNull::from(&mut out)) };
    err == AXError::Success && out != 0
}

/// `AXUIElementPerformAction`.
pub(crate) fn perform(ax: &Ax, action: &str) -> AXError {
    let action = cf_string(action);
    // SAFETY: a plain call on a valid element.
    unsafe { ax.0.perform_action(&action) }
}

/// A CF array of elements (for `AXSelectedRows`).
pub(crate) fn element_array(elements: &[Ax]) -> CFRetained<CFArray<AXUIElement>> {
    let items: Vec<&AXUIElement> = elements.iter().map(|e| &*e.0).collect();
    CFArray::from_objects(&items)
}

/// The element under a screen point (points, §1).
pub(crate) fn at_position(system: &Ax, x: i32, y: i32) -> std::result::Result<Option<Ax>, AXError> {
    let mut out: *const AXUIElement = std::ptr::null();
    #[allow(clippy::cast_precision_loss)]
    // SAFETY: `out` is a valid out-pointer; on success it holds a +1 reference.
    let err = unsafe {
        system
            .0
            .copy_element_at_position(x as f32, y as f32, NonNull::from(&mut out))
    };
    if err == AXError::Success {
        // SAFETY: as in `attribute`.
        Ok(NonNull::new(out.cast_mut()).map(|ptr| Ax(unsafe { CFRetained::from_raw(ptr) })))
    } else if err == AXError::NoValue || err == AXError::CannotComplete {
        Ok(None)
    } else {
        Err(err)
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreate(source: *const c_void) -> *mut c_void;
    fn CGEventGetLocation(event: *mut c_void) -> CGPoint;
}

/// The pointer in AX coordinates: a null `CGEvent` carries the current
/// location, in points from the top-left of the main display.
pub(crate) fn pointer() -> Result<(i32, i32)> {
    // SAFETY: a null source is allowed; the event is released below.
    let event = unsafe { CGEventCreate(std::ptr::null()) };
    let Some(event) = NonNull::new(event) else {
        return Err(Error::internal("CGEventCreate returned no event"));
    };
    // SAFETY: a valid event.
    let point = unsafe { CGEventGetLocation(event.as_ptr()) };
    // SAFETY: the +1 reference from a Create function, released here.
    drop(unsafe { CFRetained::from_raw(event.cast::<CFType>()) });
    #[allow(clippy::cast_possible_truncation)]
    Ok((point.x.floor() as i32, point.y.floor() as i32))
}

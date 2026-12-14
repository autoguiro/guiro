//! The UIA client that lives on the COM thread: one `CUIAutomation8`, a
//! tree walker and the cache requests that read a whole level of the tree in
//! one cross-process call (platform-notes.md, Windows).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc;

use guiro_core::{Error, ErrorCode, EventKind, Handle, Node, Result, Role, Source};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    AutomationElementMode_Full, CUIAutomation8, HeadingLevel_None, IUIAutomation,
    IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationTreeWalker, TreeScope,
    TreeScope_Children, TreeScope_Element, UIA_AutomationIdPropertyId,
    UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_FullDescriptionPropertyId,
    UIA_HasKeyboardFocusPropertyId, UIA_HeadingLevelPropertyId, UIA_HelpTextPropertyId,
    UIA_IsDialogPropertyId, UIA_IsEnabledPropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId, UIA_IsGridItemPatternAvailablePropertyId,
    UIA_IsInvokePatternAvailablePropertyId, UIA_IsKeyboardFocusablePropertyId,
    UIA_IsOffscreenPropertyId, UIA_IsPasswordPropertyId,
    UIA_IsRangeValuePatternAvailablePropertyId, UIA_IsScrollItemPatternAvailablePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId, UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId, UIA_LegacyIAccessibleDefaultActionPropertyId,
    UIA_LegacyIAccessibleNamePropertyId, UIA_LegacyIAccessibleRolePropertyId,
    UIA_LegacyIAccessibleStatePropertyId, UIA_LegacyIAccessibleValuePropertyId, UIA_NamePropertyId,
    UIA_NativeWindowHandlePropertyId, UIA_PROPERTY_ID, UIA_ProcessIdPropertyId,
    UIA_RangeValueIsReadOnlyPropertyId, UIA_RangeValueValuePropertyId, UIA_RuntimeIdPropertyId,
    UIA_SelectionItemIsSelectedPropertyId, UIA_ToggleToggleStatePropertyId,
    UIA_ValueIsReadOnlyPropertyId, UIA_ValueValuePropertyId, UIA_WindowIsModalPropertyId,
};

use crate::com::{Element, Variant, com_error, is_null};
use crate::events::{self, Raw};
use crate::map::{self, Props};
use crate::process;

/// Every property `map::Props` reads (§1 and the patterns behind §4).
const PROPERTIES: &[UIA_PROPERTY_ID] = &[
    UIA_RuntimeIdPropertyId,
    UIA_ControlTypePropertyId,
    UIA_NamePropertyId,
    UIA_HelpTextPropertyId,
    UIA_FullDescriptionPropertyId,
    UIA_AutomationIdPropertyId,
    UIA_ClassNamePropertyId,
    UIA_ProcessIdPropertyId,
    UIA_NativeWindowHandlePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_IsKeyboardFocusablePropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_IsDialogPropertyId,
    UIA_WindowIsModalPropertyId,
    UIA_IsPasswordPropertyId,
    UIA_HeadingLevelPropertyId,
    UIA_IsInvokePatternAvailablePropertyId,
    UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId,
    UIA_IsRangeValuePatternAvailablePropertyId,
    UIA_IsScrollItemPatternAvailablePropertyId,
    UIA_IsGridItemPatternAvailablePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_ValueValuePropertyId,
    UIA_ValueIsReadOnlyPropertyId,
    UIA_RangeValueValuePropertyId,
    UIA_RangeValueIsReadOnlyPropertyId,
    UIA_LegacyIAccessibleNamePropertyId,
    UIA_LegacyIAccessibleValuePropertyId,
    UIA_LegacyIAccessibleRolePropertyId,
    UIA_LegacyIAccessibleStatePropertyId,
    UIA_LegacyIAccessibleDefaultActionPropertyId,
];

/// What a provider handle carries for an element (§8 `Handle::data`).
#[derive(Clone)]
pub(crate) struct Elem {
    pub element: Element,
    pub pid: Option<u32>,
}

/// One top-level window and the application it belongs to.
pub(crate) struct TopLevel {
    pub element: IUIAutomationElement,
    pub props: Props,
    /// The process the user sees as the application: the window's own, or
    /// for a UWP frame the process of the app inside it.
    pub app_pid: u32,
}

pub(crate) struct Uia {
    pub automation: IUIAutomation,
    pub root: IUIAutomationElement,
    walker: IUIAutomationTreeWalker,
    /// The element and its children, every property: one call reads a level.
    level: IUIAutomationCacheRequest,
    /// The element alone, every property.
    one: IUIAutomationCacheRequest,
    /// Only the children, no properties: counts them (§1 `child_count`).
    count: IUIAutomationCacheRequest,
    /// Integrity level of this process (`None`: unknown).
    pub ours: Option<u32>,
    names: RefCell<HashMap<u32, Option<String>>>,
    elevated: RefCell<HashMap<u32, Option<&'static str>>>,
    pub subscribed: RefCell<HashSet<EventKind>>,
    pub events: mpsc::Sender<Raw>,
}

impl Uia {
    /// `raw_view`: walk the RawView (`tree --all`) instead of the ControlView.
    pub fn new(raw_view: bool, events: mpsc::Sender<Raw>) -> Result<Self> {
        // SAFETY: COM is initialized (MTA) on this thread by `ComThread`.
        unsafe {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                    .map_err(fail("creating CUIAutomation8"))?;
            let condition = if raw_view {
                automation.RawViewCondition()
            } else {
                automation.ControlViewCondition()
            }
            .map_err(fail("the tree view condition"))?;
            let walker = automation
                .CreateTreeWalker(&condition)
                .map_err(fail("the tree walker"))?;
            let request = |scope: TreeScope, with_properties: bool| -> Result<_> {
                let request = automation
                    .CreateCacheRequest()
                    .map_err(fail("a cache request"))?;
                request
                    .SetTreeScope(scope)
                    .map_err(fail("the cache scope"))?;
                request
                    .SetTreeFilter(&condition)
                    .map_err(fail("the cache filter"))?;
                request
                    .SetAutomationElementMode(AutomationElementMode_Full)
                    .map_err(fail("the cache mode"))?;
                if with_properties {
                    for &property in PROPERTIES {
                        // A property this Windows does not know yet (older
                        // than the one `IsDialog` came with) stays unread.
                        let _ = request.AddProperty(property);
                    }
                }
                Ok(request)
            };
            let level = request(TreeScope(TreeScope_Element.0 | TreeScope_Children.0), true)?;
            let one = request(TreeScope_Element, true)?;
            let count = request(TreeScope_Children, false)?;
            let root = automation
                .GetRootElementBuildCache(&one)
                .map_err(fail("the desktop element"))?;
            Ok(Self {
                automation,
                root,
                walker,
                level,
                one,
                count,
                ours: process::integrity(None),
                names: RefCell::new(HashMap::new()),
                elevated: RefCell::new(HashMap::new()),
                subscribed: RefCell::new(HashSet::new()),
                events,
            })
        }
    }

    /// Executable stem of `pid`, cached for the provider's lifetime.
    pub fn app_name(&self, pid: u32) -> Option<String> {
        self.names
            .borrow_mut()
            .entry(pid)
            .or_insert_with(|| process::exe_name(pid))
            .clone()
    }

    /// The integrity level of `pid` when it is above ours (UIPI), cached.
    fn elevation(&self, pid: u32) -> Option<&'static str> {
        *self
            .elevated
            .borrow_mut()
            .entry(pid)
            .or_insert_with(|| process::elevated_above_us(pid, self.ours))
    }

    /// `permission_denied` when UIPI keeps `pid` from us (platform-notes).
    pub fn check_readable(&self, pid: u32) -> Result<()> {
        match self.elevation(pid) {
            None => Ok(()),
            Some(level) => {
                let name = self
                    .app_name(pid)
                    .unwrap_or_else(|| "the application".to_owned());
                let ours = process::level_name(self.ours.unwrap_or(process::MEDIUM));
                Err(Error::new(
                    ErrorCode::PermissionDenied,
                    format!(
                        "{name} (pid {pid}) runs at {level} integrity and guiro at {ours}: \
                         Windows does not let it read that application"
                    ),
                )
                .with_fix(process::ELEVATION_FIX))
            }
        }
    }

    /// Applications in z-order of their first window: processes with
    /// top-level windows in UIA, then those UIA leaves out because they run
    /// above us (Task Manager without admin rights) — listed from Win32, so
    /// that reading them answers `permission_denied` instead of `not_found`.
    pub fn apps(&self) -> Result<Vec<(u32, Node)>> {
        let windows = self.top_level()?;
        let mut apps: Vec<(u32, Node)> = group(&windows)
            .into_iter()
            .map(|(pid, list)| {
                let title = list
                    .iter()
                    .find_map(|window| kept(window.props.name.clone()));
                (pid, self.app_node(pid, title, list.len()))
            })
            .collect();
        let mut hidden: Vec<(u32, Vec<String>)> = Vec::new();
        for (pid, title) in process::visible_windows() {
            let known = windows.iter().any(|window| window.props.pid == Some(pid))
                || apps.iter().any(|(app, _)| *app == pid);
            if known || self.elevation(pid).is_none() {
                continue;
            }
            match hidden.iter_mut().find(|(app, _)| *app == pid) {
                Some((_, titles)) => titles.push(title),
                None => hidden.push((pid, vec![title])),
            }
        }
        for (pid, titles) in hidden {
            let node = self.app_node(pid, titles.first().cloned(), titles.len());
            apps.push((pid, node));
        }
        Ok(apps)
    }

    /// Top-level windows in z-order, each with the application it belongs to.
    pub fn top_level(&self) -> Result<Vec<TopLevel>> {
        // SAFETY: UIA calls on the COM thread with live objects.
        let root = unsafe { self.root.BuildUpdatedCache(&self.level) }
            .map_err(|err| com_error("the desktop", &err))?;
        let mut out = Vec::new();
        for element in cached_children(&root)? {
            let props = match self.props(&element) {
                Ok(props) => props,
                Err(err) if err.code == ErrorCode::Stale => continue,
                Err(err) => return Err(err),
            };
            let Some(pid) = props.pid else { continue };
            let app_pid = if self.app_name(pid).as_deref() == Some("ApplicationFrameHost") {
                // SAFETY: reading the cached window handle.
                let hwnd = unsafe { element.CachedNativeWindowHandle() }.unwrap_or_default();
                if hwnd.is_invalid() {
                    pid
                } else {
                    process::uwp_app(hwnd, pid).unwrap_or(pid)
                }
            } else {
                pid
            };
            out.push(TopLevel {
                element,
                props,
                app_pid,
            });
        }
        Ok(out)
    }

    /// The application node for a process (§2 `application`): the
    /// executable name, the title of its first window, and its pid.
    fn app_node(&self, pid: u32, title: Option<String>, windows: usize) -> Node {
        let mut node = Node::new(Role::Application, Source::A11y);
        node.app = self.app_name(pid);
        node.name = node.app.clone().or_else(|| title.clone());
        node.description = title;
        node.pid = Some(pid);
        node.child_count = windows;
        node
    }

    /// Children of `element` in the walker's view, each as (handle, node).
    /// An element that dies while it is read is left out (batch 02 task 6).
    pub fn children(&self, element: &IUIAutomationElement) -> Result<Vec<(Handle, Node)>> {
        // SAFETY: UIA calls on the COM thread with live objects.
        let parent = unsafe { element.BuildUpdatedCache(&self.level) }
            .map_err(|err| com_error("reading an element", &err))?;
        let mut out = Vec::new();
        for child in cached_children(&parent)? {
            match self.entry(child) {
                Ok(pair) => out.push(pair),
                Err(err) if err.code == ErrorCode::Stale => {}
                Err(err) => return Err(err),
            }
        }
        Ok(out)
    }

    /// Re-reads one element (§4: state is read, not remembered).
    pub fn refresh(&self, element: &IUIAutomationElement) -> Result<(Handle, Node)> {
        // SAFETY: UIA call on the COM thread with a live object.
        let fresh = unsafe { element.BuildUpdatedCache(&self.one) }
            .map_err(|err| com_error("reading an element", &err))?;
        self.entry(fresh)
    }

    /// Re-reads one element with its raw properties (which patterns it has),
    /// for an action (batch 12).
    pub fn fresh(&self, element: &IUIAutomationElement) -> Result<(Props, Node)> {
        // SAFETY: UIA call on the COM thread with a live object.
        let fresh = unsafe { element.BuildUpdatedCache(&self.one) }
            .map_err(|err| com_error("reading an element", &err))?;
        let props = self.props(&fresh)?;
        let count = self.child_count(&fresh)?;
        let app = props.pid.and_then(|pid| self.app_name(pid));
        let node = map::node(&props, app, count);
        Ok((props, node))
    }

    /// An element whose properties are cached → handle and node; the child
    /// count costs one more call.
    pub fn entry(&self, element: IUIAutomationElement) -> Result<(Handle, Node)> {
        let props = self.props(&element)?;
        let count = self.child_count(&element)?;
        let app = props.pid.and_then(|pid| self.app_name(pid));
        let node = map::node(&props, app, count);
        Ok((self.handle(element, &props), node))
    }

    pub fn handle(&self, element: IUIAutomationElement, props: &Props) -> Handle {
        let key = runtime_key(&element).unwrap_or_else(|| {
            // An element without a RuntimeId is rare (UIA requires one); the
            // pointer keeps it addressable for this process at least.
            format!("uia:@{:p}", windows::core::Interface::as_raw(&element))
        });
        Handle::with_data(
            key,
            std::sync::Arc::new(Elem {
                element: Element(element),
                pid: props.pid,
            }),
        )
    }

    fn child_count(&self, element: &IUIAutomationElement) -> Result<usize> {
        // SAFETY: UIA call on the COM thread with a live object.
        let counted = unsafe { element.BuildUpdatedCache(&self.count) }
            .map_err(|err| com_error("counting children", &err))?;
        Ok(cached_children(&counted)?.len())
    }

    /// The parent in the walker's view; `None` at the desktop.
    pub fn parent(&self, element: &IUIAutomationElement) -> Result<Option<IUIAutomationElement>> {
        // SAFETY: UIA calls on the COM thread with live objects.
        unsafe {
            match self.walker.GetParentElementBuildCache(element, &self.one) {
                Ok(parent) => {
                    let top = self
                        .automation
                        .CompareElements(&parent, &self.root)
                        .map_err(|err| com_error("comparing elements", &err))?;
                    Ok((!top.as_bool()).then_some(parent))
                }
                Err(err) if is_null(&err) => Ok(None),
                Err(err) => Err(com_error("reading the parent", &err)),
            }
        }
    }

    /// The top-level window an element is drawn in (`screenshot <selector>`):
    /// the nearest ancestor with a window handle, then its root.
    pub fn root_window(&self, element: &IUIAutomationElement) -> Result<Option<HWND>> {
        let mut current = element.clone();
        for _ in 0..64 {
            // SAFETY: UIA calls on the COM thread with live objects.
            let hwnd = unsafe { current.CurrentNativeWindowHandle() }.unwrap_or_default();
            if !hwnd.is_invalid() {
                // SAFETY: a lookup by handle.
                let root = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                        hwnd,
                        windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
                    )
                };
                return Ok(Some(if root.is_invalid() { hwnd } else { root }));
            }
            // SAFETY: as above.
            match unsafe { self.walker.GetParentElement(&current) } {
                Ok(parent) => current = parent,
                Err(err) if is_null(&err) => return Ok(None),
                Err(err) => return Err(com_error("reading the parent", &err)),
            }
        }
        Ok(None)
    }

    /// The application pid a top-level window belongs to (see [`TopLevel`]).
    pub fn app_of_window(&self, element: &IUIAutomationElement) -> Result<u32> {
        // SAFETY: UIA call on the COM thread with a live object.
        let element = &unsafe { element.BuildUpdatedCache(&self.one) }
            .map_err(|err| com_error("reading a window", &err))?;
        let props = self.props(element)?;
        let pid = props
            .pid
            .ok_or_else(|| Error::stale("the window has no process"))?;
        if self.app_name(pid).as_deref() == Some("ApplicationFrameHost") {
            // SAFETY: reading the cached window handle.
            let hwnd: HWND = unsafe { element.CachedNativeWindowHandle() }.unwrap_or_default();
            if !hwnd.is_invalid() {
                return Ok(process::uwp_app(hwnd, pid).unwrap_or(pid));
            }
        }
        Ok(pid)
    }

    /// Reads the cached properties of `element` into [`Props`].
    pub fn props(&self, element: &IUIAutomationElement) -> Result<Props> {
        let get = |property: UIA_PROPERTY_ID| -> Result<Variant> {
            // SAFETY: the property was cached by the request this element
            // came from.
            unsafe { element.GetCachedPropertyValue(property) }
                .map(Variant)
                .map_err(|err| com_error("reading a property", &err))
        };
        let text = |property| -> Result<Option<String>> { Ok(get(property)?.string()) };
        let flag = |property| -> Result<bool> { Ok(get(property)?.bool().unwrap_or(false)) };
        let number = |property| -> Result<Option<i32>> { Ok(get(property)?.i32()) };
        let unsigned = |property| -> Result<Option<u32>> {
            Ok(number(property)?.and_then(|value| u32::try_from(value).ok()))
        };

        // SAFETY: cached getter on a cached element.
        let rect = unsafe { element.CachedBoundingRectangle() }.ok();
        Ok(Props {
            control_type: number(UIA_ControlTypePropertyId)?.unwrap_or(0),
            name: text(UIA_NamePropertyId)?,
            help_text: text(UIA_HelpTextPropertyId)?,
            full_description: text(UIA_FullDescriptionPropertyId)?,
            automation_id: text(UIA_AutomationIdPropertyId)?,
            class_name: text(UIA_ClassNamePropertyId)?,
            pid: unsigned(UIA_ProcessIdPropertyId)?,
            bounds: rect.and_then(|rect| map::bounds(rect.left, rect.top, rect.right, rect.bottom)),
            enabled: flag(UIA_IsEnabledPropertyId)?,
            offscreen: flag(UIA_IsOffscreenPropertyId)?,
            keyboard_focusable: flag(UIA_IsKeyboardFocusablePropertyId)?,
            has_focus: flag(UIA_HasKeyboardFocusPropertyId)?,
            is_dialog: flag(UIA_IsDialogPropertyId)?,
            modal: flag(UIA_WindowIsModalPropertyId)?,
            password: flag(UIA_IsPasswordPropertyId)?,
            heading: number(UIA_HeadingLevelPropertyId)?
                .is_some_and(|level| level != HeadingLevel_None.0),
            invoke: flag(UIA_IsInvokePatternAvailablePropertyId)?,
            toggle: flag(UIA_IsTogglePatternAvailablePropertyId)?,
            expand_collapse: flag(UIA_IsExpandCollapsePatternAvailablePropertyId)?,
            selection_item: flag(UIA_IsSelectionItemPatternAvailablePropertyId)?,
            value: flag(UIA_IsValuePatternAvailablePropertyId)?,
            range_value: flag(UIA_IsRangeValuePatternAvailablePropertyId)?,
            scroll_item: flag(UIA_IsScrollItemPatternAvailablePropertyId)?,
            grid_item: flag(UIA_IsGridItemPatternAvailablePropertyId)?,
            toggle_state: number(UIA_ToggleToggleStatePropertyId)?,
            expand_state: number(UIA_ExpandCollapseExpandCollapseStatePropertyId)?,
            selected: flag(UIA_SelectionItemIsSelectedPropertyId)?,
            value_text: text(UIA_ValueValuePropertyId)?,
            value_read_only: flag(UIA_ValueIsReadOnlyPropertyId)?,
            range_number: get(UIA_RangeValueValuePropertyId)?.f64(),
            range_read_only: flag(UIA_RangeValueIsReadOnlyPropertyId)?,
            legacy_name: text(UIA_LegacyIAccessibleNamePropertyId)?,
            legacy_value: text(UIA_LegacyIAccessibleValuePropertyId)?,
            legacy_role: unsigned(UIA_LegacyIAccessibleRolePropertyId)?,
            legacy_state: unsigned(UIA_LegacyIAccessibleStatePropertyId)?,
            legacy_default_action: text(UIA_LegacyIAccessibleDefaultActionPropertyId)?,
        })
    }

    /// Adds `kinds` to what the event handlers deliver (`events.rs`).
    pub fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        for kind in kinds {
            if self.subscribed.borrow().contains(kind) {
                continue;
            }
            events::register(self, *kind)?;
            self.subscribed.borrow_mut().insert(*kind);
        }
        Ok(())
    }
}

/// Top-level windows grouped into applications, in the z-order of each
/// application's first window.
fn group(windows: &[TopLevel]) -> Vec<(u32, Vec<&TopLevel>)> {
    let mut apps: Vec<(u32, Vec<&TopLevel>)> = Vec::new();
    for window in windows {
        match apps.iter_mut().find(|(pid, _)| *pid == window.app_pid) {
            Some((_, list)) => list.push(window),
            None => apps.push((window.app_pid, vec![window])),
        }
    }
    apps
}

fn kept(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.is_empty())
}

fn fail(what: &'static str) -> impl Fn(windows::core::Error) -> Error {
    move |err| com_error(what, &err)
}

/// `UIA_RuntimeIdPropertyId` as a handle key: unique among live elements and
/// the same between calls (§8).
fn runtime_key(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: the runtime id is in every cache request (`PROPERTIES`).
    let ids = Variant(unsafe { element.GetCachedPropertyValue(UIA_RuntimeIdPropertyId) }.ok()?)
        .i32_array()?;
    let parts: Vec<String> = ids.iter().map(ToString::to_string).collect();
    Some(format!("uia:{}", parts.join(".")))
}

/// The cached children of an element built with a `Children` scope; none is
/// an empty list, not an error.
fn cached_children(element: &IUIAutomationElement) -> Result<Vec<IUIAutomationElement>> {
    // SAFETY: UIA calls on the COM thread with live objects.
    unsafe {
        let array = match element.GetCachedChildren() {
            Ok(array) => array,
            Err(err) if is_null(&err) => return Ok(Vec::new()),
            Err(err) => return Err(com_error("reading children", &err)),
        };
        let len = array
            .Length()
            .map_err(|err| com_error("reading children", &err))?;
        let mut out = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
        for index in 0..len {
            out.push(
                array
                    .GetElement(index)
                    .map_err(|err| com_error("reading a child", &err))?,
            );
        }
        Ok(out)
    }
}

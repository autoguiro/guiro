//! UIA event handlers (`watch`, `wait`). UIA calls them on threads of its
//! own; they only pass the element on through a channel. Registering and
//! removing them happens on the COM thread, never inside a handler
//! (platform-notes.md, Windows).

use std::sync::mpsc::Sender;

use hangui_core::{EventKind, Result};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationFocusChangedEventHandler,
    IUIAutomationFocusChangedEventHandler_Impl, IUIAutomationPropertyChangedEventHandler,
    IUIAutomationPropertyChangedEventHandler_Impl, IUIAutomationStructureChangedEventHandler,
    IUIAutomationStructureChangedEventHandler_Impl, StructureChangeType, TreeScope_Subtree,
    UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId, UIA_NamePropertyId, UIA_PROPERTY_ID,
    UIA_SelectionItemIsSelectedPropertyId, UIA_ToggleToggleStatePropertyId,
};
use windows::core::{Ref, implement};

use crate::com::{Element, com_error};
use crate::uia::Uia;

/// What a handler saw, before the element is re-read on the COM thread.
pub(crate) struct Raw {
    pub kind: EventKind,
    pub detail: Option<String>,
    pub element: Element,
}

/// State properties `watch` reports, with the §1 state each one moves.
const STATE_PROPERTIES: [(UIA_PROPERTY_ID, &str); 5] = [
    (UIA_IsEnabledPropertyId, "enabled"),
    (UIA_ToggleToggleStatePropertyId, "checked"),
    (UIA_ExpandCollapseExpandCollapseStatePropertyId, "expanded"),
    (UIA_SelectionItemIsSelectedPropertyId, "selected"),
    (UIA_IsOffscreenPropertyId, "offscreen"),
];

/// Registers the handler for one kind; focus is process-wide, the others
/// watch the whole desktop subtree.
pub(crate) fn register(uia: &Uia, kind: EventKind) -> Result<()> {
    let tx = uia.events.clone();
    let none: Option<&IUIAutomationCacheRequest> = None;
    // SAFETY: UIA calls on the COM thread; the handlers are COM objects that
    // UIA keeps until `RemoveAllEventHandlers`.
    let added = unsafe {
        match kind {
            EventKind::Focus => {
                let handler: IUIAutomationFocusChangedEventHandler = Focus(tx).into();
                uia.automation.AddFocusChangedEventHandler(none, &handler)
            }
            EventKind::Children => {
                let handler: IUIAutomationStructureChangedEventHandler = Structure(tx).into();
                uia.automation.AddStructureChangedEventHandler(
                    &uia.root,
                    TreeScope_Subtree,
                    none,
                    &handler,
                )
            }
            EventKind::Name | EventKind::State => {
                let properties: Vec<UIA_PROPERTY_ID> = if kind == EventKind::Name {
                    vec![UIA_NamePropertyId]
                } else {
                    STATE_PROPERTIES.iter().map(|(id, _)| *id).collect()
                };
                let handler: IUIAutomationPropertyChangedEventHandler = Property(tx).into();
                uia.automation.AddPropertyChangedEventHandlerNativeArray(
                    &uia.root,
                    TreeScope_Subtree,
                    none,
                    &handler,
                    &properties,
                )
            }
        }
    };
    added.map_err(|err| com_error(&format!("subscribing to {kind} events"), &err))
}

fn send(
    tx: &Sender<Raw>,
    kind: EventKind,
    detail: Option<String>,
    sender: &Ref<'_, IUIAutomationElement>,
) {
    if let Ok(element) = sender.ok() {
        let _ = tx.send(Raw {
            kind,
            detail,
            element: Element(element.clone()),
        });
    }
}

#[implement(IUIAutomationFocusChangedEventHandler)]
struct Focus(Sender<Raw>);

impl IUIAutomationFocusChangedEventHandler_Impl for Focus_Impl {
    fn HandleFocusChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
    ) -> windows::core::Result<()> {
        send(&self.0, EventKind::Focus, None, &sender);
        Ok(())
    }
}

#[implement(IUIAutomationStructureChangedEventHandler)]
struct Structure(Sender<Raw>);

impl IUIAutomationStructureChangedEventHandler_Impl for Structure_Impl {
    fn HandleStructureChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        change: StructureChangeType,
        _runtime_id: *const SAFEARRAY,
    ) -> windows::core::Result<()> {
        let detail = match change.0 {
            0 | 3 => "added",
            1 | 4 => "removed",
            5 => "reordered",
            _ => "invalidated",
        };
        send(
            &self.0,
            EventKind::Children,
            Some(detail.to_owned()),
            &sender,
        );
        Ok(())
    }
}

#[implement(IUIAutomationPropertyChangedEventHandler)]
struct Property(Sender<Raw>);

impl IUIAutomationPropertyChangedEventHandler_Impl for Property_Impl {
    fn HandlePropertyChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        property: UIA_PROPERTY_ID,
        _value: &VARIANT,
    ) -> windows::core::Result<()> {
        let (kind, detail) = if property == UIA_NamePropertyId {
            (EventKind::Name, "name")
        } else {
            let state = STATE_PROPERTIES
                .iter()
                .find(|(id, _)| *id == property)
                .map_or("state", |(_, name)| *name);
            (EventKind::State, state)
        };
        send(&self.0, kind, Some(detail.to_owned()), &sender);
        Ok(())
    }
}

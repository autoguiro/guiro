//! COM plumbing: the dedicated MTA thread every UIA call runs on, and the
//! small wrappers that make UIA objects usable from Rust.

use std::sync::mpsc;
use std::thread;

use hangui_core::{Error, ErrorCode, Result};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_POINTER, RPC_E_DISCONNECTED};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, SAFEARRAY,
};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Variant::{
    VARENUM, VARIANT, VT_ARRAY, VT_BOOL, VT_BSTR, VT_I2, VT_I4, VT_INT, VT_R4, VT_R8, VT_UI4,
    VariantClear,
};
use windows::Win32::UI::Accessibility::{IUIAutomationElement, UIA_E_ELEMENTNOTAVAILABLE};

/// A UIA element that may cross threads.
///
/// SAFETY: the UIA client objects (`CUIAutomation8` and everything it hands
/// out) are free-threaded, and this process always has a multithreaded
/// apartment — [`ComThread`] keeps one open for the provider's lifetime — so
/// a thread that never initialized COM is an implicit member of it and may
/// `AddRef`/`Release` these objects. Calls into UIA itself are made on the
/// COM thread only.
#[derive(Clone)]
pub(crate) struct Element(pub IUIAutomationElement);

impl Element {
    /// The element itself. A method rather than `.0` in closures: a closure
    /// that names `.0` captures the non-`Send` field instead of the wrapper.
    pub fn get(&self) -> &IUIAutomationElement {
        &self.0
    }
}

unsafe impl Send for Element {}
unsafe impl Sync for Element {}

type Job<S> = Box<dyn FnOnce(&S) + Send>;

/// The thread that owns the COM apartment and the UIA client `S`.
///
/// Every call is a job run there, so a caller thread that initialized COM
/// differently (an STA in a future GUI) cannot break UIA, and UIA event
/// handlers are added and removed outside the threads UIA calls them on
/// (platform-notes.md, Windows).
pub(crate) struct ComThread<S> {
    jobs: mpsc::Sender<Job<S>>,
}

impl<S: 'static> ComThread<S> {
    /// Starts the thread and builds the state on it with `init`; `fini` runs
    /// there when the last sender is gone, before COM is closed.
    pub fn start(
        name: &str,
        init: impl FnOnce() -> Result<S> + Send + 'static,
        fini: impl FnOnce(&S) + Send + 'static,
    ) -> Result<Self> {
        let (jobs, inbox) = mpsc::channel::<Job<S>>();
        let (ready, started) = mpsc::sync_channel::<Result<()>>(1);
        thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                // SAFETY: plain COM initialization of this thread; balanced by
                // `CoUninitialize` below.
                let init_com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                if let Err(err) = init_com.ok() {
                    let _ = ready.send(Err(com_error("starting COM", &err)));
                    return;
                }
                match init() {
                    Ok(state) => {
                        let _ = ready.send(Ok(()));
                        for job in inbox {
                            job(&state);
                        }
                        fini(&state);
                    }
                    Err(err) => {
                        let _ = ready.send(Err(err));
                    }
                }
                // SAFETY: the state that held COM objects is dropped above.
                unsafe { CoUninitialize() };
            })
            .map_err(|err| Error::internal(format!("starting the UIA thread: {err}")))?;
        started
            .recv()
            .map_err(|_| Error::internal("the UIA thread ended while starting"))??;
        Ok(Self { jobs })
    }

    /// Runs `job` on the COM thread and waits for its result.
    pub fn run<R: Send + 'static>(
        &self,
        job: impl FnOnce(&S) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.jobs
            .send(Box::new(move |state| {
                let _ = reply.send(job(state));
            }))
            .map_err(|_| Error::internal("the UIA thread is gone"))?;
        answer
            .recv()
            .map_err(|_| Error::internal("the UIA thread ended during a call"))?
    }
}

/// A `VARIANT` that is cleared when dropped.
pub(crate) struct Variant(pub VARIANT);

impl Drop for Variant {
    fn drop(&mut self) {
        // SAFETY: the variant was filled by UIA and is owned here.
        let _ = unsafe { VariantClear(&raw mut self.0) };
    }
}

impl Variant {
    fn vt(&self) -> VARENUM {
        // SAFETY: `vt` is valid in every variant except a `DECIMAL`, which
        // stores its own tag in the same place.
        unsafe { self.0.Anonymous.Anonymous.vt }
    }

    pub fn string(&self) -> Option<String> {
        (self.vt() == VT_BSTR).then(|| {
            // SAFETY: the tag says the union holds a BSTR.
            unsafe { self.0.Anonymous.Anonymous.Anonymous.bstrVal.to_string() }
        })
    }

    pub fn bool(&self) -> Option<bool> {
        // SAFETY: the tag says the union holds a VARIANT_BOOL.
        (self.vt() == VT_BOOL)
            .then(|| unsafe { self.0.Anonymous.Anonymous.Anonymous.boolVal.as_bool() })
    }

    pub fn i32(&self) -> Option<i32> {
        let value = &self.0;
        // SAFETY: each arm reads the member the tag names.
        unsafe {
            match self.vt() {
                VT_I4 | VT_INT => Some(value.Anonymous.Anonymous.Anonymous.lVal),
                VT_I2 => Some(i32::from(value.Anonymous.Anonymous.Anonymous.iVal)),
                VT_UI4 => i32::try_from(value.Anonymous.Anonymous.Anonymous.ulVal).ok(),
                _ => None,
            }
        }
    }

    pub fn f64(&self) -> Option<f64> {
        let value = &self.0;
        // SAFETY: each arm reads the member the tag names.
        unsafe {
            match self.vt() {
                VT_R8 => Some(value.Anonymous.Anonymous.Anonymous.dblVal),
                VT_R4 => Some(f64::from(value.Anonymous.Anonymous.Anonymous.fltVal)),
                _ => self.i32().map(f64::from),
            }
        }
    }

    /// A `VT_ARRAY | VT_I4` (`RuntimeId`).
    pub fn i32_array(&self) -> Option<Vec<i32>> {
        if self.vt() != VARENUM(VT_ARRAY.0 | VT_I4.0) {
            return None;
        }
        // SAFETY: the tag says the union holds a SAFEARRAY of i32.
        let array = unsafe { self.0.Anonymous.Anonymous.Anonymous.parray };
        int_array(array)
    }
}

/// Copies a one-dimensional SAFEARRAY of `i32` out; the array stays owned by
/// the caller.
pub(crate) fn int_array(array: *const SAFEARRAY) -> Option<Vec<i32>> {
    if array.is_null() {
        return None;
    }
    // SAFETY: `array` is a valid one-dimensional SAFEARRAY of i32 (UIA's
    // runtime ids); the data pointer is used only between Access/Unaccess.
    unsafe {
        let upper = SafeArrayGetUBound(array, 1).ok()?;
        let lower = (*array).rgsabound[0].lLbound;
        let len = usize::try_from(upper - lower + 1).ok()?;
        let mut data = std::ptr::null_mut();
        SafeArrayAccessData(array, &raw mut data).ok()?;
        let values = std::slice::from_raw_parts(data.cast::<i32>(), len).to_vec();
        let _ = SafeArrayUnaccessData(array);
        Some(values)
    }
}

/// True for the "no such object" answer UIA gives for a missing parent,
/// child or pattern: `S_OK` with a null pointer, which `windows` reports as
/// an error with a success code. An empty result, not a failure.
pub(crate) fn is_null(err: &windows::core::Error) -> bool {
    err.code().is_ok() || err.code() == E_POINTER
}

/// §6 error for a failed UIA call. An element that is gone is `stale`; a
/// process the OS will not let us talk to is `permission_denied`.
pub(crate) fn com_error(what: &str, err: &windows::core::Error) -> Error {
    let code = err.code();
    // HRESULT bit patterns, compared as unsigned.
    #[allow(clippy::cast_sign_loss)]
    let raw = code.0 as u32;
    let gone = raw == UIA_E_ELEMENTNOTAVAILABLE
        || code == RPC_E_DISCONNECTED
        // RPC_S_SERVER_UNAVAILABLE and RPC_S_CALL_FAILED as HRESULTs: the
        // process that owned the element has exited.
        || raw == 0x8007_06BA
        || raw == 0x8007_06BE;
    let message = format!("{what}: {} (0x{raw:08X})", err.message().trim());
    if gone {
        Error::stale(message)
    } else if code == E_ACCESSDENIED {
        Error::new(ErrorCode::PermissionDenied, message).with_fix(crate::process::ELEVATION_FIX)
    } else {
        Error::internal(message)
    }
}

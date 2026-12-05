//! `hangui a11y status|enable`: `org.a11y.Status.IsEnabled` on the session
//! bus (platform-notes.md, «Включение доступности в тулкитах»).

use atspi::AtspiError;
use atspi::connection::{read_session_accessibility, set_session_accessibility};
use hangui_core::{Error, Result};
use tokio::runtime::{Builder, Runtime};

fn runtime() -> Result<Runtime> {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| Error::internal(format!("cannot start the runtime: {err}")))
}

/// Reads the flag. Most toolkits read it only at startup, so an application
/// started before `enable` has to be restarted.
pub fn status() -> Result<bool> {
    runtime()?
        .block_on(read_session_accessibility())
        .map_err(map_error)
}

/// Sets `IsEnabled` and answers with the value that is now in place.
pub fn enable() -> Result<bool> {
    let runtime = runtime()?;
    runtime
        .block_on(set_session_accessibility(true))
        .map_err(map_error)?;
    runtime
        .block_on(read_session_accessibility())
        .map_err(map_error)
}

fn map_error(err: AtspiError) -> Error {
    let text = err.to_string();
    if [
        "ServiceUnknown",
        "NameHasNoOwner",
        "UnknownObject",
        "UnknownProperty",
    ]
    .iter()
    .any(|marker| text.contains(marker))
    {
        return Error::unsupported("org.a11y.Status is not on this session bus").with_fix(
            "the desktop normally provides it (GNOME, KDE). Without it GTK4 still \
             publishes its tree, and Qt needs QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1 \
             before the application starts",
        );
    }
    crate::bus::bus_error(err)
}

//! `hangui doctor` on Linux (batch 02 task 5): is the accessibility bus there,
//! is accessibility on, which session is this, and which visible windows have
//! no tree at all.

use std::sync::Arc;

use hangui_core::{Check, CheckStatus};

use crate::a11y;
use crate::bus::{Bus, Session};
use crate::x11;

/// Runs every check. `app` narrows the report to one application (§5
/// `hangui doctor [<app>]`).
#[must_use]
pub fn checks(app: Option<&str>) -> Vec<Check> {
    let mut out = vec![session_bus(), session_type(), user()];
    out.extend(compositor_fds());
    // Batch 06: which input path and which capture this session has.
    out.extend(crate::desktop::checks());
    match Bus::connect() {
        Ok(bus) => {
            out.push(Check {
                name: "accessibility_bus".to_owned(),
                status: CheckStatus::Ok,
                detail: Some("org.a11y.Bus answered and the registry is reachable".to_owned()),
                fix: None,
            });
            out.push(a11y_enabled());
            out.extend(applications(&bus, app));
        }
        Err(err) => out.push(Check {
            name: "accessibility_bus".to_owned(),
            status: CheckStatus::Missing,
            detail: Some(err.message),
            fix: err.fix,
        }),
    }
    out
}

fn session_bus() -> Check {
    let (status, detail, fix) = match std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        Ok(address) => (CheckStatus::Ok, Some(address), None),
        Err(_) => (
            CheckStatus::Warning,
            Some("DBUS_SESSION_BUS_ADDRESS is not set".to_owned()),
            Some(
                "export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus \
                 (needed when running over SSH or from a service)"
                    .to_owned(),
            ),
        ),
    };
    Check {
        name: "session_bus".to_owned(),
        status,
        detail,
        fix,
    }
}

fn session_type() -> Check {
    let session = Session::detect();
    let detail = match session {
        Session::X11 => "x11: screen coordinates and pointer position are available",
        Session::Wayland => {
            "wayland: no global coordinates, `inspect --at` and `watch --hover` \
             need X11 or work off `--focused`"
        }
        Session::Unknown => {
            "unknown (no XDG_SESSION_TYPE, WAYLAND_DISPLAY or DISPLAY): treated as wayland"
        }
    };
    Check {
        name: "session_type".to_owned(),
        // Coordinates decide what `inspect --at` can do, not whether the tree
        // is readable, so an unknown session is a warning, not a failure.
        status: if session == Session::Unknown {
            CheckStatus::Warning
        } else {
            CheckStatus::Ok
        },
        detail: Some(detail.to_owned()),
        fix: None,
    }
}

/// The tree of an application is only visible to a process of the same user
/// in the same session (platform-notes.md, «Доступ к AT-SPI»).
fn user() -> Check {
    let name = "process_user".to_owned();
    let Some(own) = own_uid() else {
        return Check {
            name,
            status: CheckStatus::Ok,
            detail: Some("cannot tell which user this process runs as".to_owned()),
            fix: None,
        };
    };
    let Some(gui) = gui_uid() else {
        return Check {
            name,
            status: CheckStatus::Ok,
            detail: Some(format!("uid {own}; no XDG_RUNTIME_DIR to compare with")),
            fix: None,
        };
    };
    if own == gui {
        return Check {
            name,
            status: CheckStatus::Ok,
            detail: Some(format!("uid {own}, same as the graphical session")),
            fix: None,
        };
    }
    Check {
        name,
        status: CheckStatus::Missing,
        detail: Some(format!(
            "this process is uid {own}, the graphical session is uid {gui}"
        )),
        fix: Some(
            "run hangui as the user of the graphical session: elements of another \
             user's session are on another accessibility bus"
                .to_owned(),
        ),
    }
}

/// Desktop shells whose fd count `compositor_fds` watches, by `comm`.
const COMPOSITORS: [&str; 9] = [
    "cinnamon",
    "gnome-shell",
    "kwin_wayland",
    "kwin_x11",
    "mutter",
    "muffin",
    "xfwm4",
    "marco",
    "openbox",
];

/// The desktop shell's open fds against its soft limit. An application with
/// the at-spi2-atk bridge (Cinnamon is one) keeps 3 pidfds for every AT-SPI
/// client that ever opened a peer-to-peer connection to it; at the limit the
/// compositor stops accepting clients and AT-SPI calls hang (PROGRESS.md,
/// «Стенды», 2026-12-11). No line when no shell of this user is found.
fn compositor_fds() -> Option<Check> {
    let own = own_uid()?;
    let (pid, name) = std::fs::read_dir("/proc")
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .find_map(|pid| {
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            let comm = comm.trim();
            let name = COMPOSITORS.iter().find(|known| **known == comm)?;
            (proc_uid(&pid.to_string())? == own).then_some((pid, *name))
        })?;
    let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).ok()?;
    let fds = std::fs::read_dir(format!("/proc/{pid}/fd")).ok()?;
    let (mut open, mut pidfds) = (0_u64, 0_u64);
    for fd in fds.flatten() {
        open += 1;
        if std::fs::read_link(fd.path())
            .is_ok_and(|target| target.as_os_str() == "anon_inode:[pidfd]")
        {
            pidfds += 1;
        }
    }
    Some(fds_check(name, pid, open, soft_fd_limit(&limits), pidfds))
}

/// The real uid of `/proc/<pid>` (`self` for this process).
fn proc_uid(pid: &str) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find(|line| line.starts_with("Uid:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// The soft limit from `/proc/<pid>/limits`; `None` when unlimited or unreadable.
fn soft_fd_limit(limits: &str) -> Option<u64> {
    let line = limits
        .lines()
        .find(|line| line.starts_with("Max open files"))?;
    line.split_whitespace().nth(3)?.parse().ok()
}

/// A warning from 80 % of the soft limit on.
fn fds_check(name: &str, pid: u32, open: u64, limit: Option<u64>, pidfds: u64) -> Check {
    let detail = match limit {
        Some(limit) => format!("{name} (pid {pid}): {open} of {limit} open fds, {pidfds} pidfd"),
        None => format!("{name} (pid {pid}): {open} open fds, {pidfds} pidfd, no limit"),
    };
    let near = limit.is_some_and(|limit| open * 100 >= limit * 80);
    Check {
        name: "compositor_fds".to_owned(),
        status: if near {
            CheckStatus::Warning
        } else {
            CheckStatus::Ok
        },
        detail: Some(detail),
        fix: near.then(|| {
            format!(
                "{name} is close to its fd limit: at the limit it stops accepting clients and \
                 accessibility calls hang. Restart the desktop shell (Cinnamon: Alt+F2, r) or log \
                 in again; on Wayland a restart also restarts Xwayland and closes every X11 window"
            )
        }),
    }
}

fn own_uid() -> Option<u32> {
    proc_uid("self")
}

fn gui_uid() -> Option<u32> {
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok()?;
    runtime.rsplit('/').next()?.parse().ok()
}

fn a11y_enabled() -> Check {
    match a11y::status() {
        Ok(true) => Check {
            name: "accessibility_enabled".to_owned(),
            status: CheckStatus::Ok,
            detail: Some("org.a11y.Status.IsEnabled = true".to_owned()),
            fix: None,
        },
        Ok(false) => Check {
            name: "accessibility_enabled".to_owned(),
            status: CheckStatus::Warning,
            detail: Some(
                "org.a11y.Status.IsEnabled = false: toolkits that check it do not publish a tree"
                    .to_owned(),
            ),
            fix: Some(
                "`hangui a11y enable`, then restart the application: most toolkits read \
                 the flag only at startup"
                    .to_owned(),
            ),
        },
        Err(err) => Check {
            name: "accessibility_enabled".to_owned(),
            status: CheckStatus::Warning,
            detail: Some(format!("org.a11y.Status is not available: {err}")),
            fix: Some(
                "GTK4 publishes its tree without the flag; for Qt set \
                 QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1 before starting the application"
                    .to_owned(),
            ),
        },
    }
}

/// Per-application rungs (D10): what the tree gives, and which windows are
/// there but have no tree at all — the kesl-gui case (batch 00).
fn applications(bus: &Arc<Bus>, app: Option<&str>) -> Vec<Check> {
    let provider = crate::provider::AtSpiProvider::from_bus(bus.clone());
    let mut out = Vec::new();
    let apps = match hangui_core::Provider::apps(&provider) {
        Ok(apps) => apps,
        Err(err) => {
            return vec![Check {
                name: "applications".to_owned(),
                status: CheckStatus::Missing,
                detail: Some(err.message),
                fix: err.fix,
            }];
        }
    };

    let pids: Vec<u32> = apps.iter().filter_map(|(_, node)| node.pid).collect();
    if let Some(wanted) = app {
        let found = apps.iter().any(|(_, node)| {
            node.name
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(wanted) || name.contains(wanted))
        });
        out.push(Check {
            name: format!("app:{wanted}"),
            status: if found {
                CheckStatus::Ok
            } else {
                CheckStatus::Missing
            },
            detail: Some(if found {
                "a11y: the application has a tree on the accessibility bus".to_owned()
            } else {
                "a11y: no tree on the accessibility bus (the probe and vision lines say what else there is)"
                    .to_owned()
            }),
            fix: if found {
                None
            } else {
                Some(
                    "start it with `hangui launch -- <cmd>` to inject a probe, or check \
                     `hangui doctor` output below for a window without a tree"
                        .to_owned(),
                )
            },
        });
    } else {
        out.push(Check {
            name: "applications".to_owned(),
            status: if apps.is_empty() {
                CheckStatus::Warning
            } else {
                CheckStatus::Ok
            },
            detail: Some(format!(
                "{} on the accessibility bus: {}",
                apps.len(),
                apps.iter()
                    .filter_map(|(_, node)| node.name.as_deref())
                    .take(8)
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            fix: None,
        });
    }

    out.extend(windows_without_tree(&pids, app));
    out
}

/// X11 windows whose process publishes no AT-SPI tree: «окно есть, дерева
/// нет» (batch 00 — kesl-gui ships a Qt built without the bridge).
fn windows_without_tree(pids: &[u32], app: Option<&str>) -> Vec<Check> {
    let windows = match x11::windows() {
        Some(windows) => windows,
        None => {
            return vec![Check {
                name: "x11_windows".to_owned(),
                status: CheckStatus::Ok,
                detail: Some(
                    "no X11 connection (no $DISPLAY or no libxcb): a window whose process \
                     publishes no tree cannot be seen, only AT-SPI applications are listed"
                        .to_owned(),
                ),
                fix: None,
            }];
        }
    };
    let own = std::process::id();
    let orphans: Vec<&x11::XWindow> = windows
        .iter()
        .filter(|window| window.pid != own && !pids.contains(&window.pid))
        .filter(|window| {
            app.is_none_or(|wanted| {
                window.name.to_lowercase().contains(&wanted.to_lowercase())
                    || window.class.to_lowercase().contains(&wanted.to_lowercase())
            })
        })
        .collect();

    if orphans.is_empty() {
        return vec![Check {
            name: "x11_windows".to_owned(),
            status: CheckStatus::Ok,
            detail: Some(format!(
                "{} X11 top-level window(s), all of them have an accessibility tree",
                windows.len()
            )),
            fix: None,
        }];
    }
    orphans
        .into_iter()
        .map(|window| Check {
            name: "window_without_tree".to_owned(),
            status: CheckStatus::Warning,
            detail: Some(format!(
                "{} (pid {}, window {:#x}): the window is there, the accessibility tree is not",
                if window.name.is_empty() {
                    &window.class
                } else {
                    &window.name
                },
                window.pid,
                window.id
            )),
            fix: Some(
                "the toolkit publishes no AT-SPI tree (a Qt built without the bridge, or \
                 accessibility is off): use `hangui launch --probe auto -- <cmd>` for the \
                 in-process probe, or read the window from its pixels: \
                 `hangui tree --source vision 'application[pid=\"<pid>\"]'`"
                    .to_owned(),
            ),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: &str = "Limit                     Soft Limit           Hard Limit           Units     \n\
        Max cpu time              unlimited            unlimited            seconds   \n\
        Max open files            1024                 524288               files     \n";

    #[test]
    fn the_soft_limit_is_read_from_proc_limits() {
        assert_eq!(soft_fd_limit(LIMITS), Some(1024));
        assert_eq!(
            soft_fd_limit(
                "Max open files            unlimited            unlimited            files"
            ),
            None
        );
        assert_eq!(
            soft_fd_limit("Max cpu time unlimited unlimited seconds"),
            None
        );
    }

    #[test]
    fn a_compositor_past_80_percent_of_its_limit_is_a_warning_with_a_fix() {
        let check = fds_check("cinnamon", 120_238, 966, Some(1024), 904);
        assert_eq!(check.name, "compositor_fds");
        assert_eq!(check.status, CheckStatus::Warning);
        assert_eq!(
            check.detail.as_deref(),
            Some("cinnamon (pid 120238): 966 of 1024 open fds, 904 pidfd")
        );
        assert!(check.fix.is_some_and(|fix| fix.contains("Alt+F2")));
    }

    #[test]
    fn a_compositor_below_80_percent_or_without_a_limit_is_ok() {
        let check = fds_check("cinnamon", 1, 819, Some(1024), 0);
        assert_eq!(check.status, CheckStatus::Ok);
        assert!(check.fix.is_none());
        assert_eq!(
            fds_check("cinnamon", 1, 820, Some(1024), 0).status,
            CheckStatus::Warning
        );
        assert_eq!(
            fds_check("gnome-shell", 1, 5000, None, 0).status,
            CheckStatus::Ok
        );
    }
}

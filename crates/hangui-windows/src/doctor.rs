//! `hangui doctor` on Windows (§5, D10): UI Automation, DPI awareness, this
//! process's integrity level and the elevated windows it cannot read (UIPI).

use hangui_core::{Check, CheckStatus, ErrorCode, Provider};

use crate::process;
use crate::provider::UiaProvider;

fn check(name: &str, status: CheckStatus, detail: String, fix: Option<&str>) -> Check {
    Check {
        name: name.to_owned(),
        status,
        detail: Some(detail),
        fix: fix.map(str::to_owned),
    }
}

/// Every check; with `app`, also whether that application can be read.
#[must_use]
pub fn checks(app: Option<&str>) -> Vec<Check> {
    let mut out = Vec::new();
    let provider = match UiaProvider::connect(false) {
        Ok(provider) => {
            out.push(check(
                "uia",
                CheckStatus::Ok,
                "CUIAutomation8 on a COM MTA thread".to_owned(),
                None,
            ));
            Some(provider)
        }
        Err(err) => {
            out.push(check(
                "uia",
                CheckStatus::Missing,
                err.message,
                Some("UI Automation is part of Windows; check that UIAutomationCore.dll is intact (`sfc /scannow`)"),
            ));
            None
        }
    };

    out.push(if process::is_per_monitor_v2() {
        check(
            "dpi_awareness",
            CheckStatus::Ok,
            "per-monitor v2: bounds and --at are physical pixels".to_owned(),
            None,
        )
    } else {
        check(
            "dpi_awareness",
            CheckStatus::Warning,
            "not per-monitor v2: coordinates on a scaled monitor may be off".to_owned(),
            Some("report this: hangui declares per-monitor v2 at start"),
        )
    });

    let ours = process::integrity(None);
    let level = ours.map_or("unknown", process::level_name);
    let elevated = ours.is_some_and(|rid| rid >= process::HIGH);
    out.push(check(
        "integrity",
        CheckStatus::Ok,
        if elevated {
            format!("{level}: every window on this desktop can be read")
        } else {
            format!("{level}: windows of elevated applications cannot be read (UIPI)")
        },
        None,
    ));

    let Some(provider) = provider else {
        return out;
    };
    let apps = match provider.apps() {
        Ok(apps) => apps,
        Err(err) => {
            out.push(Check {
                name: "applications".to_owned(),
                status: CheckStatus::Missing,
                detail: Some(err.message),
                fix: err.fix,
            });
            return out;
        }
    };

    // Which applications refuse us: the same check `children` makes.
    let mut denied = Vec::new();
    for (handle, node) in &apps {
        if let Err(err) = provider.children(handle)
            && err.code == ErrorCode::PermissionDenied
        {
            denied.push((node, err));
        }
    }

    if let Some(wanted) = app {
        let wanted_lower = wanted.to_lowercase();
        let found: Vec<_> = apps
            .iter()
            .filter(|(_, node)| {
                [node.name.as_deref(), node.description.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|text| text.to_lowercase().contains(&wanted_lower))
            })
            .collect();
        let refused = found.iter().find_map(|(_, node)| {
            denied
                .iter()
                .find(|(other, _)| other.pid == node.pid)
                .map(|(_, err)| err)
        });
        out.push(match (found.first(), refused) {
            (None, _) => check(
                &format!("app:{wanted}"),
                CheckStatus::Missing,
                "a11y: no application with that executable name or window title".to_owned(),
                Some("start it, then `hangui apps` lists what is there"),
            ),
            (Some(_), Some(err)) => check(
                &format!("app:{wanted}"),
                CheckStatus::Missing,
                format!("a11y: {}", err.message),
                err.fix.as_deref(),
            ),
            (Some((_, node)), None) => check(
                &format!("app:{wanted}"),
                CheckStatus::Ok,
                format!(
                    "a11y: UIA tree, {} window(s); probe and vision arrive with batches 12 and 07",
                    node.child_count
                ),
                None,
            ),
        });
    } else {
        out.push(check(
            "applications",
            if apps.is_empty() {
                CheckStatus::Warning
            } else {
                CheckStatus::Ok
            },
            format!("{} with top-level windows", apps.len()),
            None,
        ));
        out.push(if denied.is_empty() {
            check(
                "elevated_windows",
                CheckStatus::Ok,
                "none that hangui cannot read".to_owned(),
                None,
            )
        } else {
            let names: Vec<String> = denied
                .iter()
                .map(|(node, _)| {
                    format!(
                        "{} (pid {})",
                        node.name.as_deref().unwrap_or("?"),
                        node.pid.unwrap_or(0)
                    )
                })
                .collect();
            check(
                "elevated_windows",
                CheckStatus::Warning,
                format!("cannot be read (UIPI): {}", names.join(", ")),
                Some(process::ELEVATION_FIX),
            )
        });
    }
    out
}

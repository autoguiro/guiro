//! Which Qt an executable runs on (batch 05 task 3): its `DT_NEEDED` names
//! `libQt5Core.so.5`, `DT_RPATH`/`DT_RUNPATH` (or the system directories) say
//! which file that is, and the file says the version — by its name
//! (`libQt5Core.so.5.9.5`) or by the build string inside it
//! (`Qt 5.9.5 (x86_64-little_endian-lp64 shared …)`).

use std::path::{Path, PathBuf};

use guiro_core::{Error, Result};

use crate::elf::read_dynamic;

/// What the executable turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detected {
    /// Not an ELF binary: a launcher script, most likely.
    NotElf,
    /// An ELF binary that does not link QtCore itself.
    NotQt,
    Qt(QtInfo),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QtInfo {
    /// 5 or 6, from the library name.
    pub major: u32,
    /// `5.9.5`; `None` when the library was not found or says nothing.
    pub version: Option<String>,
    /// The QtCore the executable loads.
    pub core: Option<PathBuf>,
    /// Whether that Qt carries the AT-SPI bridge (`org.a11y.atspi` in the
    /// xcb platform code); `None` when there was nothing to look into.
    pub atspi_bridge: Option<bool>,
}

impl QtInfo {
    /// `(major, minor)` of the version.
    #[must_use]
    pub fn minor(&self) -> Option<(u32, u32)> {
        let version = self.version.as_deref()?;
        let mut parts = version.split('.');
        Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
    }
}

/// Looks at `exe` (a path to the binary) and the QtCore it links.
pub fn detect_qt(exe: &Path) -> Result<Detected> {
    let bytes = std::fs::read(exe)
        .map_err(|err| Error::not_found(format!("cannot read {}: {err}", exe.display())))?;
    if let Some(pe) = crate::pe::read_pe(&bytes)? {
        return Ok(detect_pe(exe, &pe));
    }
    if let Some(macho) = crate::macho::read_macho(&bytes)? {
        return Ok(detect_macho(exe, &macho));
    }
    let Some(info) = read_dynamic(&bytes)? else {
        return Ok(Detected::NotElf);
    };
    let Some((major, lib)) = info.needed.iter().find_map(|lib| {
        [(5, "libQt5Core.so"), (6, "libQt6Core.so")]
            .into_iter()
            .find(|(_, prefix)| lib.starts_with(prefix))
            .map(|(major, _)| (major, lib.clone()))
    }) else {
        return Ok(Detected::NotQt);
    };

    let origin = origin_of(exe);
    let expand = |dir: &String| PathBuf::from(dir.replace("$ORIGIN", &origin.to_string_lossy()));
    // ld.so order: DT_RPATH (only without DT_RUNPATH), LD_LIBRARY_PATH,
    // DT_RUNPATH, then the system directories.
    let mut dirs: Vec<PathBuf> = Vec::new();
    if info.runpath.is_empty() {
        dirs.extend(info.rpath.iter().map(expand));
    }
    if let Ok(paths) = std::env::var("LD_LIBRARY_PATH") {
        dirs.extend(
            paths
                .split(':')
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
        );
    }
    dirs.extend(info.runpath.iter().map(expand));
    dirs.extend(SYSTEM_DIRS.iter().map(PathBuf::from));

    let core = dirs
        .iter()
        .map(|dir| dir.join(&lib))
        .find(|path| path.is_file());
    let version = core.as_deref().and_then(version_of);
    let atspi_bridge = core.as_deref().and_then(|core| atspi_bridge(core, major));
    Ok(Detected::Qt(QtInfo {
        major,
        version,
        core,
        atspi_bridge,
    }))
}

/// A Windows executable (batch 12): `Qt5Core.dll` among its imports, found
/// where the loader looks for it — the executable's directory, then `PATH` —
/// and its version from the build string inside (as on Linux). A debug Qt
/// (`Qt5Cored.dll`) counts too. There is no AT-SPI bridge on Windows.
fn detect_pe(exe: &Path, pe: &crate::pe::PeInfo) -> Detected {
    let Some((major, lib)) = pe.imports.iter().find_map(|dll| {
        let lower = dll.to_ascii_lowercase();
        [(5, "qt5core"), (6, "qt6core")]
            .into_iter()
            .find(|(_, stem)| lower == format!("{stem}.dll") || lower == format!("{stem}d.dll"))
            .map(|(major, _)| (major, dll.clone()))
    }) else {
        return Detected::NotQt;
    };
    let mut dirs = vec![origin_of(exe)];
    if let Some(paths) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&paths));
    }
    let core = dirs
        .iter()
        .map(|dir| dir.join(&lib))
        .find(|path| path.is_file());
    let version = core
        .as_deref()
        .and_then(|core| build_string_version(&std::fs::read(core).ok()?));
    Detected::Qt(QtInfo {
        major,
        version,
        core,
        atspi_bridge: None,
    })
}

/// A Mach-O executable (batch 14): `QtCore.framework/Versions/5/QtCore` (or
/// `libQt5Core.5.dylib`) among its libraries, `@rpath`, `@executable_path`
/// and `@loader_path` expanded the way dyld does for the main executable,
/// and the version from the build string inside QtCore. No AT-SPI on macOS.
fn detect_macho(exe: &Path, info: &crate::macho::MachInfo) -> Detected {
    let Some((major, lib)) = info.dylibs.iter().find_map(|lib| {
        [
            (5, "QtCore.framework/Versions/5/QtCore"),
            (6, "QtCore.framework/Versions/A/QtCore"),
            (5, "libQt5Core.5.dylib"),
            (6, "libQt6Core.6.dylib"),
        ]
        .into_iter()
        .find(|(_, tail)| lib.ends_with(tail))
        .map(|(major, _)| (major, lib.clone()))
    }) else {
        return Detected::NotQt;
    };
    let origin = origin_of(exe);
    let here = |path: &str| {
        PathBuf::from(
            path.replace("@executable_path", &origin.to_string_lossy())
                .replace("@loader_path", &origin.to_string_lossy()),
        )
    };
    let candidates: Vec<PathBuf> = match lib.strip_prefix("@rpath/") {
        Some(rest) => info
            .rpaths
            .iter()
            .map(|rpath| here(rpath).join(rest))
            .collect(),
        None => vec![here(&lib)],
    };
    let core = candidates.into_iter().find(|path| path.is_file());
    let version = core
        .as_deref()
        .and_then(|core| build_string_version(&std::fs::read(core).ok()?));
    Detected::Qt(QtInfo {
        major,
        version,
        core,
        atspi_bridge: None,
    })
}

/// Why `DYLD_INSERT_LIBRARIES` cannot reach `exe` (batch 14): the hardened
/// runtime or a restricted signature, or System Integrity Protection over
/// system paths. `None` for a binary dyld will insert a probe into, and for
/// anything that is not a Mach-O file.
#[must_use]
pub fn injection_blocker(exe: &Path) -> Option<String> {
    let shown = exe.display().to_string();
    if ["/System/", "/usr/", "/bin/", "/sbin/"]
        .iter()
        .any(|root| shown.starts_with(root))
    {
        return Some(format!(
            "{shown} is under System Integrity Protection: dyld ignores \
             DYLD_INSERT_LIBRARIES for it"
        ));
    }
    let bytes = std::fs::read(exe).ok()?;
    let info = crate::macho::read_macho(&bytes).ok()??;
    info.injection_blocker()
        .map(|why| format!("{shown}: {why}"))
}

/// `$ORIGIN`: the directory of the executable, links resolved (ld.so).
fn origin_of(exe: &Path) -> PathBuf {
    #[cfg(unix)]
    let real = exe.canonicalize().unwrap_or_else(|_| exe.to_path_buf());
    #[cfg(not(unix))]
    let real = exe.to_path_buf();
    real.parent().map(Path::to_path_buf).unwrap_or_default()
}

const SYSTEM_DIRS: &[&str] = &[
    "/lib/x86_64-linux-gnu",
    "/usr/lib/x86_64-linux-gnu",
    "/lib/aarch64-linux-gnu",
    "/usr/lib/aarch64-linux-gnu",
    "/lib64",
    "/usr/lib64",
    "/lib",
    "/usr/lib",
    "/usr/local/lib",
];

fn version_of(core: &Path) -> Option<String> {
    // `libQt5Core.so.5` is usually a link to `libQt5Core.so.5.9.5`.
    if let Some(name) = core
        .canonicalize()
        .ok()
        .and_then(|path| path.file_name().map(|n| n.to_string_lossy().into_owned()))
        && let Some((_, version)) = name.split_once(".so.")
        && version.split('.').count() == 3
        && version.split('.').all(|part| part.parse::<u32>().is_ok())
    {
        return Some(version.to_owned());
    }
    build_string_version(&std::fs::read(core).ok()?)
}

/// `Qt 5.9.5 (` — the start of `QLibraryInfo::build()`, a literal in QtCore.
#[must_use]
pub fn build_string_version(bytes: &[u8]) -> Option<String> {
    let mut from = 0;
    while let Some(at) = find(&bytes[from..], b"Qt ") {
        let start = from + at + 3;
        let digits: Vec<u8> = bytes[start..]
            .iter()
            .take_while(|b| b.is_ascii_digit() || **b == b'.')
            .copied()
            .collect();
        let text = String::from_utf8_lossy(&digits).into_owned();
        let after = &bytes[start + digits.len()..];
        if text.split('.').count() == 3
            && text.split('.').all(|part| !part.is_empty())
            && after.starts_with(b" (")
        {
            return Some(text);
        }
        from = start;
    }
    None
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len())
        .position(|window| window == needle)
}

/// The AT-SPI bridge of Qt 5 is linked into the xcb platform code
/// (`libQt5XcbQpa`, or the `libqxcb` plugin of older releases); a Qt built
/// without it (kesl-gui, batch 00) has no `org.a11y.atspi` string there.
/// Qt 6 moved it into QtGui (Qt 6.8.2 on Debian 13: none in
/// `libQt6XcbQpa`, 36 in `libQt6Gui`), so QtGui is looked into for Qt 6 only:
/// for Qt 5 a QtGui without the string says nothing.
fn atspi_bridge(core: &Path, major: u32) -> Option<bool> {
    let dir = core.parent()?;
    let mut candidates = vec![
        dir.join(format!("libQt{major}XcbQpa.so.{major}")),
        dir.join(format!("qt{major}/plugins/platforms/libqxcb.so")),
        dir.join("plugins/platforms/libqxcb.so"),
        dir.join("platforms/libqxcb.so"),
        dir.join("../plugins/platforms/libqxcb.so"),
    ];
    if major >= 6 {
        candidates.insert(0, dir.join(format!("libQt{major}Gui.so.{major}")));
    }
    let mut seen = false;
    for path in candidates.iter().filter(|path| path.is_file()) {
        seen = true;
        if std::fs::read(path).is_ok_and(|bytes| find(&bytes, b"org.a11y.atspi").is_some()) {
            return Some(true);
        }
    }
    seen.then_some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elf::tests::tiny_elf;

    #[test]
    fn the_build_string_gives_the_version() {
        let core = b"\0\0qVersion\0Qt %1\0Qt 5.9.5 (x86_64-little_endian-lp64 shared (dynamic) release build; by GCC 7.3.0)\0";
        assert_eq!(build_string_version(core).as_deref(), Some("5.9.5"));
        assert_eq!(build_string_version(b"Qt 5.15 is great"), None);
    }

    #[test]
    fn a_windows_executable_names_its_qt() {
        let dir = std::env::temp_dir().join(format!("guiro-detect-pe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // On unix the library path comes back canonical (`origin_of`): on macOS
        // the temp dir is under `/var`, a link to `/private/var`.
        #[cfg(unix)]
        let dir = std::fs::canonicalize(&dir).unwrap();
        let app = dir.join("app.exe");
        std::fs::write(
            &app,
            crate::pe::tests::tiny_pe(&["Qt5Core.dll", "KERNEL32.dll"]),
        )
        .unwrap();
        std::fs::write(
            dir.join("Qt5Core.dll"),
            b"MZ...Qt 5.15.2 (x86_64-little_endian-llp64 shared (dynamic) release build; by MSVC 2019)",
        )
        .unwrap();
        let Detected::Qt(info) = detect_qt(&app).unwrap() else {
            panic!("not detected as Qt");
        };
        assert_eq!(info.minor(), Some((5, 15)));
        assert_eq!(info.core, Some(dir.join("Qt5Core.dll")));
        let plain = dir.join("plain.exe");
        std::fs::write(&plain, crate::pe::tests::tiny_pe(&["KERNEL32.dll"])).unwrap();
        assert_eq!(detect_qt(&plain).unwrap(), Detected::NotQt);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mac_executable_finds_its_qt_framework_through_rpath() {
        let dir = std::env::temp_dir().join(format!("guiro-detect-macho-{}", std::process::id()));
        let macos = dir.join("App.app/Contents/MacOS");
        let core = dir.join("App.app/Contents/Frameworks/QtCore.framework/Versions/5");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::create_dir_all(&core).unwrap();
        #[cfg(unix)]
        let (macos, core) = (
            std::fs::canonicalize(&macos).unwrap(),
            std::fs::canonicalize(&core).unwrap(),
        );
        std::fs::write(
            core.join("QtCore"),
            b"\xcf\xfa\xed\xfe...Qt 5.15.2 (x86_64-little_endian-lp64 shared (dynamic) release build; by Clang 12.0.0)",
        )
        .unwrap();
        let app = macos.join("App");
        std::fs::write(
            &app,
            crate::macho::tests::fake(
                &["@rpath/QtCore.framework/Versions/5/QtCore"],
                &["@executable_path/../Frameworks"],
                None,
                "",
            ),
        )
        .unwrap();
        let Detected::Qt(info) = detect_qt(&app).unwrap() else {
            panic!("not detected as Qt");
        };
        assert_eq!(info.minor(), Some((5, 15)));
        assert!(
            info.core
                .is_some_and(|path| path.ends_with("Versions/5/QtCore"))
        );
        assert_eq!(injection_blocker(&app), None);
        let hardened = macos.join("Hardened");
        std::fs::write(
            &hardened,
            crate::macho::tests::fake(&[], &[], Some(crate::macho::CS_RUNTIME), ""),
        )
        .unwrap();
        assert!(injection_blocker(&hardened).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_binary_without_qtcore_is_not_qt() {
        let dir = std::env::temp_dir().join(format!("guiro-detect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("plain");
        std::fs::write(&plain, tiny_elf(&["libc.so.6"], None)).unwrap();
        assert_eq!(detect_qt(&plain).unwrap(), Detected::NotQt);

        let script = dir.join("launcher.sh");
        std::fs::write(&script, "#!/bin/sh\nexec ./kesl-gui\n").unwrap();
        assert_eq!(detect_qt(&script).unwrap(), Detected::NotElf);

        // QtCore through $ORIGIN, version from the file name of the link target.
        let lib = dir.join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("libQt5Core.so.5"), b"Qt 5.9.5 (x86_64 shared)").unwrap();
        std::fs::write(lib.join("libQt5XcbQpa.so.5"), b"no bridge here").unwrap();
        let app = dir.join("app");
        std::fs::write(&app, tiny_elf(&["libQt5Core.so.5"], Some("$ORIGIN/lib"))).unwrap();
        let Detected::Qt(info) = detect_qt(&app).unwrap() else {
            panic!("not detected as Qt");
        };
        assert_eq!(info.major, 5);
        assert_eq!(info.version.as_deref(), Some("5.9.5"));
        assert_eq!(info.minor(), Some((5, 9)));
        assert_eq!(info.atspi_bridge, Some(false));

        // Qt 6 keeps the bridge in QtGui, not in the xcb platform code
        // (kwrite on Debian 13: doctor said "no bridge" next to its tree).
        let lib6 = dir.join("lib6");
        std::fs::create_dir_all(&lib6).unwrap();
        std::fs::write(lib6.join("libQt6Core.so.6"), b"Qt 6.8.2 (x86_64 shared)").unwrap();
        std::fs::write(lib6.join("libQt6XcbQpa.so.6"), b"no bridge here").unwrap();
        std::fs::write(
            lib6.join("libQt6Gui.so.6"),
            b"..org.a11y.atspi.Accessible..",
        )
        .unwrap();
        let app6 = dir.join("app6");
        std::fs::write(&app6, tiny_elf(&["libQt6Core.so.6"], Some("$ORIGIN/lib6"))).unwrap();
        let Detected::Qt(info6) = detect_qt(&app6).unwrap() else {
            panic!("not detected as Qt 6");
        };
        assert_eq!(info6.major, 6);
        assert_eq!(info6.atspi_bridge, Some(true));
        // A Qt 5 QtGui without the string is not taken for "no bridge".
        std::fs::write(lib.join("libQt5Gui.so.5"), b"nothing").unwrap();
        std::fs::remove_file(lib.join("libQt5XcbQpa.so.5")).unwrap();
        let Detected::Qt(info5) = detect_qt(&app).unwrap() else {
            panic!("not detected as Qt 5");
        };
        assert_eq!(info5.atspi_bridge, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

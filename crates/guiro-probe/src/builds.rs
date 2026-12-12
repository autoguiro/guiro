//! Which probe build goes into which application (batch 05 task 3).
//!
//! Builds live in `<dir>/<toolkit>/<major.minor>/libguiro_<toolkit>_probe.so`.
//! Qt exports its symbols with a version per minor release (`Qt_5.15`), so a
//! build made against Qt 5.15 does not load into a Qt 5.9 application at all
//! — the dynamic loader stops the application before `main` (checked in
//! WSL, batch 05). A build made against an older minor release loads into a
//! newer one, and the probe keeps to API and classes whose layout Qt 5 does
//! not change. So the pick is the newest build not newer than the target.

use std::path::{Path, PathBuf};

use guiro_core::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeBuild {
    /// `qt5`.
    pub toolkit: String,
    /// The Qt release the build was made against.
    pub version: (u32, u32),
    pub path: PathBuf,
}

/// Where builds are looked for, in order: `$GUIRO_PROBE_DIR`, `probes/`
/// next to the guiro binary, `<cache>/guiro/<version>/probes` (architecture.md
/// «Поставка»: the release unpacks its embedded probes there, batch 15).
#[must_use]
pub fn probe_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::var_os("GUIRO_PROBE_DIR") {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        dirs.push(dir.join("probes"));
    }
    if let Some(dir) = crate::embedded::dir() {
        dirs.push(dir);
    }
    dirs
}

/// `<cache>` of architecture.md «Поставка»: `GUIRO_CACHE_DIR`, else
/// `%LOCALAPPDATA%`, `~/Library/Caches`, `$XDG_CACHE_HOME` or `~/.cache`.
#[must_use]
pub fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("GUIRO_CACHE_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            cfg!(windows)
                .then(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
                .flatten()
        })
        .or_else(|| {
            cfg!(target_os = "macos")
                .then(|| {
                    std::env::var_os("HOME")
                        .map(|home| PathBuf::from(home).join("Library").join("Caches"))
                })
                .flatten()
        })
        .or_else(|| std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
}

/// The file name of a probe build on this OS.
#[must_use]
pub fn build_file(toolkit: &str) -> String {
    if cfg!(windows) {
        format!("guiro_{toolkit}_probe.dll")
    } else if cfg!(target_os = "macos") {
        format!("libguiro_{toolkit}_probe.dylib")
    } else {
        format!("libguiro_{toolkit}_probe.so")
    }
}

fn builds_in(dir: &Path, toolkit: &str) -> Vec<ProbeBuild> {
    let file = build_file(toolkit);
    let Ok(entries) = std::fs::read_dir(dir.join(toolkit)) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let (major, minor) = name.split_once('.')?;
            let version = (major.parse().ok()?, minor.parse().ok()?);
            let path = entry.path().join(&file);
            path.is_file().then(|| ProbeBuild {
                toolkit: toolkit.to_owned(),
                version,
                path,
            })
        })
        .collect()
}

/// The newest build of the same major release that is not newer than
/// `target`; earlier entries of `builds` win a tie.
#[must_use]
pub fn pick(builds: &[ProbeBuild], target: (u32, u32)) -> Option<&ProbeBuild> {
    builds
        .iter()
        .filter(|build| build.version.0 == target.0 && build.version.1 <= target.1)
        .fold(None, |best: Option<&ProbeBuild>, build| match best {
            Some(best) if best.version >= build.version => Some(best),
            _ => Some(build),
        })
}

/// The build for an application on `toolkit` `target` (`qt5`, `(5, 9)`).
pub fn find_build(toolkit: &str, target: (u32, u32)) -> Result<ProbeBuild> {
    crate::embedded::unpack()?;
    let dirs = probe_dirs();
    let builds: Vec<ProbeBuild> = dirs
        .iter()
        .flat_map(|dir| builds_in(dir, toolkit))
        .collect();
    if let Some(build) = pick(&builds, target) {
        return Ok(build.clone());
    }
    let have: Vec<String> = builds
        .iter()
        .map(|build| {
            format!(
                "{}.{} ({})",
                build.version.0,
                build.version.1,
                build.path.display()
            )
        })
        .collect();
    Err(Error::unsupported(format!(
        "no {toolkit} probe build for Qt {}.{} or older{}",
        target.0,
        target.1,
        if have.is_empty() {
            String::new()
        } else {
            format!("; there are: {}", have.join(", "))
        }
    ))
    .with_fix(format!(
        "build one against that Qt (Linux: probes/qt5/fetch-qt.sh, then probes/qt5/build.sh; \
         Windows: probes/qt5/build.ps1) and put it in $GUIRO_PROBE_DIR/{toolkit}/{}.{}/{}; \
         looked in: {}",
        target.0,
        target.1,
        build_file(toolkit),
        dirs.iter()
            .map(|dir| dir.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(major: u32, minor: u32, dir: &str) -> ProbeBuild {
        ProbeBuild {
            toolkit: "qt5".into(),
            version: (major, minor),
            path: PathBuf::from(dir),
        }
    }

    #[test]
    fn the_newest_build_not_newer_than_the_target() {
        let builds = [
            build(5, 9, "a"),
            build(5, 15, "a"),
            build(5, 12, "b"),
            build(5, 9, "b"),
        ];
        assert_eq!(pick(&builds, (5, 9)).unwrap(), &builds[0]);
        assert_eq!(pick(&builds, (5, 11)).unwrap(), &builds[0]);
        assert_eq!(pick(&builds, (5, 14)).unwrap(), &builds[2]);
        assert_eq!(pick(&builds, (5, 15)).unwrap(), &builds[1]);
        // Older than every build: a newer build would stop the application.
        assert_eq!(pick(&builds, (5, 6)), None);
        assert_eq!(pick(&builds, (6, 2)), None);
    }

    #[test]
    fn builds_are_found_by_directory_layout() {
        let dir = std::env::temp_dir().join(format!("guiro-builds-{}", std::process::id()));
        let lib = dir.join("qt5").join("5.9");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join(build_file("qt5")), b"").unwrap();
        std::fs::create_dir_all(dir.join("qt5").join("notaversion")).unwrap();
        let found = builds_in(&dir, "qt5");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version, (5, 9));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! `config.toml` (§10.5, batch 31): the settings of `guiro serve` and
//! `guiro mcp`, and the access token the clients of `serve` present.
//!
//! The token is only ever in the file of one user. A system-wide file, which
//! every user of the machine can read, may hold everything but the token.

use std::fs::File;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use guiro_core::{Error, ErrorCode, Result};
use serde::Deserialize;

/// Names another directory for the user's file (tests, portable installs).
pub const DIR_VAR: &str = "GUIRO_CONFIG_DIR";

/// The token may come from the environment, which other users cannot read;
/// the command line they can.
pub const TOKEN_VAR: &str = "GUIRO_TOKEN";

const FILE_NAME: &str = "config.toml";

/// The administrator's file. Windows has none: every user may create files in
/// `%ProgramData%`, so one there would not prove who wrote it.
#[cfg(unix)]
const SYSTEM_FILE: &str = "/etc/guiro/config.toml";

/// A config larger than this is not one.
const MAX_SIZE: u64 = 64 * 1024;

const MIN_TOKEN_LEN: usize = 24;
const MIN_TOKEN_VARIETY: usize = 8;

const TEMPLATE: &str = r#"# guiro: settings of `guiro serve` and `guiro mcp`.
# Keep this file to yourself: whoever has the token below can drive every
# application of yours, which is as good as your password.

# The access token of `guiro serve`. Clients send it as
# `Authorization: Bearer <token>`; `guiro token` prints it and
# `guiro token --rotate` replaces it, also for a server that is running.
token = "{token}"

# The port of `guiro serve`; 0 picks a free one.
# port = 7357

# The address to listen on. The connection is plain HTTP: on any address but
# this computer's own, whoever is on the way reads the token and everything
# else, so that takes `insecure_http = true` as well. An SSH tunnel needs
# neither: `ssh -L 7357:127.0.0.1:7357 <this computer>`.
# host = "127.0.0.1"
# insecure_http = false

# Only look at applications: no clicks, typing, launching or recording.
# read_only = false

# More directories a recording may be written to.
# out_dirs = ["/home/me/videos"]
"#;

/// The keys of the file. An unknown one is an error: a misspelt `read_only`
/// must not quietly mean "no".
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Keys {
    token: Option<String>,
    port: Option<u16>,
    host: Option<String>,
    insecure_http: Option<bool>,
    read_only: Option<bool>,
    out_dirs: Vec<PathBuf>,
}

/// What the files say; `None` where they say nothing. No `Debug`: the token.
#[derive(Default)]
pub struct Config {
    pub token: Option<String>,
    pub port: Option<u16>,
    pub host: Option<String>,
    pub insecure_http: bool,
    pub read_only: bool,
    pub out_dirs: Vec<PathBuf>,
}

/// The system's file, then the user's over it. `read_only` of either one
/// holds: a user's file cannot lift what the administrator set.
///
/// # Errors
/// `usage` for a file that does not parse or holds a weak token,
/// `permission_denied` for one that others can read or write.
pub fn load() -> Result<Config> {
    let system = system_keys()?;
    let user = match user_file() {
        Ok(path) => read(&path, Trust::User)?.unwrap_or_default(),
        // No home directory: a service account lives without a file.
        Err(_) => Keys::default(),
    };
    Ok(merge(system, user))
}

#[cfg(unix)]
fn system_keys() -> Result<Keys> {
    Ok(read(Path::new(SYSTEM_FILE), Trust::System)?.unwrap_or_default())
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn system_keys() -> Result<Keys> {
    Ok(Keys::default())
}

fn merge(system: Keys, user: Keys) -> Config {
    let mut out_dirs = system.out_dirs;
    out_dirs.extend(user.out_dirs);
    Config {
        token: user.token,
        port: user.port.or(system.port),
        host: user.host.or(system.host),
        insecure_http: user.insecure_http.or(system.insecure_http).unwrap_or(false),
        read_only: system.read_only.unwrap_or(false) || user.read_only.unwrap_or(false),
        out_dirs,
    }
}

/// Where the user's file is, whether it exists or not.
///
/// # Errors
/// `usage` when the environment names no home directory.
pub fn user_file() -> Result<PathBuf> {
    let dir = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if let Some(dir) = dir(DIR_VAR) {
        return Ok(dir.join(FILE_NAME));
    }
    #[cfg(windows)]
    let base = dir("APPDATA");
    #[cfg(target_os = "macos")]
    let base = dir("HOME").map(|home| home.join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = dir("XDG_CONFIG_HOME").or_else(|| dir("HOME").map(|home| home.join(".config")));
    base.map(|base| base.join("guiro").join(FILE_NAME))
        .ok_or_else(|| {
            Error::usage("there is no home directory to keep the config in")
                .with_fix(format!("set {DIR_VAR} to a directory of yours"))
        })
}

/// Creates the user's file with a new token; an existing one stays as it is.
/// `true` when it was created.
///
/// # Errors
/// What [`user_file`] returns; `permission_denied` in another user's home;
/// the errors of [`load`] for an existing file that is not right.
pub fn init() -> Result<(PathBuf, bool)> {
    let path = user_file()?;
    let created = init_at(&path)?;
    Ok((path, created))
}

fn init_at(path: &Path) -> Result<bool> {
    if read(path, Trust::User)?.is_some() {
        return Ok(false);
    }
    let dir = path.parent().unwrap_or(path);
    make_dir(dir)?;
    let text = TEMPLATE.replace("{token}", &random_token()?);
    match create(path).and_then(|mut file| file.write_all(text.as_bytes())) {
        Ok(()) => Ok(true),
        // Another guiro was faster: its file is as good.
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(err) => Err(cannot_write(path, &err)),
    }
}

/// The user's token; the file or the line is created when there is none.
/// `rotate` replaces it: clients with the old one are refused from then on.
///
/// # Errors
/// As [`init`]; `usage` when the file writes the token in a way that cannot
/// be replaced line by line.
pub fn token(rotate: bool) -> Result<String> {
    token_at(&user_file()?, rotate)
}

fn token_at(path: &Path, rotate: bool) -> Result<String> {
    let created = init_at(path)?;
    let current = read(path, Trust::User)?.and_then(|keys| keys.token);
    if let Some(token) = current
        && (created || !rotate)
    {
        return Ok(token);
    }
    let token = random_token()?;
    let text = read_text(path, Trust::User)?.unwrap_or_default();
    let text = with_token(&text, &token);
    if !parse(path, &text).is_ok_and(|keys| keys.token.as_deref() == Some(&token)) {
        return Err(
            Error::usage(format!("cannot replace the token in {}", path.display()))
                .with_fix("write it on one line of its own: `token = \"…\"`"),
        );
    }
    replace(path, &text)?;
    Ok(token)
}

/// `text` with its `token = …` line replaced, or one added at the top.
/// Comments and the other keys stay.
fn with_token(text: &str, token: &str) -> String {
    let line = format!("token = \"{token}\"");
    let mut found = false;
    let mut lines: Vec<&str> = text
        .lines()
        .map(|old| {
            let is_token = old
                .trim_start()
                .strip_prefix("token")
                .is_some_and(|rest| rest.trim_start().starts_with('='));
            if is_token && !found {
                found = true;
                &line
            } else {
                old
            }
        })
        .collect();
    if !found {
        lines.insert(0, &line);
    }
    lines.join("\n") + "\n"
}

/// The token in the user's file at this moment, `None` when there is no file,
/// no token in it, or a file that [`load`] would refuse. A running server asks
/// at every request, so that a rotated token stops working at once.
#[must_use]
pub fn current_token(path: &Path) -> Option<String> {
    read(path, Trust::User).ok().flatten()?.token
}

/// 192 bits from the OS in hex.
///
/// # Errors
/// `internal` when the OS has no randomness to give.
pub fn random_token() -> Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes)
        .map_err(|err| Error::internal(format!("no randomness for the token: {err}")))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Refuses a token somebody could guess. `origin` says where it came from;
/// the token itself is never repeated.
///
/// # Errors
/// `usage`.
pub fn check_token(token: &str, origin: &str) -> Result<()> {
    let mut seen: Vec<u8> = token.bytes().collect();
    seen.sort_unstable();
    seen.dedup();
    let why = if token.len() < MIN_TOKEN_LEN {
        format!("shorter than {MIN_TOKEN_LEN} characters")
    } else if !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        "not made of visible ASCII characters only".to_owned()
    } else if seen.len() < MIN_TOKEN_VARIETY {
        "the same few characters over and over".to_owned()
    } else {
        return Ok(());
    };
    Err(Error::usage(format!(
        "the token from {origin} is {why}, it can be guessed"
    ))
    .with_fix("`guiro token --rotate` writes a random one into your config and prints it"))
}

// ---- files --------------------------------------------------------------------

/// Whose word a file is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trust {
    /// Of the user guiro runs as, for nobody else to read.
    User,
    /// Of root, for nobody else to write.
    #[cfg_attr(not(unix), allow(dead_code))]
    System,
}

fn read(path: &Path, trust: Trust) -> Result<Option<Keys>> {
    let Some(text) = read_text(path, trust)? else {
        return Ok(None);
    };
    let keys = parse(path, &text)?;
    match (&keys.token, trust) {
        (Some(_), Trust::System) => {
            return Err(Error::usage(format!(
                "{} must not hold a token: every user of this computer can read it",
                path.display()
            ))
            .with_fix(
                "remove the line; `guiro config init` gives each user a token of their own",
            ));
        }
        (Some(token), Trust::User) => check_token(token, &path.display().to_string())?,
        (None, _) => {}
    }
    Ok(Some(keys))
}

fn parse(path: &Path, text: &str) -> Result<Keys> {
    toml::from_str(text).map_err(|err| {
        // Not the error's own text: it quotes the line, which may be the token.
        // Its message still repeats a value of the wrong type.
        let message = match (err.message().find('"'), err.message().rfind('"')) {
            (Some(from), Some(to)) if from < to => {
                format!("{}…{}", &err.message()[..=from], &err.message()[to..])
            }
            _ => err.message().to_owned(),
        };
        let line = err.span().map_or(1, |span| {
            text.bytes()
                .take(span.start)
                .filter(|byte| *byte == b'\n')
                .count()
                + 1
        });
        Error::usage(format!("{} line {line}: {message}", path.display()))
            .with_fix("the keys: `token`, `port`, `host`, `insecure_http`, `read_only`, `out_dirs`")
    })
}

fn read_text(path: &Path, trust: Trust) -> Result<Option<String>> {
    let cannot = |err: &std::io::Error| {
        Error::new(
            ErrorCode::PermissionDenied,
            format!("cannot read {}: {err}", path.display()),
        )
    };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(cannot(&err)),
    };
    // Of the file that is open, not of its name: the two cannot differ.
    trusted(path, &file, trust)?;
    let mut text = String::new();
    file.take(MAX_SIZE + 1)
        .read_to_string(&mut text)
        .map_err(|err| cannot(&err))?;
    // Not cut short: what is lost could be `read_only`.
    if text.len() as u64 > MAX_SIZE {
        return Err(Error::usage(format!(
            "{} is larger than {MAX_SIZE} bytes",
            path.display()
        )));
    }
    Ok(Some(text))
}

#[cfg(unix)]
fn trusted(path: &Path, file: &File, trust: Trust) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = file
        .metadata()
        .map_err(|err| Error::internal(format!("cannot look at {}: {err}", path.display())))?;
    let refuse = |why: &str, fix: String| {
        Err(Error::new(
            ErrorCode::PermissionDenied,
            format!("{} {why}", path.display()),
        )
        .with_fix(fix))
    };
    let shown = path.display();
    match trust {
        Trust::User if meta.uid() != euid() => refuse(
            "belongs to another user",
            format!("`sudo chown $(id -u) '{shown}'`, or remove it"),
        ),
        Trust::User if meta.mode() & 0o077 != 0 => refuse(
            "can be read by other users, and it holds the token",
            format!("`chmod 600 '{shown}'`, then `guiro token --rotate`"),
        ),
        Trust::System if meta.uid() != 0 || meta.mode() & 0o022 != 0 => refuse(
            "can be changed by others than root",
            format!("`sudo chown root '{shown}' && sudo chmod 644 '{shown}'`"),
        ),
        Trust::User | Trust::System => Ok(()),
    }
}

/// On Windows `%APPDATA%` is the user's alone by its access list, which a new
/// file in it inherits.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn trusted(_path: &Path, _file: &File, _trust: Trust) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn euid() -> u32 {
    // SAFETY: takes nothing and cannot fail.
    unsafe { libc::geteuid() }
}

/// The directory of the file. `sudo guiro …` with the caller's `HOME` would
/// leave a file of root's in the caller's home: refused.
#[cfg(unix)]
fn make_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let exists = dir.ancestors().find_map(|dir| std::fs::metadata(dir).ok());
    if exists.is_some_and(|meta| meta.uid() != euid()) {
        return Err(Error::new(
            ErrorCode::PermissionDenied,
            format!("{} is in a directory of another user", dir.display()),
        )
        .with_fix("run it as the user who will use guiro, without `sudo`"));
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|err| cannot_write(dir, &err))
}

#[cfg(not(unix))]
fn make_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|err| cannot_write(dir, &err))
}

/// A new file that only its owner can read.
fn create(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// The whole file at once: a server that reads it meanwhile sees the old text
/// or the new one, never half a token.
fn replace(path: &Path, text: &str) -> Result<()> {
    // A link from a directory of dotfiles stays a link.
    let path = std::fs::canonicalize(path).map_err(|err| cannot_write(path, &err))?;
    let next = path.with_extension(format!("toml.{}", std::process::id()));
    let written = create(&next)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&next, &path));
    written.map_err(|err| {
        let _ = std::fs::remove_file(&next);
        cannot_write(&path, &err)
    })
}

fn cannot_write(path: &Path, err: &std::io::Error) -> Error {
    Error::new(
        ErrorCode::PermissionDenied,
        format!("cannot write {}: {err}", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "0123456789abcdef0123456789abcdef";

    /// A directory of the test's own, removed at the end.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("guiro-config-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn file(&self) -> PathBuf {
            self.0.join("guiro").join(FILE_NAME)
        }
        fn write(&self, text: &str) -> PathBuf {
            let path = self.file();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let _ = std::fs::remove_file(&path);
            create(&path).unwrap().write_all(text.as_bytes()).unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn refused(path: &Path, trust: Trust) -> Error {
        read(path, trust).err().expect("the file is refused")
    }

    #[test]
    fn init_creates_a_private_file_once() {
        let dir = Dir::new("init");
        let path = dir.file();
        assert!(init_at(&path).unwrap());
        let token = read(&path, Trust::User).unwrap().unwrap().token.unwrap();
        assert_eq!(token.len(), 48);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
        }
        // An upgrade runs it again: the token of the clients stays.
        assert!(!init_at(&path).unwrap());
        assert_eq!(token_at(&path, false).unwrap(), token);
    }

    #[test]
    fn the_commented_keys_of_the_template_are_real_ones() {
        let text: String = TEMPLATE
            .replace("{token}", GOOD)
            .lines()
            .map(|line| {
                let key = line.strip_prefix("# ").filter(|rest| {
                    rest.split_once(" = ")
                        .is_some_and(|(key, _)| !key.contains([' ', '`']))
                });
                format!("{}\n", key.unwrap_or(line))
            })
            .collect();
        let keys = parse(Path::new("x"), &text).unwrap();
        assert_eq!(keys.port, Some(7357));
        assert_eq!(keys.host.as_deref(), Some("127.0.0.1"));
        assert_eq!(keys.insecure_http, Some(false));
        assert_eq!(keys.read_only, Some(false));
        assert_eq!(keys.out_dirs.len(), 1);
    }

    #[test]
    fn rotation_replaces_only_the_token() {
        let dir = Dir::new("rotate");
        let path = dir.write(&format!("# mine\n  token = \"{GOOD}\"\nport = 9000\n"));
        let token = token_at(&path, true).unwrap();
        assert_ne!(token, GOOD);
        assert_eq!(current_token(&path).as_deref(), Some(&*token));
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, format!("# mine\ntoken = \"{token}\"\nport = 9000\n"));
        // Nothing but the config is left in the directory.
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn a_file_without_a_token_gets_one() {
        let dir = Dir::new("add");
        let path = dir.write("port = 9000\n");
        let token = token_at(&path, false).unwrap();
        let keys = read(&path, Trust::User).unwrap().unwrap();
        assert_eq!(keys.token, Some(token));
        assert_eq!(keys.port, Some(9000));
    }

    #[test]
    fn weak_tokens_are_refused() {
        for weak in [
            "",
            "secret",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "пароль-пароль-пароль",
        ] {
            let err = check_token(weak, "here").unwrap_err();
            assert_eq!(err.code, ErrorCode::Usage, "{weak}");
            assert!(weak.is_empty() || !err.to_string().contains(weak));
        }
        check_token(GOOD, "here").unwrap();
        check_token(&random_token().unwrap(), "here").unwrap();
    }

    #[test]
    fn mistakes_are_errors_that_do_not_show_the_token() {
        let dir = Dir::new("mistakes");
        for text in [
            format!("token = \"{GOOD}\"\nreadonly = true\n"),
            format!("token = \"{GOOD}\nport = 1\n"),
            format!("token = {GOOD}\n"),
            format!("port = \"{GOOD}\"\n"),
        ] {
            let err = refused(&dir.write(&text), Trust::User);
            assert_eq!(err.code, ErrorCode::Usage);
            assert!(!guiro_core::error_text(&err).contains(GOOD), "{err}");
        }
    }

    #[test]
    fn the_administrator_decides_read_only_and_has_no_token() {
        let keys = |text: &str| parse(Path::new("x"), text).unwrap();
        let merged = merge(
            keys("read_only = true\nport = 1\nhost = \"::1\""),
            keys("read_only = false\nport = 2"),
        );
        assert!(merged.read_only);
        assert_eq!(merged.port, Some(2));
        assert_eq!(merged.host.as_deref(), Some("::1"));
        assert!(!merged.insecure_http);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_others_can_read_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new("modes");
        let path = dir.write(&format!("token = \"{GOOD}\"\n"));
        for mode in [0o644, 0o640, 0o604] {
            std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
            let err = refused(&path, Trust::User);
            assert_eq!(err.code, ErrorCode::PermissionDenied, "{mode:o}");
            assert_eq!(current_token(&path), None);
        }
        // Not root's: no system file, whoever put it there.
        if euid() != 0 {
            std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).unwrap();
            assert_eq!(
                refused(&path, Trust::System).code,
                ErrorCode::PermissionDenied
            );
        }
    }
}

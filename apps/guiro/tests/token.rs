//! Batch 31: the config with the access token, as a user and an installer see
//! it, and where the token must not turn up.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("guiro-home-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn guiro(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("guiro runs")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_guiro"));
        command
            .args(args)
            .env("GUIRO_CONFIG_DIR", &self.0)
            .env_remove("GUIRO_TOKEN");
        command
    }

    fn config(&self) -> PathBuf {
        self.0.join("config.toml")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn line(output: &Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn an_installer_creates_the_token_once_and_the_user_replaces_it() {
    let home = Home::new("init");
    let path = line(&home.guiro(&["config", "path"]));
    assert_eq!(Path::new(&path), home.config());
    assert!(!home.config().exists());

    assert_eq!(
        line(&home.guiro(&["config", "init"])),
        format!("created {path}")
    );
    let token = line(&home.guiro(&["token"]));
    assert_eq!(token.len(), 48);
    // An upgrade.
    assert_eq!(
        line(&home.guiro(&["config", "init"])),
        format!("kept {path}")
    );
    assert_eq!(line(&home.guiro(&["token"])), token);

    let fresh = line(&home.guiro(&["token", "--rotate"]));
    assert_ne!(fresh, token);
    assert_eq!(line(&home.guiro(&["token"])), fresh);
    let text = std::fs::read_to_string(home.config()).unwrap();
    assert!(text.contains(&fresh) && !text.contains(&token), "{text}");
    assert!(text.contains("# read_only = false"), "{text}");
}

#[test]
fn serve_and_mcp_do_not_start_with_a_config_they_do_not_understand() {
    let home = Home::new("typo");
    line(&home.guiro(&["config", "init"]));
    let mut text = std::fs::read_to_string(home.config()).unwrap();
    text.push_str("readonly = true\n");
    std::fs::write(home.config(), text).unwrap();
    for args in [&["serve", "--port", "0"][..], &["mcp"][..]] {
        let output = home.guiro(args);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(stderr.contains("readonly"), "{stderr}");
    }
}

#[test]
fn a_weak_token_is_refused_and_not_repeated() {
    let home = Home::new("weak");
    let output = home
        .command(&["serve", "--port", "0"])
        .env("GUIRO_TOKEN", "hunter2")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let last: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    assert_eq!(last["error"], "usage");
    assert!(!stderr.contains("hunter2"), "{stderr}");
}

/// The token in an application's environment would let it drive all others.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_launched_application_does_not_inherit_the_token() {
    use std::time::{Duration, Instant};
    const TOKEN: &str = "test-0123456789abcdef-0123";

    let home = Home::new("env");
    let shell: &[&str] = if cfg!(windows) {
        &["cmd", "/c", "set GUIRO & ping -n 2 127.0.0.1 >nul"]
    } else {
        &["sh", "-c", "env | grep GUIRO; sleep 1"]
    };
    let mut args = vec![
        "launch",
        "--probe",
        "none",
        "--timeout",
        "100",
        "--format",
        "json",
        "--",
    ];
    args.extend_from_slice(shell);
    let output = home
        .command(&args)
        .env("GUIRO_TOKEN", TOKEN)
        .output()
        .unwrap();
    let launched: Value = serde_json::from_str(&line(&output)).unwrap();
    let log = PathBuf::from(launched["log"].as_str().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let text = loop {
        let text = std::fs::read_to_string(&log).unwrap();
        if text.contains("GUIRO_CONFIG_DIR") {
            break text;
        }
        assert!(Instant::now() < deadline, "{text:?}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(!text.contains("GUIRO_TOKEN"), "{text}");
    assert!(!text.contains(TOKEN), "{text}");
}

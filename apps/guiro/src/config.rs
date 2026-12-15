//! `guiro config` and the token `guiro serve` is started with (batch 31).

use guiro_core::Result;
use guiro_http::config;

use crate::cli::ConfigCommand;

pub fn run(command: &ConfigCommand) -> Result<()> {
    match command {
        ConfigCommand::Init => {
            let (path, created) = config::init()?;
            let what = if created { "created" } else { "kept" };
            println!("{what} {}", path.display());
        }
        ConfigCommand::Path => println!("{}", config::user_file()?.display()),
    }
    Ok(())
}

/// `--token`, else `GUIRO_TOKEN`. The flag stays for the SDKs that pass it.
pub fn serve_token(flag: Option<&str>) -> Option<String> {
    if let Some(token) = flag {
        eprintln!(
            "guiro: warning: `--token` shows the token to every user of this computer; \
             put it in the config (`guiro token`) or in {}",
            config::TOKEN_VAR
        );
        return Some(token.to_owned());
    }
    std::env::var(config::TOKEN_VAR)
        .ok()
        .filter(|token| !token.is_empty())
}

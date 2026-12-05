mod cli;

use std::process::ExitCode;

use clap::Parser;
use serde::Serialize;
use serde_json::json;

use cli::{Cli, Command, Format};
use hangui_core::{
    Action, ActionKind, Error, FixtureProvider, Node, PROTOCOL, Provider, Result, Selector,
    TreeOptions, error_text, find, find_one, json as to_json, node_details, node_line, read_tree,
    tree_text,
};

fn main() -> ExitCode {
    let cli = Cli::parse();
    let format = cli.command.format();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            report(&err, format);
            ExitCode::from(u8::try_from(err.exit_code()).unwrap_or(1))
        }
    }
}

fn report(err: &Error, format: Format) {
    if format == Format::Json
        && let Ok(text) = to_json(err)
    {
        eprintln!("{text}");
    } else {
        eprintln!("{}", error_text(err));
    }
}

fn run(cli: &Cli) -> Result<()> {
    // `version` answers without a provider: an SDK checks it to decide
    // whether a binary it found is usable (§11.6).
    if let Command::Version { format } = &cli.command {
        return version(*format);
    }

    let fixture = match &cli.fixture {
        Some(path) => Some(FixtureProvider::from_file(path)?),
        None => None,
    };
    let provider: &dyn Provider = match &fixture {
        Some(provider) => provider,
        None => return Err(no_provider()),
    };

    match &cli.command {
        Command::Apps { format } => apps(provider, *format),
        Command::Tree {
            selector,
            depth,
            all,
            source,
            format,
        } => tree(
            provider,
            selector.as_deref(),
            &TreeOptions {
                depth: *depth,
                all: *all,
                source: (*source).map(Into::into),
            },
            *format,
        ),
        Command::Find { selector, format } => find_cmd(provider, selector, *format),
        Command::Inspect { selector, format } => inspect(provider, selector, *format),
        Command::Do {
            action,
            selector,
            value,
            no_fallback,
            dry_run,
        } => perform(
            provider,
            action,
            selector,
            value.as_deref(),
            *no_fallback,
            *dry_run,
        ),
        Command::Version { format } => version(*format),
    }
}

fn no_provider() -> Error {
    Error::unsupported(format!(
        "this build has no provider for {}",
        std::env::consts::OS
    ))
    .with_fix("pass --fixture <file.json> to work against a recorded tree")
}

fn apps(provider: &dyn Provider, format: Format) -> Result<()> {
    let apps = provider.apps()?;
    match format {
        Format::Text => {
            for (_, node) in &apps {
                println!("{}", app_line(node));
            }
        }
        Format::Json => {
            let nodes: Vec<&Node> = apps.iter().map(|(_, node)| node).collect();
            println!("{}", to_json(&json!({ "apps": nodes }))?);
        }
    }
    Ok(())
}

fn app_line(node: &Node) -> String {
    let role = node.role.to_string();
    let name = node
        .name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&role);
    match node.pid {
        Some(pid) => format!("{name} (pid {pid})"),
        None => name.to_owned(),
    }
}

fn tree(
    provider: &dyn Provider,
    selector: Option<&str>,
    options: &TreeOptions,
    format: Format,
) -> Result<()> {
    let roots = match selector {
        Some(text) => {
            let parsed = Selector::parse(text)?;
            let matches = find(provider, &parsed)?;
            if matches.is_empty() {
                return Err(
                    Error::not_found(format!("nothing matches {:?}", parsed.input))
                        .with_fix("look at what is there: `hangui tree --all`"),
                );
            }
            matches
                .into_iter()
                .map(|matched| (matched.handle, matched.node))
                .collect()
        }
        None => provider.apps()?,
    };
    let roots: Vec<_> = match options.source {
        Some(wanted) => roots
            .into_iter()
            .filter(|(_, node)| node.source == wanted)
            .collect(),
        None => roots,
    };
    if roots.is_empty() {
        return Err(match options.source {
            Some(wanted) => Error::not_found(format!("no {wanted} tree here"))
                .with_fix("`hangui doctor` says which sources are available"),
            None => Error::not_found("no applications are running"),
        });
    }

    let mut trees = Vec::with_capacity(roots.len());
    for (handle, node) in roots {
        trees.push(read_tree(provider, &handle, node, options)?);
    }

    match format {
        Format::Text => {
            for tree in &trees {
                print!("{}", tree_text(tree));
            }
        }
        Format::Json => {
            // One root is the node itself (§10.3 `tree`); several roots (no
            // selector, or a selector that matched more than once) are an array.
            let body = if trees.len() == 1 {
                json!(&trees[0])
            } else {
                json!(&trees)
            };
            println!("{}", to_json(&body)?);
        }
    }
    Ok(())
}

fn find_cmd(provider: &dyn Provider, selector: &str, format: Format) -> Result<()> {
    let parsed = Selector::parse(selector)?;
    let matches = find(provider, &parsed)?;
    if matches.is_empty() {
        return Err(Error::not_found(format!(
            "nothing matches {:?}",
            parsed.input
        )));
    }
    match format {
        Format::Text => {
            for (index, matched) in matches.iter().enumerate() {
                println!("{}. {}", index + 1, matched.path_string());
            }
        }
        Format::Json => {
            let nodes: Vec<&Node> = matches.iter().map(|matched| &matched.node).collect();
            println!("{}", to_json(&json!({ "nodes": nodes }))?);
        }
    }
    Ok(())
}

fn inspect(provider: &dyn Provider, selector: &str, format: Format) -> Result<()> {
    let parsed = Selector::parse(selector)?;
    let matched = find_one(provider, &parsed)?;
    let node = provider.node(&matched.handle)?;
    match format {
        Format::Text => print!("{}", node_details(&node)),
        Format::Json => println!("{}", to_json(&node)?),
    }
    Ok(())
}

fn perform(
    provider: &dyn Provider,
    action: &str,
    selector: &str,
    value: Option<&str>,
    no_fallback: bool,
    dry_run: bool,
) -> Result<()> {
    let kind: ActionKind = action
        .parse()
        .map_err(|why| Error::usage(format!("unknown action {action:?}: {why}")))?;
    if kind.is_input() {
        return Err(Error::usage(format!(
            "`{kind}` is OS input, not a semantic action; `hangui {kind}` arrives with the platform batches"
        )));
    }

    let parsed = Selector::parse(selector)?;
    let matched = find_one(provider, &parsed)?;
    if dry_run {
        println!("would `{kind}` {}", matched.path_string());
        return Ok(());
    }

    let request = Action {
        value: value.map(str::to_owned),
        no_fallback,
        ..Action::new(kind)
    };
    let outcome = provider.perform(&matched.handle, &request)?;
    println!(
        "ok  {} via {}  ->  {}",
        outcome.action,
        outcome.via,
        node_line(&outcome.target, 0)
    );
    Ok(())
}

/// §5 `hangui version --format json`. A struct, not `json!`, so the keys come
/// out in the documented order (`serde_json` sorts map keys).
#[derive(Serialize)]
struct VersionInfo {
    name: &'static str,
    version: &'static str,
    protocol: u32,
    os: &'static str,
    arch: &'static str,
}

fn version(format: Format) -> Result<()> {
    let info = VersionInfo {
        name: env!("CARGO_PKG_NAME"),
        version: env!("CARGO_PKG_VERSION"),
        protocol: PROTOCOL,
        os: std::env::consts::OS,
        arch: arch(),
    };
    match format {
        Format::Text => println!(
            "{} {} (protocol {}, {} {})",
            info.name, info.version, info.protocol, info.os, info.arch
        ),
        Format::Json => println!("{}", to_json(&info)?),
    }
    Ok(())
}

/// §11.6 names the architectures `x86_64` and `arm64`, not Rust's `aarch64`.
fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    }
}

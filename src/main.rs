//! gHOST home connector. Only the local CLI can select a wallet operation.
mod local;
mod wallet;
mod wire;

use serde_json::{json, Value};
use std::os::unix::process::CommandExt;
use std::{
    env, io,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    thread,
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str = "gHOST Rust connector
  ghost-rs setup                  Find running wallets and choose a setup guide
  ghost-rs tor                    Start an installed Tor client on 127.0.0.1:9050
  ghost-rs handset [--once]       Report a paired home wallet's status
  ghost-rs inbox [--plan ID | --ack ID]    Read or acknowledge a settlement plan
  ghost-rs rpc [-stdin] [-named] METHOD [PARAM ...]    Run a local MAZA command
  ghost-rs request | quote | verify        Use the bundled Python wallet engine

Handset and inbox accept --key FILE, --public-key FILE, and --tor (default) or
--direct (one invocation). Spending, --prepare and pending receipt recovery use
the bundled reference engine and require Python 3.9+. See the README for details.";

#[derive(Debug)]
struct Options {
    tor: bool,
    once: bool,
    key: PathBuf,
    public: PathBuf,
    action: &'static str,
    plan: Option<String>,
}

fn options(mode: &str, args: &[String]) -> Result<Options> {
    let mut opts = Options {
        tor: true,
        once: false,
        key: "connector.pem".into(),
        public: "connector.pub.pem".into(),
        action: if mode == "inbox" { "poll" } else { "handset" },
        plan: None,
    };
    let mut transport = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (name, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
        if inline.is_some() && !matches!(name, "--key" | "--public-key" | "--plan" | "--ack") {
            return Err("Unexpected option value.".into());
        }
        match name {
            "--tor" | "--direct" => {
                let tor = arg == "--tor";
                if transport.is_some_and(|previous| previous != tor) {
                    return Err("Choose --tor or --direct.".into());
                }
                transport = Some(tor);
                opts.tor = tor;
            }
            "--once" if mode == "handset" => opts.once = true,
            "--key" | "--public-key" => {
                let path = inline
                    .or_else(|| args.next().map(String::as_str))
                    .ok_or("Missing connector key path.")?;
                if name == "--key" {
                    opts.key = path.into()
                } else {
                    opts.public = path.into()
                }
            }
            "--plan" | "--ack" if mode == "inbox" && opts.plan.is_none() => {
                let id = inline
                    .or_else(|| args.next().map(String::as_str))
                    .ok_or("Missing plan ID.")?;
                let valid = id.len() == 36
                    && id.bytes().enumerate().all(|(i, c)| {
                        if [8, 13, 18, 23].contains(&i) {
                            c == b'-'
                        } else {
                            c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
                        }
                    });
                if !valid {
                    return Err("Use the canonical plan UUID from your inbox.".into());
                }
                opts.plan = Some(id.to_owned());
                opts.action = if name == "--ack" { "ack" } else { "show" };
            }
            _ => return Err(format!("Invalid option for {mode}. See ghost-rs --help.").into()),
        }
    }
    Ok(opts)
}

fn engine(args: &[String]) -> Result<()> {
    // Exec preserves the user's TTY and signal handling. Isolated mode prevents
    // a file in the wallet directory from shadowing a Python standard module.
    let e = Command::new("python3")
        .args(["-I", "-B", "-c", include_str!("../ghost")])
        .args(args)
        .exec();
    Err(
        format!("This operation requires python3 on PATH for the bundled wallet engine: {e}")
            .into(),
    )
}

fn exchange(opts: &Options) -> Result<Value> {
    let body = match opts.action {
        "handset" => {
            json!({"action":"handset","reading":wallet::readings(opts.tor)?,"window":null,"receipt":null})
        }
        _ if opts.plan.is_some() => json!({"action":opts.action,"plan":opts.plan}),
        _ => json!({"action":opts.action}),
    };
    wire::exchange(
        &opts.key,
        &opts.public,
        &serde_json::to_vec(&body)?,
        opts.tor,
    )
}

fn run(args: &[String]) -> Result<()> {
    let mode = args.first().map(String::as_str).unwrap_or("--help");
    let rest = args.get(1..).unwrap_or_default();
    match mode {
        "-V" | "--version" => println!("ghost-rs {}", env!("CARGO_PKG_VERSION")),
        "-h" | "--help" => println!("{HELP}"),
        "rpc" => return local::rpc(rest),
        "setup" if rest.is_empty() => return local::setup(),
        "tor" if rest.is_empty() => return local::tor(),
        "request" | "quote" | "verify" => return engine(args),
        "inbox" | "handset" => {
            // Preserve existing journal recovery even when a later invocation is
            // monitor-only. Never start an independent receipt writer in Rust.
            let advanced = rest.iter().any(|a| {
                matches!(
                    a.split('=').next().unwrap_or(""),
                    "--allow-send"
                        | "--allow-inscription"
                        | "--source"
                        | "--outpoint"
                        | "--fee"
                        | "--minutes"
                        | "--prepare"
                        | "--max-fee-payu"
                )
            });
            if rest.iter().any(|a| a == "--help" || a == "-h") {
                println!("{HELP}");
                if mode == "handset" {
                    println!("Spending window options: --allow-send MAX_MAZA or --allow-inscription, plus --source ADDRESS --outpoint TXID:VOUT --fee FEE_MAZA [--minutes N].");
                } else {
                    println!("Unsigned preview options: --plan PLAN_ID --prepare PAYMENT_ID --max-fee-payu N.");
                }
                return Ok(());
            }
            if advanced
                || (mode == "handset" && Path::new("handset-receipts.sqlite3").try_exists()?)
            {
                return engine(args);
            }
            let opts = options(mode, rest)?;
            eprintln!(
                "Pinball transport: {}",
                if opts.tor {
                    "Tor only (127.0.0.1:9050)"
                } else {
                    "direct HTTPS for this run"
                }
            );
            loop {
                match exchange(&opts) {
                    Ok(packet) if mode == "inbox" => {
                        println!("{}", serde_json::to_string_pretty(&packet)?);
                        return Ok(());
                    }
                    Ok(_) if opts.once => return Ok(()),
                    Err(e) if opts.once || mode == "inbox" => return Err(e),
                    Err(e) => eprintln!("Home report unavailable: {e}. Retrying."),
                    _ => {}
                }
                thread::sleep(Duration::from_secs(15));
            }
        }
        _ => return Err("Unknown command or option. See ghost-rs --help.".into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gHOST: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_by_default_and_scope_checked() {
        assert!(options("handset", &[]).unwrap().tor);
        assert!(!options("inbox", &["--direct".into()]).unwrap().tor);
        assert!(options("inbox", &["--direct".into(), "--tor".into()]).is_err());
        assert!(options("handset", &["--ack".into()]).is_err());
        assert!(options("inbox", &["--plan".into(), "invalid".into()]).is_err());
        assert!(options(
            "inbox",
            &[
                "--ack".into(),
                "cfdbbed8-9c95-4d3d-9782-42cf0499bc6c".into()
            ]
        )
        .is_ok());
    }
}

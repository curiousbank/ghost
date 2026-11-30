use crate::{io, Command, PathBuf, Result};
use std::{
    collections::HashSet,
    env, fs,
    io::{IsTerminal, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt},
        process::CommandExt,
    },
};

const WALLETS: &[(&str, &[&str])] = &[
    ("MAZA", &["maza", "mazad", "maza-qt"]),
    ("Bitcoin Core", &["bitcoind", "bitcoin-qt"]),
    ("Litecoin Core", &["litecoind", "litecoin-qt"]),
    ("Dogecoin Core", &["dogecoind", "dogecoin-qt"]),
];

fn detected(rows: &str) -> Vec<&'static str> {
    let names: HashSet<_> = rows
        .lines()
        .map(|s| {
            s.trim()
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
        })
        .collect();
    WALLETS
        .iter()
        .filter(|(_, aliases)| aliases.iter().any(|a| names.contains(*a)))
        .map(|(n, _)| *n)
        .collect()
}
fn answer(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut value = String::new();
    io::stdin().read_line(&mut value)?;
    Ok(value.trim().to_string())
}
pub fn setup() -> Result<()> {
    let wallets = match Command::new("ps").args(["-A", "-o", "comm="]).output() {
        Ok(result) if result.status.success() => detected(&String::from_utf8_lossy(&result.stdout)),
        _ => {
            eprintln!("Local process discovery unavailable.");
            Vec::new()
        }
    };
    println!(
        "Recognized running wallets: {}",
        if wallets.is_empty() {
            "none detected".into()
        } else {
            wallets.join(", ")
        }
    );
    let mut choices = vec!["gHOST handset"];
    choices.extend(wallets);
    choices.push("Other wallet");
    for (i, name) in choices.iter().enumerate() {
        println!("  {}. {name}", i + 1);
    }
    if !io::stdin().is_terminal() {
        println!("Run ghost-rs setup in a terminal to choose. Local SOCKS5: 127.0.0.1:9050.");
        return Ok(());
    }
    let selection = answer("Choose a guide [1]: ")?;
    let i = if selection.is_empty() {
        1
    } else {
        selection.parse::<usize>()?
    };
    match i.checked_sub(1).and_then(|index|choices.get(index)).copied().ok_or("Choose a listed number.")? {
        "gHOST handset" => println!("Start Tor, then run ghost-rs handset in your paired connector folder. Wallet RPC stays on localhost."),
        "Other wallet" => println!("Choose SOCKS5 at 127.0.0.1:9050, proxy DNS and proxy-only connections in the wallet if supported."),
        name => println!("{name}: use SOCKS5 at 127.0.0.1:9050 in Network settings, or add these lines to your active Core configuration:\nproxy=127.0.0.1:9050\nlisten=0\nupnp=0\nApply at your next normal wallet restart and verify peer proxy settings."),
    }
    println!("If Tor is already running on port 9050, use that instance.");
    if matches!(
        answer("Start a local Tor client now? [y/N] ")?
            .to_ascii_lowercase()
            .as_str(),
        "y" | "yes"
    ) {
        tor()?;
    }
    Ok(())
}
pub fn tor() -> Result<()> {
    // getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    if uid == 0 {
        return Err("Start Tor as your normal user.".into());
    }
    let state = PathBuf::from(env::var_os("HOME").ok_or("Home directory unavailable.")?)
        .join(".ghost-tor-client");
    match fs::DirBuilder::new().mode(0o700).create(&state) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    let meta = fs::symlink_metadata(&state)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err("Tor needs an owner-only state directory.".into());
    }
    let empty = tempfile::NamedTempFile::new_in(&state)?;
    println!("Starting local Tor on 127.0.0.1:9050. Wait for Bootstrapped 100%. Ctrl-C stops it.");
    let status = Command::new("tor")
        .arg("--defaults-torrc")
        .arg(empty.path())
        .arg("-f")
        .arg(empty.path())
        .args([
            "--ClientOnly",
            "1",
            "--RunAsDaemon",
            "0",
            "--ControlPort",
            "0",
            "--SocksPort",
            "127.0.0.1:9050",
            "--DataDirectory",
        ])
        .arg(state)
        .status()
        .map_err(|_| "Install the Tor client on PATH or use your existing Tor service.")?;
    if !status.success() {
        return Err("Tor stopped. Check its output and any existing listener.".into());
    }
    Ok(())
}
pub fn rpc(args: &[String]) -> Result<()> {
    let method = args
        .iter()
        .skip_while(|a| a.as_str() == "-stdin" || a.as_str() == "-named")
        .next()
        .ok_or("Supply a local MAZA RPC method.")?;
    if !method.starts_with(|c: char| c.is_ascii_lowercase())
        || !method
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    {
        return Err("Expected a local RPC method, e.g. ghost-rs rpc getblockchaininfo.".into());
    }
    Err(Command::new("maza-cli")
        .arg("-rpcconnect=127.0.0.1")
        .args(args)
        .exec()
        .into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn exact_process_names() {
        assert_eq!(
            super::detected("/opt/bin/maza-qt\nBitcoind\nnotdogecoind\n"),
            vec!["MAZA", "Bitcoin Core"]
        );
    }
}

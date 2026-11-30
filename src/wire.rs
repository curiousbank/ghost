//! Signed inbox exchange shared by handset and ledger commands.
use crate::Result;
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use curl::easy::{Easy, List, ProxyType};
use openssl::{
    pkey::{Id, PKey},
    sha::sha256,
    sign::Signer,
};
use serde_json::Value;
use std::{
    env,
    fs::{File, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

fn limited(file: File) -> Result<Zeroizing<Vec<u8>>> {
    if !file.metadata()?.is_file() {
        return Err("Use a regular connector identity file.".into());
    }
    let mut buf = Zeroizing::new(Vec::new());
    file.take(16_385).read_to_end(&mut buf)?;
    if buf.len() > 16_384 {
        return Err("Connector identity file is too large.".into());
    }
    Ok(buf)
}
fn owner_file(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    // getuid has no preconditions. Inspect the same file descriptor we read.
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.mode() & 0o077 != 0
        || meta.uid() != unsafe { libc::getuid() }
    {
        return Err(
            "Use an original, owner-only connector key or passphrase file (chmod 600).".into(),
        );
    }
    limited(file)
}

struct Signed {
    path: String,
    stamp: u64,
    counter: u128,
    signature: String,
}
fn sign(
    key: &Path,
    public: &Path,
    body: &[u8],
    counter: u128,
    passfile: Option<&Path>,
) -> Result<Signed> {
    let paired = PKey::public_key_from_pem(&limited(
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(public)?,
    )?)?;
    if paired.id() != Id::ED25519 {
        return Err("Use the enrolled Ed25519 public key.".into());
    }
    let pem = owner_file(key)?;
    let private = match passfile {
        Some(path) => {
            let secret = owner_file(path)?;
            let line = secret.split(|b| *b == b'\n').next().unwrap_or(&[]);
            let pass = line.strip_suffix(b"\r").unwrap_or(line);
            if pass.contains(&0) {
                return Err("Invalid connector passphrase file.".into());
            }
            PKey::private_key_from_pem_passphrase(&pem, pass)
        }
        None => PKey::private_key_from_pem(&pem),
    }
    .map_err(|_| "Could not unlock the local connector identity.")?;
    if private.id() != Id::ED25519 || !private.public_eq(&paired) {
        return Err("Connector public and private keys do not match.".into());
    }
    let path = format!(
        "/ghost/ledger-inbox/v1/{}",
        URL_SAFE_NO_PAD.encode(paired.raw_public_key()?)
    );
    let stamp = u64::try_from(counter / 1_000_000_000)?;
    let digest = sha256(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let transcript =
        format!("Pinball gHOST ledger v1\nhttps://313.cash\n{path}\n{stamp}\n{counter}\n{digest}");
    let sig = Signer::new_without_digest(&private)?.sign_oneshot_to_vec(transcript.as_bytes())?;
    Ok(Signed {
        path,
        stamp,
        counter,
        signature: STANDARD.encode(sig),
    })
}

pub fn exchange(key: &Path, public: &Path, body: &[u8], tor: bool) -> Result<Value> {
    let signed = sign(
        key,
        public,
        body,
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos(),
        env::var_os("GHOST_PASSPHRASE_FILE")
            .filter(|s| !s.is_empty())
            .as_deref()
            .map(Path::new),
    )?;
    send(Easy::new(), &signed, body, tor.then_some("127.0.0.1:9050"))
}
fn send(mut easy: Easy, signed: &Signed, body: &[u8], proxy: Option<&str>) -> Result<Value> {
    easy.url(&format!("https://313.cash{}", signed.path))?;
    // NO_PROXY (including '*') must never bypass an explicitly selected Tor path.
    easy.noproxy("")?;
    if let Some(proxy) = proxy {
        easy.proxy(proxy)?;
        easy.proxy_type(ProxyType::Socks5Hostname)?;
    } else {
        easy.proxy("")?;
    }
    easy.follow_location(false)?;
    easy.ssl_verify_peer(true)?;
    easy.ssl_verify_host(true)?;
    easy.timeout(Duration::from_secs(15))?;
    easy.post_fields_copy(body)?;
    let mut headers = List::new();
    for header in [
        "Content-Type: application/json".to_string(),
        format!("X-Ghost-Time: {}", signed.stamp),
        format!("X-Ghost-Counter: {}", signed.counter),
        format!("X-Ghost-Signature: {}", signed.signature),
    ] {
        headers.append(&header)?;
    }
    easy.http_headers(headers)?;
    let mut bytes = Vec::new();
    {
        let mut transfer = easy.transfer();
        transfer.write_function(|chunk| {
            if bytes.len() + chunk.len() > 32768 {
                return Ok(0);
            }
            bytes.extend_from_slice(chunk);
            Ok(chunk.len())
        })?;
        transfer.perform().map_err(|e| {
            format!(
                "{} request failed: {e}",
                if proxy.is_some() {
                    "Tor HTTPS"
                } else {
                    "Direct HTTPS"
                }
            )
        })?;
    }
    let status = easy.response_code()?;
    if status != 200 {
        return Err(format!("Pinball held the inbox request (HTTP {status}).").into());
    }
    let result: Value = serde_json::from_slice(&bytes)?;
    if !result.is_object() {
        return Err("Invalid Pinball inbox response.".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests;

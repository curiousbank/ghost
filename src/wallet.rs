//! Read-only reporting. Exactly these four RPC methods can construct a handset reading.
use crate::Result;
use serde_json::{json, Value};
use std::{
    io::{Read, Seek, SeekFrom},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
const GENESIS: &str = "00000c7c73d8ce604178dae13f0fc6ec0be3275614366d44b1b4b5c6e238c60c";

fn rpc(method: &str, args: &[&str]) -> Result<Option<String>> {
    let mut output = tempfile::tempfile()?;
    let mut child = Command::new("maza-cli")
        .args(["-rpcconnect=127.0.0.1", "-rpcclienttimeout=12", method])
        .args(args)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Cannot start local maza-cli. Check your home MAZA installation.")?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("Local {method} timed out.").into());
        }
        thread::sleep(Duration::from_millis(25));
    };
    if !status.success() {
        if method == "getwalletinfo" {
            return Ok(None);
        }
        return Err(format!("Local MAZA Core could not complete {method}.").into());
    }
    if output.metadata()?.len() > 1_048_576 {
        return Err("Local node response is too large.".into());
    }
    output.seek(SeekFrom::Start(0))?;
    let mut text = String::new();
    output.read_to_string(&mut text)?;
    Ok(Some(text))
}

// Preserve decimal JSON precision, including scientific notation from a node.
// Never use a binary float or round a fractional payu.
fn payus(value: &Value) -> Result<u64> {
    let raw = match value {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return Err("Invalid wallet balance.".into()),
    };
    let (mantissa, exponent) = match raw.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i32>()?),
        None => (raw.as_str(), 0),
    };
    let (whole, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(frac.bytes())
            .all(|c| c.is_ascii_digit())
    {
        return Err("Invalid MAZA amount.".into());
    }
    let digits = format!("{whole}{frac}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Ok(0);
    }
    let nonzero = digits.trim_end_matches('0');
    let power =
        8_i64 + i64::from(exponent) - frac.len() as i64 + (digits.len() - nonzero.len()) as i64;
    if !(0..=17).contains(&power) || nonzero.len() + power as usize > 18 {
        return Err("Invalid MAZA precision or range.".into());
    }
    let units = nonzero.parse::<u64>()? * 10_u64.pow(power as u32);
    if units > 240_000_000_000_000_000 {
        return Err("Balance exceeds the supported MAZA range.".into());
    }
    Ok(units)
}

fn field(v: &Value, name: &str) -> Result<u64> {
    v[name]
        .as_u64()
        .ok_or_else(|| format!("Missing or invalid local node field: {name}.").into())
}

pub fn readings(tor: bool) -> Result<Value> {
    observe(
        rpc,
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
        tor,
    )
}
fn observe(
    mut call: impl FnMut(&str, &[&str]) -> Result<Option<String>>,
    now: u64,
    tor: bool,
) -> Result<Value> {
    let chain: Value =
        serde_json::from_str(&call("getblockchaininfo", &[])?.ok_or("Missing chain status.")?)?;
    if chain["chain"] != "main"
        || call("getblockhash", &["0"])?.as_deref().map(str::trim) != Some(GENESIS)
    {
        return Err("Expected MAZA mainnet.".into());
    }
    let network: Value =
        serde_json::from_str(&call("getnetworkinfo", &[])?.ok_or("Missing network status.")?)?;
    let (state, balance) = match call("getwalletinfo", &[])? {
        None => ("absent", None),
        Some(raw) => {
            let info: Value = serde_json::from_str(&raw)?;
            let state = match info.get("unlocked_until") {
                None => "unencrypted",
                Some(_) if field(&info, "unlocked_until")? > now => "unlocked",
                _ => "locked",
            };
            (state, Some(payus(&info["balance"])?.to_string()))
        }
    };
    Ok(
        json!({"blocks":field(&chain,"blocks")?,"headers":field(&chain,"headers")?,
        "ibd":chain["initialblockdownload"].as_bool().ok_or("Missing initial download status.")?,
        "peers":field(&network,"connections")?,"wallet":state,"balance":balance,
        "transport":if tor { "Tor · version unreported" } else { "Direct HTTPS" }}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_decimal_and_exponents() {
        for (raw, expected) in [
            ("0.00000001", 1),
            ("1e-8", 1),
            ("120.0000000000", 12_000_000_000),
            ("2.4e9", 240_000_000_000_000_000),
            ("0", 0),
        ] {
            assert_eq!(
                payus(&serde_json::from_str(raw).unwrap()).unwrap(),
                expected
            );
        }
        for raw in [
            "1e-9",
            "2400000000.00000001",
            "-1",
            "1e30",
            "9223372036854775807",
        ] {
            assert!(payus(&serde_json::from_str(raw).unwrap()).is_err());
        }
    }
    #[test]
    fn fixed_read_only_calls_and_absent_wallet() {
        for (tor, transport) in [(true, "Tor · version unreported"), (false, "Direct HTTPS")] {
            let mut calls = vec![];
            let reading = observe(
                |method, args| {
                    calls.push(method.to_string());
                    Ok(match method {
                    "getblockhash" => {
                        assert_eq!(args, ["0"]);
                        Some(GENESIS.into())
                    }
                    "getblockchaininfo" => Some(
                        r#"{"chain":"main","blocks":9,"headers":10,"initialblockdownload":true}"#
                            .into(),
                    ),
                    "getnetworkinfo" => Some(r#"{"connections":2}"#.into()),
                    "getwalletinfo" => None,
                    _ => panic!("Unexpected RPC"),
                })
                },
                1,
                tor,
            )
            .unwrap();
            assert_eq!(
                reading,
                json!({"blocks":9,"headers":10,"ibd":true,"peers":2,"wallet":"absent","balance":null,"transport":transport})
            );
            assert_eq!(
                calls,
                [
                    "getblockchaininfo",
                    "getblockhash",
                    "getnetworkinfo",
                    "getwalletinfo"
                ]
            );
        }
    }
}

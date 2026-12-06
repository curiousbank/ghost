# gHOST

<img src="assets/ghost-logo.webp" width="144" height="144" alt="gHOST mascot wearing sunglasses">

gHOST connects a home MAZA wallet to the Pinball handset on your phone. Your computer sends signed reports over Tor and keeps the wallet keys at home. You can also run its local Tor proxy for other wallets that support SOCKS5.

The handset checks the MAZA mainnet genesis before reporting a wallet balance. ZAQ and ZAP use separate experimental networks. The public connector signs Pinball requests with Ed25519. These signatures are classical, including when the connection uses Tor.

[Open the handset](https://313.cash/ghost) · [Pair a home wallet](https://313.cash/ghost?view=setup#ghost-start) · [Download Python](https://313.cash/dl/ghost) · [Download Rust for Linux x86-64](https://github.com/curiousbank/ghost/releases/tag/rust-v0.1.0)

## Rust quick start on Linux x86-64

Download **ghost-rs-linux-x86_64** and **SHA256SUMS** from the [Rust release](https://github.com/curiousbank/ghost/releases/tag/rust-v0.1.0). From that folder:

```sh
sha256sum -c SHA256SUMS
chmod +x ghost-rs-linux-x86_64
./ghost-rs-linux-x86_64 setup
```

This release targets x86-64 Linux with glibc 2.39 or later (tested on Ubuntu 24.04), system libcurl, OpenSSL 3 and CA certificates. The Python download remains available for other platforms. Install Tor or use your existing Tor SOCKS service. For the handset, install MAZA Core and make its local `maza-cli` available. No Rust toolchain is needed to run the download.

Put the executable beside your existing connector key pair or follow [home wallet pairing](https://313.cash/ghost?view=setup#ghost-instructions). Run one monitor per pairing. To send one signed reading, run `./ghost-rs-linux-x86_64 handset --once`. Omit `--once` for continuous monitoring. The Rust and Python connectors use the same identity, signed inbox protocol, Tor default and explicit `--direct` option.

| Rust executable command | Implementation and requirements |
| --- | --- |
| `setup`, `tor`, `rpc` | Native Rust. Invokes installed Tor or MAZA CLI only for the corresponding operation. |
| `handset` (monitor), `inbox`, `inbox --plan`, `inbox --ack` | Native signing, SOCKS5 remote DNS and verified HTTPS. Supports the paired Ed25519 key and the existing owner-only `GHOST_PASSPHRASE_FILE`. |
| Spending windows, inscriptions, unsigned previews and receipt recovery | Runs the Python wallet engine included in the executable. These commands need Python 3.9+ and OpenSSL on PATH. A handset folder containing `handset-receipts.sqlite3` also uses that engine, so previously broadcast receipts can be reconciled. |

## Python quick start

1. Install Python 3.9+ and the [Tor client](https://www.torproject.org/download/tor/) on your computer. Put the Tor executable on your command path. Download the linked connector as `ghost`, or clone this repository.
2. In a terminal beside the downloaded file, run **`python3 ghost setup`**. Pick your wallet. If you already run a trusted Tor SOCKS5 proxy on `127.0.0.1:9050`, use it. Otherwise choose to start Tor and leave that terminal open until you see **Bootstrapped 100%**. You can also start it directly with `python3 ghost tor`.
3. For **another wallet**, apply the proxy settings in that wallet. For the **Pinball handset**, follow the pairing steps below.

Setup reads local process names to suggest MAZA, Bitcoin Core, Litecoin Core, or Dogecoin Core. You can choose “Other wallet” when yours is absent. The menu prints settings and offers to start the proxy. You control any edits or restarts of your wallet.

## Connect your MAZA wallet to your phone

Have synchronized MAZA Core, its local `maza-cli`, and OpenSSL 3 available on the home computer. Keep wallet RPC on loopback. For the handset alone, the existing MAZA configuration can stay as it is.

Follow [the pairing directions](https://313.cash/ghost?view=setup#ghost-instructions) to create a private connector folder and an encrypted connector identity. Register the **public** key in Pinball and sign the pairing challenge locally. Save the connector alongside your key files. Stop any older monitor before starting the new one.

With Tor running, open another terminal in the private connector folder and run:

```sh
python3 ghost handset
```

Open [gHOST on your phone](https://313.cash/ghost). A fresh signed reading shows the home wallet is connected. Compare the reported block and header heights to check sync. The handset normally checks in about every 15 seconds, and a reading becomes stale after 90 seconds.

Monitoring can be tried with an unfunded wallet. To send MAZA or publish an inscription, you open a separate, limited spending window on the home computer and approve the exact instruction from the handset. The home wallet signs locally. See [spending-window setup](https://313.cash/ghost?view=setup#ghost-spending-window).

## What travels through Tor?

| Connection | Behavior |
| --- | --- |
| Home handset and signed ledger inbox → Pinball | Tor by default, including DNS resolution for Pinball. HTTPS still verifies the Pinball certificate. |
| Connector → MAZA wallet RPC | Local loopback. No inbound router port is needed for gHOST. |
| Another wallet → its peers | Only the traffic that wallet is configured to proxy. Review peer connections, DNS, plugins, update checks, and any separate servers. |
| Phone browser → Pinball | Uses the browser’s own connection. |
| Payroll connector | Separate program with its own transport. |

Pinball recognizes the paired connector and receives its signed wallet readings, including the reported balance when available. Public blockchain transactions remain visible. Apps using the local proxy trust the Tor service listening on that port.

The handset reading includes the connection used for that report. On Linux, the current Python download shows a Tor version when it can match the local SOCKS listener to the running Tor executable. Otherwise it reports `Tor · version unreported`. The Rust source reports that same label for Tor and `Direct HTTPS` for an explicit direct connection. The previously published Rust v0.1.0 binary omits this optional field.

When Tor is down, the monitor waits and retries. The signed inbox reports an error. Neither silently falls back to direct HTTPS. If you deliberately want direct HTTPS, use `python3 ghost handset --direct` or `python3 ghost inbox --direct` for that invocation. This exposes the connector’s network IP to the Pinball endpoint. Normal subsequent starts use Tor again.

## Commands

| Command | Purpose |
| --- | --- |
| `python3 ghost setup` | Find recognized running wallets and choose a local setup guide. |
| `python3 ghost tor` | Run the installed Tor client in the foreground. Ctrl-C stops this instance. Its state stays in `~/.ghost-tor-client`. |
| `python3 ghost handset --once` | Send one signed wallet reading with your paired connector. |
| `python3 ghost inbox` | Read approved settlement instructions for your paired connector. |
| `python3 ghost rpc getblockchaininfo` | Read your local MAZA node’s chain status. |
| `python3 ghost --help` | See additional commands and options. |

If the handset shows **Last seen**, check that Tor finished bootstrapping, the home computer is awake, and MAZA Core is running. If port 9050 is already occupied, verify which local service owns it before using it. Shared Tor exits may also be rate limited.

## Development

Build the Rust edition on Linux with stable Rust (1.85+), Cargo, pkg-config, OpenSSL and libcurl development libraries. The signed-transport test uses a disposable loopback TLS server. The CLI compatibility tests also use Python 3 and the OpenSSL CLI.

```sh
cargo test --locked
cargo build --release --locked
./target/release/ghost-rs --version
```

The Python edition uses the Python standard library. The tests use disposable keys, local sockets, and simulated wallet calls. With Python and OpenSSL installed, run:

```sh
python3 -B -m unittest discover -s tests
```

MIT license. See [LICENSE](LICENSE).

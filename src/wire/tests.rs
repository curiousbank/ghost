use super::*;
use openssl::{
    sign::Verifier,
    ssl::{SslAcceptor, SslFiletype, SslMethod},
    symm::Cipher,
};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::{symlink, PermissionsExt},
    process::Command,
    thread,
    time::Instant,
};
fn write_private(p: &Path, bytes: &[u8]) {
    fs::write(p, bytes).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o600)).unwrap();
}
#[test]
fn refuses_links_shared_files_and_incorrect_identity() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("key");
    write_private(&real, b"fixture");
    symlink(&real, dir.path().join("link")).unwrap();
    assert!(owner_file(&dir.path().join("link")).is_err());
    fs::hard_link(&real, dir.path().join("hard")).unwrap();
    assert!(owner_file(&real).is_err());
    fs::remove_file(dir.path().join("hard")).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(owner_file(&real).is_err());
    let a = PKey::generate_ed25519().unwrap();
    let b = PKey::generate_ed25519().unwrap();
    write_private(&real, &a.private_key_to_pem_pkcs8().unwrap());
    let other = dir.path().join("other.pub");
    fs::write(&other, b.public_key_to_pem().unwrap()).unwrap();
    assert!(sign(&real, &other, b"{}", 2, None).is_err());
}

fn receive<const N: usize>(stream: &mut TcpStream) -> [u8; N] {
    let mut value = [0; N];
    stream.read_exact(&mut value).unwrap();
    value
}

#[test]
fn socks_remote_name_tls_and_independent_ed25519_verification() {
    let dir = tempfile::tempdir().unwrap();
    let (tls_key, cert) = (dir.path().join("tls.key"), dir.path().join("tls.crt"));
    assert!(Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=313.cash",
            "-addext",
            "subjectAltName=DNS:313.cash",
            "-keyout"
        ])
        .arg(&tls_key)
        .arg("-out")
        .arg(&cert)
        .output()
        .unwrap()
        .status
        .success());
    let mut acceptor = SslAcceptor::mozilla_intermediate(SslMethod::tls()).unwrap();
    acceptor
        .set_private_key_file(tls_key, SslFiletype::PEM)
        .unwrap();
    acceptor.set_certificate_chain_file(&cert).unwrap();
    let acceptor = acceptor.build();
    let identity = PKey::generate_ed25519().unwrap();
    let (key, public, passfile) = (
        dir.path().join("connector.pem"),
        dir.path().join("pub"),
        dir.path().join("pw"),
    );
    write_private(
        &key,
        &identity
            .private_key_to_pem_pkcs8_passphrase(Cipher::aes_256_cbc(), b"fixture only")
            .unwrap(),
    );
    fs::write(&public, identity.public_key_to_pem().unwrap()).unwrap();
    write_private(&passfile, b"fixture only\n");
    let body = br#"{"action":"poll"}"#;
    let timestamp = 1_700_000_000_123_456_789;
    let signed = sign(&key, &public, body, timestamp, Some(&passfile)).unwrap();
    let expected_path = format!(
        "/ghost/ledger-inbox/v1/{}",
        URL_SAFE_NO_PAD.encode(identity.raw_public_key().unwrap())
    );
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap().to_string();
    server.set_nonblocking(true).unwrap();
    let handle = thread::spawn(move || {
        let start = Instant::now();
        let mut stream = loop {
            match server.accept() {
                Ok((s, _)) => break s,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && start.elapsed() < Duration::from_secs(5) =>
                {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("SOCKS connection missing: {e}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let greeting = receive::<2>(&mut stream);
        assert_eq!(greeting[0], 5);
        let mut methods = vec![0; greeting[1] as usize];
        stream.read_exact(&mut methods).unwrap();
        assert!(methods.contains(&0));
        stream.write_all(&[5, 0]).unwrap();
        assert_eq!(receive::<5>(&mut stream), [5, 1, 0, 3, 8]);
        assert_eq!(&receive::<8>(&mut stream), b"313.cash");
        assert_eq!(receive::<2>(&mut stream), 443u16.to_be_bytes());
        stream.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).unwrap();
        let tls = acceptor.accept(stream).unwrap();
        let mut request = BufReader::new(tls);
        let mut first = String::new();
        request.read_line(&mut first).unwrap();
        assert_eq!(first.trim(), format!("POST {expected_path} HTTP/1.1"));
        let mut headers = HashMap::new();
        loop {
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            let (k, v) = line.trim_end().split_once(':').unwrap();
            headers.insert(k.to_lowercase(), v.trim().to_string());
        }
        let mut raw = vec![0; headers["content-length"].parse().unwrap()];
        request.read_exact(&mut raw).unwrap();
        assert_eq!(raw, body);
        assert_eq!(headers["host"], "313.cash");
        assert_eq!(headers["x-ghost-counter"], timestamp.to_string());
        assert_eq!(headers["x-ghost-time"], "1700000000");
        let digest = openssl::hash::hash(openssl::hash::MessageDigest::sha256(), &raw).unwrap();
        let hex = digest
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>();
        let transcript=format!("Pinball gHOST ledger v1\nhttps://313.cash\n{expected_path}\n1700000000\n{timestamp}\n{hex}");
        let sig = STANDARD.decode(&headers["x-ghost-signature"]).unwrap();
        assert!(Verifier::new_without_digest(&identity)
            .unwrap()
            .verify_oneshot(&sig, transcript.as_bytes())
            .unwrap());
        request
            .get_mut()
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}",
            )
            .unwrap();
    });
    let mut easy = Easy::new();
    easy.cainfo(cert).unwrap();
    // In case of a regression, a direct request can reach only localhost.
    let mut fixed = List::new();
    fixed.append("313.cash:443:127.0.0.1").unwrap();
    easy.resolve(fixed).unwrap();
    let response = send(easy, &signed, body, Some(&addr));
    handle.join().unwrap();
    assert_eq!(response.unwrap(), serde_json::json!({"ok":true}));
}

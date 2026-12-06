import contextlib
import io
import json
import os
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

from load_connector import ghost as g


class TorTransportTest(unittest.TestCase):
    def test_reading_identifies_only_the_tor_process_on_our_proxy(self):
        host = 'LISTEN 0 128 127.0.0.1:9050 0.0.0.0:* users:(("tor",pid=42,fd=3))'
        for listener, same_binary, version, expected in (
            (host, True, "Tor version 0.4.9.18.\n", "Tor 0.4.9.18"),
            (host, False, "", "Tor · version unreported"),
            (host.replace("9050", "9051"), True, "", "Tor · version unreported"),
            (host, True, "unknown\n", "Tor · version unreported"),
        ):
            with self.subTest(listener=listener, version=version), \
                 mock.patch.object(g.sys, "platform", "linux"), \
                 mock.patch.object(g.shutil, "which", return_value="/fixture/tor"), \
                 mock.patch.object(g.os.path, "samefile", return_value=same_binary), \
                 mock.patch.object(g.subprocess, "check_output", side_effect=[listener, version]):
                self.assertEqual(g.home_transport(True), expected)
        with mock.patch.object(g.shutil, "which") as lookup:
            self.assertEqual(g.home_transport(False), "Direct HTTPS")
            lookup.assert_not_called()

    @classmethod
    def setUpClass(cls):
        cls.folder = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.folder.cleanup)
        key, cert = (str(Path(cls.folder.name) / name) for name in ("key", "cert"))
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=313.cash", "-addext", "subjectAltName=DNS:313.cash",
                        "-keyout", key, "-out", cert], check=True, capture_output=True)
        cls.server = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        cls.server.load_cert_chain(cert, key)
        cls.cert = cert

    @contextlib.contextmanager
    def proxy(self, handler):
        errors = []
        with socket.socket() as server:
            server.bind(("127.0.0.1", 0))
            server.listen()
            server.settimeout(4)
            def serve():
                try:
                    sock, _ = server.accept()
                    with sock:
                        sock.settimeout(4)
                        handler(sock)
                except Exception as exc:
                    errors.append(exc)
            thread = threading.Thread(target=serve)
            thread.start()
            try:
                with mock.patch.object(g, "TOR_PROXY", server.getsockname()), mock.patch.object(
                        socket, "getaddrinfo", side_effect=AssertionError("local DNS used")):
                    yield
            finally:
                thread.join(5)
                self.assertFalse(thread.is_alive())
                if errors:
                    raise errors[0]

    def accept_socks(self, sock, host="313.cash", address_type=1):
        self.assertEqual(g.receive_exact(sock, 3), b"\x05\x01\x00")
        sock.sendall(b"\x05\x00")
        self.assertEqual(g.receive_exact(sock, 4), b"\x05\x01\x00\x03")
        self.assertEqual(g.receive_exact(sock, g.receive_exact(sock, 1)[0]), host.encode())
        self.assertEqual(g.receive_exact(sock, 2), struct.pack("!H", 443))
        bind_address = {1: bytes(4), 3: b"\x03tor", 4: bytes(16)}[address_type]
        sock.sendall(bytes([5, 0, 0, address_type]) + bind_address + bytes(2))

    def test_real_socks_domain_tls_and_signed_default_http(self):
        def handle(sock):
            self.accept_socks(sock)
            with self.server.wrap_socket(sock, server_side=True) as tls, tls.makefile("rb") as stream:
                self.assertTrue(stream.readline().startswith(b"POST /ghost/ledger-inbox/v1/"))
                headers = g.http.client.parse_headers(stream)
                self.assertEqual(headers["Host"], "313.cash")
                self.assertTrue(headers["X-Ghost-Signature"])
                self.assertEqual(json.loads(stream.read(int(headers["Content-Length"]))), {"action":"poll"})
                tls.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
        with self.proxy(handle), mock.patch.dict(os.environ, {"SSL_CERT_FILE": self.cert}), \
             mock.patch.object(g, "public_der", return_value=bytes(32)), \
             mock.patch.object(g, "key_operation", return_value=bytes(64)):
            self.assertEqual(g.inbox_call("poll", None, "public", "key"), {})

    def test_untrusted_certificate_and_wrong_host_are_rejected(self):
        for hostname, context, reply_type in (
                ("313.cash", ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT), 3),
                ("wrong.example", ssl.create_default_context(cafile=self.cert), 4)):
            def handle(sock):
                self.accept_socks(sock, hostname, reply_type)
                with self.assertRaises(ssl.SSLError):
                    self.server.wrap_socket(sock, server_side=True)
            with self.subTest(host=hostname), self.proxy(handle):
                conn = g.TorHTTPSConnection(hostname, timeout=4, context=context)
                with self.assertRaisesRegex(g.Refused, "TLS"):
                    conn.request("GET", "/")
                conn.close()

    def test_failed_or_truncated_negotiation_never_contacts_origin(self):
        for response in (b"", b"\x05\xff", b"\x05\x00\x05\x01\x00\x01", b"\x05\x00\x05\x00\x00\x09"):
            def handle(sock):
                g.receive_exact(sock, 3)
                sock.sendall(response[:2])
                if response[:2] == b"\x05\x00":
                    g.receive_exact(sock, 7 + len("313.cash"))
                    sock.sendall(response[2:])
            with self.subTest(reply=response), self.proxy(handle), self.assertRaises(g.Refused):
                g.TorHTTPSConnection("313.cash", timeout=3).connect()

    def test_missing_listener_fails_closed(self):
        with socket.socket() as offline, mock.patch.object(socket, "getaddrinfo", side_effect=AssertionError("direct lookup")):
            offline.bind(("127.0.0.1", 0))
            with mock.patch.object(g, "TOR_PROXY", offline.getsockname()), self.assertRaisesRegex(g.Refused, "Tor unavailable"):
                g.TorHTTPSConnection("313.cash", timeout=2).connect()

    def test_inbox_and_handset_choose_tor_on_every_new_invocation(self):
        with mock.patch.object(g, "readings", return_value={}), mock.patch.object(g, "inbox_call", return_value={}) as send, \
             contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            for mode, args in (("handset", ["--once"]), ("inbox", [])):
                for extra, tor in (([], True), (["--direct"], False), ([], True), (["--tor"], True)):
                    with mock.patch.object(sys, "argv", ["ghost", mode, *args, *extra]):
                        g.main()
                    self.assertIs(send.call_args.kwargs["tor"], tor)

    def test_detect_only_exact_wallet_names_and_offer_selection(self):
        with mock.patch.object(g.os, "name", "posix"), mock.patch.object(subprocess, "check_output",
                return_value="/opt/bitcoin/bin/bitcoind\notherdogecoind\nmaza-qt\nghost\n") as ps:
            self.assertEqual(g.running_wallets(), ["MAZA", "Bitcoin Core"])
            self.assertEqual(ps.call_args.args[0], ["ps", "-A", "-o", "comm="])
        with mock.patch.object(g,"running_wallets",return_value=["MAZA"]), mock.patch.object(sys.stdin,"isatty",return_value=True), \
             mock.patch("builtins.input",side_effect=["2","y"]), mock.patch.object(g,"run_tor") as start, contextlib.redirect_stdout(io.StringIO()) as out:
            g.setup_mode()
            self.assertIn("proxy=127.0.0.1:9050", out.getvalue())
            start.assert_called_once()

    def test_proxy_launcher_confines_listener_and_isolates_its_config(self):
        if os.name == "posix" and os.getuid() == 0:
            self.skipTest("The Tor launcher requires an ordinary user.")
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(g.Path, "home", return_value=Path(folder)), \
             mock.patch.object(g.shutil, "which", return_value="/usr/bin/tor"), \
             contextlib.redirect_stdout(io.StringIO()):
            def check(command):
                self.assertEqual(command[command.index("--SocksPort") + 1], "127.0.0.1:9050")
                self.assertEqual(command[command.index("--ControlPort") + 1], "0")
                self.assertEqual(command[command.index("--ClientOnly") + 1], "1")
                self.assertEqual(Path(command[command.index("-f") + 1]).read_bytes(), b"")
                self.assertEqual(command[command.index("--defaults-torrc") + 1], command[command.index("-f") + 1])
                return subprocess.CompletedProcess(command, 0)
            with mock.patch.object(subprocess, "run", side_effect=check):
                g.run_tor()

    def test_windows_discovery_uses_only_image_names(self):
        rows = '"bitcoin-qt.exe","52","Console","1","24 MB"\n"notdogecoind.exe","80","Console","1","23 MB"'
        with mock.patch.object(g.os, "name", "nt"), mock.patch.object(subprocess, "check_output", return_value=rows):
            self.assertEqual(g.running_wallets(), ["Bitcoin Core"])

    def test_missing_tor_gives_setup_instruction(self):
        with mock.patch.object(g.shutil, "which", return_value=None), self.assertRaisesRegex(g.Refused, "Install the Tor client"):
            g.run_tor()

"""Compare fresh and repeat loopback handshakes from a pinned Chrome and the installed wheel."""

import argparse
import base64
import hashlib
import json
import queue
import subprocess
import sys
import tempfile
from pathlib import Path


def wheel_samples(url, ca, name, rounds, profiles):
    from pyv8c import Browser, NativeError

    options = {"tls_profiles_path": profiles} if profiles else {}
    expected_ids = None
    if profiles:
        preset = json.loads(Path(profiles).read_text(encoding="utf-8"))["profiles"][name]
        if (
            preset.get("trust_anchors_scope") != "profile_roots"
            or preset["tls"].get("ca_pem") == ca
        ):
            expected_ids = preset["tls"].get("trust_anchors")
    with Browser(transport={"tls_profile": name}, **options) as browser:
        # Observe the unmodified offer before the local CA replaces the default roots.
        with browser.new_profile() as profile:
            page = profile.new_page()
            for _ in range(rounds):
                try:
                    page.request(url, timeout=5)
                except NativeError:
                    continue
                raise AssertionError("temporary certificate unexpectedly trusted")
        rows = []
        for _ in range(rounds):
            with browser.new_profile(transport={"tls": {"ca_pem": ca}}) as profile:
                if expected_ids is None:
                    assert "trust_anchors" not in profile.transport["tls"]
                else:
                    assert profile.transport["tls"]["trust_anchors"] == expected_ids
                page = profile.new_page()
                rows.append([json.loads(page.request(url, timeout=5).body) for _ in range(2)])
        return rows


def chrome_samples(browser, url, rounds):
    rows = []
    for _ in range(rounds):
        with browser.new_context() as context:
            page = context.new_page()
            page.set_default_timeout(8000)
            first = page.goto(url).json()
            repeat = page.evaluate("fetch('/', {cache:'no-store'}).then(r => r.json())")
            rows.append([first, repeat])
    return rows


def differences(chrome, wheel):
    # GREASE codepoints change per connection. Preserve their positions in algorithm lists.
    grease = range(0x0A0A, 0x10000, 0x1010)

    def normalized(sample):
        fields = {}
        for key, value in sample.items():
            if key in (
                "size",
                "extension_lengths",
                "negotiated_cipher",
                "negotiated_alpn",
                "version",
                "session_reused",
            ):
                continue
            if key == "extensions":
                value = sorted(-1 if n in grease else n for n in value)
            elif key in ("cipher", "curves", "sigalgs", "key_shares", "supported_versions"):
                value = [-1 if n in grease else n for n in value]
            elif key == "trust_anchors":
                value = sorted(value)
            fields[key] = value
        return fields

    def variants(rows, key):
        return {json.dumps(r.get(key)) for r in rows}

    left, right = [list(map(normalized, group)) for group in (chrome, wheel)]
    keys = set().union(*(row.keys() for row in left + right))
    return sorted(key for key in keys if variants(left, key) != variants(right, key))


def main():
    from client_hello import HelloServer, _capture
    from cryptography import x509
    from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat
    from fixture import certificate
    from playwright.sync_api import sync_playwright

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--chrome", required=True, type=Path)
    parser.add_argument("--profile", required=True)
    parser.add_argument("--python", required=True, type=Path)
    parser.add_argument("--profiles", type=Path)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    with tempfile.TemporaryDirectory() as work, sync_playwright() as pw:
        cert, key = certificate(Path(work), localhost=True)
        public = x509.load_pem_x509_certificate(cert.read_bytes()).public_key()
        spki = public.public_bytes(Encoding.DER, PublicFormat.SubjectPublicKeyInfo)
        pin = base64.b64encode(hashlib.sha256(spki).digest()).decode()
        # Scope the exception to this ephemeral loopback key, never the OS trust store.
        with (
            pw.chromium.launch(
                executable_path=args.chrome.resolve(),
                args=["--no-proxy-server", f"--ignore-certificate-errors-spki-list={pin}"],
            ) as browser,
            HelloServer(cert, key) as chrome_server,
            HelloServer(cert, key) as hello,
        ):
            report = {"chrome": browser.version, "profile": args.profile, "samples": {}}
            for host in ("localhost", "127.0.0.1"):
                url = f"https://{host}:{hello.server_port}/"
                # A browser may open additional connections after page.close().
                # Never include those offers among the wheel's rejected handshakes.
                chrome = chrome_samples(
                    browser, f"https://{host}:{chrome_server.server_port}/", args.rounds
                )
                offers = queue.Queue()

                def capture(sock, direction, version, content_type, msg_type, data):
                    initial = not hasattr(sock, "hello")
                    _capture(sock, direction, version, content_type, msg_type, data)
                    if initial and hasattr(sock, "hello"):
                        offers.put(sock.hello)

                hello.context._msg_callback = capture
                inputs = [
                    url,
                    cert.read_text(),
                    args.profile,
                    args.rounds,
                    str(args.profiles) if args.profiles else None,
                ]
                child = subprocess.run(
                    [args.python, "-I", Path(__file__).resolve(), "--client"],
                    text=True,
                    input=json.dumps(inputs),
                    stdout=subprocess.PIPE,
                    check=True,
                    timeout=15 * args.rounds,
                )
                wheel = json.loads(child.stdout)
                hello.context._msg_callback = _capture
                assert offers.qsize() == 3 * args.rounds, offers.qsize()
                default = [offers.get_nowait() for _ in range(args.rounds)]
                for pair in wheel:
                    for handshake in pair:
                        # The HTTP response serializes extension-number keys as strings.
                        offer = json.loads(json.dumps(offers.get_nowait()))
                        assert all(handshake[k] == v for k, v in offer.items()), handshake
                for first, repeat in chrome + wheel:
                    assert not first["session_reused"]
                    if args.profiles is None:
                        assert repeat["session_reused"], repeat
                    assert first["version"] == repeat["version"] == "TLSv1.3"
                diff = differences([row[0] for row in chrome], default)
                report["samples"][host] = {
                    "chrome": chrome,
                    "wheel": wheel,
                    "default": default,
                    "different_fields": diff,
                }
                print(host, "default ClientHello differences:", diff)
                print(
                    browser.version,
                    host,
                    "repeat handshakes resumed (Chrome, wheel):",
                    [sum(row[1]["session_reused"] for row in group) for group in (chrome, wheel)],
                )
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    if sys.argv[1:] == ["--client"]:
        print(json.dumps(wheel_samples(*json.load(sys.stdin))))
    else:
        main()

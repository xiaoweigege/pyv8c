"""Capture an installed Chrome ClientHello and generate a pyv8c TLS profile."""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

from client_hello import HelloServer
from cryptography import x509
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat
from fixture import certificate

ROOT = Path(__file__).resolve().parents[2]
CATALOG = ROOT / "src" / "pyv8c" / "tls_profiles.json"
GREASE = {value * 0x101 for value in range(0x0A, 0x100, 0x10)}
TLS13 = {
    0x1301: "TLS_AES_128_GCM_SHA256",
    0x1302: "TLS_AES_256_GCM_SHA384",
    0x1303: "TLS_CHACHA20_POLY1305_SHA256",
}
TLS12 = {
    0xC02B: "ECDHE-ECDSA-AES128-GCM-SHA256",
    0xC02F: "ECDHE-RSA-AES128-GCM-SHA256",
    0xC02C: "ECDHE-ECDSA-AES256-GCM-SHA384",
    0xC030: "ECDHE-RSA-AES256-GCM-SHA384",
    0xCCA9: "ECDHE-ECDSA-CHACHA20-POLY1305",
    0xCCA8: "ECDHE-RSA-CHACHA20-POLY1305",
    0xC013: "ECDHE-RSA-AES128-SHA",
    0xC014: "ECDHE-RSA-AES256-SHA",
    0x009C: "AES128-GCM-SHA256",
    0x009D: "AES256-GCM-SHA384",
    0x002F: "AES128-SHA",
    0x0035: "AES256-SHA",
}
GROUPS = {
    23: "P-256",
    24: "P-384",
    25: "P-521",
    29: "X25519",
    4588: "X25519MLKEM768",
    513: "MLKEM1024",
}
SIGNATURES = {
    0x0401: "rsa_pkcs1_sha256",
    0x0501: "rsa_pkcs1_sha384",
    0x0601: "rsa_pkcs1_sha512",
    0x0403: "ecdsa_secp256r1_sha256",
    0x0503: "ecdsa_secp384r1_sha384",
    0x0603: "ecdsa_secp521r1_sha512",
    0x0804: "rsa_pss_rsae_sha256",
    0x0805: "rsa_pss_rsae_sha384",
    0x0806: "rsa_pss_rsae_sha512",
    0x0807: "ed25519",
    0x0904: "mldsa44",
    0x0905: "mldsa65",
    0x0906: "mldsa87",
}


def find_chrome(explicit: Path | None) -> Path:
    if explicit is not None:
        return explicit.expanduser().resolve(strict=True)
    candidates = []
    if os.name == "nt":
        import winreg

        for key_name in (
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe",
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe",
        ):
            try:
                with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, key_name) as key:
                    candidates.append(Path(winreg.QueryValue(key, None)))
            except OSError:
                pass
        for root in (
            os.environ.get("PROGRAMFILES"),
            os.environ.get("PROGRAMFILES(X86)"),
            os.environ.get("LOCALAPPDATA"),
        ):
            if root:
                candidates.append(Path(root) / "Google/Chrome/Application/chrome.exe")
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    raise FileNotFoundError("Chrome not found; pass --chrome PATH")


def chrome_version(executable: Path) -> str:
    result = subprocess.run(
        [str(executable), "--version"], capture_output=True, text=True, timeout=10, check=True
    )
    match = re.search(r"\b(\d+\.\d+\.\d+\.\d+)\b", result.stdout + result.stderr)
    if not match:
        raise RuntimeError(f"Could not read Chrome version: {result.stdout} {result.stderr}")
    return match.group(1)


def capture(executable: Path, rounds: int) -> list[dict[str, Any]]:
    from playwright.sync_api import sync_playwright

    with tempfile.TemporaryDirectory(prefix="pyv8c-chrome-tls-") as temporary:
        cert, key = certificate(Path(temporary), localhost=True)
        public = x509.load_pem_x509_certificate(cert.read_bytes()).public_key()
        spki = public.public_bytes(Encoding.DER, PublicFormat.SubjectPublicKeyInfo)
        pin = base64.b64encode(hashlib.sha256(spki).digest()).decode("ascii")
        with HelloServer(cert, key) as server, sync_playwright() as playwright:
            with playwright.chromium.launch(
                executable_path=str(executable),
                args=["--no-proxy-server", f"--ignore-certificate-errors-spki-list={pin}"],
            ) as browser:
                for _ in range(rounds):
                    with browser.new_context() as context:
                        page = context.new_page()
                        response = page.goto(
                            server.url, wait_until="domcontentloaded", timeout=10000
                        )
                        if response is None or response.status != 200:
                            raise RuntimeError(f"Chrome loopback request failed: {response}")
                        page.close()
        if len(server.offers) < rounds:
            raise RuntimeError(f"Captured {len(server.offers)} ClientHellos; expected {rounds}")
        return list(server.offers[:rounds])


def map_ids(values: list[int], mapping: dict[int, str], field: str) -> list[str]:
    unknown = [value for value in values if value not in GREASE and value not in mapping]
    if unknown:
        ids = ", ".join(f"0x{value:04x}" for value in unknown)
        raise ValueError(f"Chrome offered unmapped {field} IDs: {ids}")
    return list(dict.fromkeys(mapping[value] for value in values if value not in GREASE))


def build_profile(
    name: str, version: str, offers: list[dict[str, Any]], executable: Path
) -> dict[str, Any]:
    hello = offers[0]
    cipher_ids = [value for value in hello["cipher"] if value not in GREASE]
    tls13 = [value for value in cipher_ids if value in TLS13]
    tls12 = [value for value in cipher_ids if value not in TLS13]
    tls12_names = map_ids(tls12, TLS12, "TLS 1.2 cipher")
    tls13_names = map_ids(tls13, TLS13, "TLS 1.3 cipher")
    groups = map_ids(hello.get("curves", []), GROUPS, "supported group")
    shares = map_ids(hello.get("key_shares", []), GROUPS, "key share")
    signatures = map_ids(hello.get("sigalgs", []), SIGNATURES, "signature algorithm")
    if any(name not in groups for name in shares):
        raise ValueError("Chrome key shares are not a subset of supported groups")
    extensions = set(hello.get("extensions", []))
    tls: dict[str, Any] = {
        "cipher_suites": {"tls12": tls12_names, "tls13": tls13_names},
        "curves": groups,
        "key_shares": shares,
        "sigalgs": signatures,
        "alpn_protocols": hello.get("alpn", []),
        "grease": any(
            value in GREASE
            for field in ("cipher", "curves", "sigalgs", "supported_versions")
            for value in hello.get(field, [])
        ),
        "grease_sigalgs": any(value in GREASE for value in hello.get("sigalgs", [])),
        "permute_extensions": len({tuple(item.get("extensions", [])) for item in offers}) > 1,
    }
    if 5 in extensions:
        tls["ocsp_stapling"] = True
    if 18 in extensions:
        tls["signed_cert_timestamps"] = True
    if 35 in extensions:
        tls["session_ticket"] = True
    if 41 in extensions or 35 in extensions:
        tls["pre_shared_key"] = True
    if 16 in extensions:
        tls["alpn_protocols"] = hello.get("alpn", [])
    if 17513 in extensions or 17613 in extensions:
        tls["alps_protocols"] = hello.get("alps", [])
        tls["alps_use_new_codepoint"] = 17613 in extensions
    if 27 in extensions:
        compression = hello.get("certificate_compression", [])
        if any(value != 2 for value in compression):
            raise ValueError(f"Chrome certificate compression IDs are not supported: {compression}")
        tls["certificate_compression"] = ["brotli"] if 2 in compression else []
    if 0xCA34 in extensions:
        tls["trust_anchors"] = hello.get("trust_anchors", [])
    if 65037 in extensions:
        ech = (hello.get("ech_kdf"), hello.get("ech_aead"))
        policies = {(1, 1): "aes_128_gcm", (1, 3): "chacha20_poly1305"}
        if ech not in policies:
            raise ValueError(f"Chrome ECH GREASE parameters are not supported: {ech}")
        tls["ech_grease"] = policies[ech]
    if 65281 in extensions:
        tls["renegotiation"] = True
    if 28 in extensions and "record_size_limit" in hello:
        tls["record_size_limit"] = hello["record_size_limit"]
    if 34 in extensions and "delegated_credentials" in hello:
        tls["delegated_credentials"] = map_ids(
            hello["delegated_credentials"], SIGNATURES, "delegated credential"
        )
    if 4832 in extensions and "server_padding" in hello:
        tls["server_padding"] = hello["server_padding"]
    profile: dict[str, Any] = {
        "metadata": {
            "browser": "Chrome",
            "version": version,
            "source": "captured from installed Chrome ClientHello",
        },
        "tls": tls,
    }
    if tls.get("trust_anchors"):
        profile["trust_anchors_scope"] = "profile_roots"
    return profile


def update_catalog(path: Path, name: str, profile: dict[str, Any]) -> None:
    catalog = json.loads(path.read_text(encoding="utf-8"))
    if catalog.get("schema_version") != 1 or not isinstance(catalog.get("profiles"), dict):
        raise ValueError(f"invalid TLS profile catalog: {path}")
    catalog["profiles"][name] = profile
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(json.dumps(catalog, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    temporary.replace(path)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--chrome", type=Path, help="installed Chrome executable; auto-detected by default"
    )
    parser.add_argument("--name", help="profile name; defaults to chrome<major>")
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--output", type=Path, help="write a standalone TLS catalog")
    parser.add_argument(
        "--update-catalog", type=Path, help="insert or replace this profile in a catalog"
    )
    args = parser.parse_args()
    if args.rounds < 2:
        parser.error("--rounds must be at least 2")
    try:
        executable = find_chrome(args.chrome)
        version = chrome_version(executable)
        name = args.name or f"chrome{version.split('.', 1)[0]}"
        profile = build_profile(name, version, capture(executable, args.rounds), executable)
        catalog = {"schema_version": 1, "profiles": {name: profile}}
        if args.update_catalog:
            update_catalog(args.update_catalog, name, profile)
        if args.output:
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(
                json.dumps(catalog, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
            )
        if not args.output and not args.update_catalog:
            print(json.dumps(catalog, ensure_ascii=False, indent=2))
        print(
            f"Captured {args.rounds} ClientHellos from Chrome {version}; generated {name}",
            file=sys.stderr,
        )
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()

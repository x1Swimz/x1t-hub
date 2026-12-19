"""Temporary local HTTPS loopback server for download parity & CDN benchmarks."""
from __future__ import annotations

import argparse
import http.server
import json
import os
import shutil
import signal
import ssl
import subprocess
import sys
import tempfile
import threading
from functools import partial
from pathlib import Path


def find_openssl() -> str:
    for cand in (
        shutil.which("openssl"),
        r"C:\Program Files\Git\usr\bin\openssl.exe",
        r"C:\Program Files (x86)\Git\usr\bin\openssl.exe",
    ):
        if cand and Path(cand).is_file():
            return cand
    raise FileNotFoundError("openssl binary not found for loopback TLS certificate generation")


def generate_self_signed_cert(cert_dir: Path) -> tuple[Path, Path, Path]:
    ca_cert = cert_dir / "ca.pem"
    ca_key = cert_dir / "ca-key.pem"
    srv_cert = cert_dir / "srv.pem"
    srv_key = cert_dir / "srv-key.pem"
    srv_csr = cert_dir / "srv.csr"
    ext_cnf = cert_dir / "ext.cnf"
    openssl = find_openssl()

    for cmd in (
        [
            openssl, "req", "-x509", "-newkey", "rsa:2048", "-nodes",
            "-keyout", str(ca_key), "-out", str(ca_cert),
            "-days", "1", "-subj", "/CN=x1t-loopback-ca",
            "-addext", "basicConstraints=critical,CA:TRUE",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign",
        ],
        [
            openssl, "req", "-newkey", "rsa:2048", "-nodes",
            "-keyout", str(srv_key), "-out", str(srv_csr),
            "-subj", "/CN=127.0.0.1",
        ],
    ):
        proc = subprocess.run(cmd, capture_output=True, text=True)
        if proc.returncode != 0:
            raise RuntimeError(f"openssl failed: {proc.stderr.strip()}")

    ext_cnf.write_text(
        "basicConstraints=critical,CA:FALSE\n"
        "keyUsage=critical,digitalSignature,keyEncipherment\n"
        "extendedKeyUsage=serverAuth\n"
        "subjectAltName=IP:127.0.0.1,DNS:localhost\n",
        encoding="utf-8",
    )
    proc = subprocess.run(
        [
            openssl, "x509", "-req",
            "-in", str(srv_csr),
            "-CA", str(ca_cert),
            "-CAkey", str(ca_key),
            "-CAcreateserial",
            "-out", str(srv_cert),
            "-days", "1",
            "-extfile", str(ext_cnf),
        ],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"openssl x509 sign failed: {proc.stderr.strip()}")
    return ca_cert, srv_cert, srv_key


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:
        pass


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", required=True, type=Path)
    parser.add_argument("--ready-file", required=True, type=Path)
    parser.add_argument("--http-only", action="store_true")
    args = parser.parse_args()

    tmp_dir = Path(tempfile.mkdtemp(prefix="x1t_loopback_"))
    httpd = None
    try:
        handler = partial(QuietHandler, directory=str(args.root))
        httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        cert_path_str = ""
        scheme = "http"
        if not args.http_only:
            ca_path, srv_path, key_path = generate_self_signed_cert(tmp_dir)
            ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            ctx.load_cert_chain(str(srv_path), str(key_path))
            httpd.socket = ctx.wrap_socket(httpd.socket, server_side=True)
            cert_path_str = str(ca_path)
            scheme = "https"

        port = httpd.server_address[1]
        info = {
            "scheme": scheme,
            "port": port,
            "url_base": f"{scheme}://127.0.0.1:{port}",
            "cert": cert_path_str,
        }
        tmp_ready = args.ready_file.with_suffix(".tmp")
        tmp_ready.write_text(json.dumps(info), encoding="utf-8")
        os.replace(tmp_ready, args.ready_file)

        stop_event = threading.Event()

        def _stop(_sig: int, _frame: object) -> None:
            stop_event.set()
            if httpd is not None:
                threading.Thread(target=httpd.shutdown, daemon=True).start()

        signal.signal(signal.SIGTERM, _stop)
        signal.signal(signal.SIGINT, _stop)

        def _watch_stdin() -> None:
            try:
                sys.stdin.read()
            except Exception:
                pass
            _stop(0, None)

        threading.Thread(target=_watch_stdin, daemon=True).start()
        httpd.serve_forever(poll_interval=0.2)
    finally:
        if httpd is not None:
            httpd.server_close()
        shutil.rmtree(tmp_dir, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

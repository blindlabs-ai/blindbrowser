#!/usr/bin/env python3
"""External Headless Chromium P* Reference Canary Harness for blindbrowser.

Serves cached HTML + external script snapshots from a local loopback HTTP
server (127.0.0.1:0) with outbound network requests blocked so headless
Chromium (P*) and blindbrowser are compared on bit-identical bytes without
live-network drift. Pure Python 3 stdlib only, 7-bit ASCII.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import http.server
import io
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import socket
import socketserver
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time
from typing import Any, Dict, List, Optional, Tuple
import unittest
import urllib.error
import urllib.parse
import urllib.request

REPO_ROOT = Path(
    os.environ.get("BLINDBROWSER_ROOT") or Path(__file__).resolve().parent.parent
)
DEFAULT_CACHE_DIR = Path("/tmp/top100_cache")
DEFAULT_JUDGE_JSON = Path("/tmp/top100_v005_final_judge.json")
DEFAULT_OUT_PATH = Path("/tmp/chromium_pstar_v006_baseline.json")

DEFAULT_CANARY_SITES: List[str] = [
    "youtube",
    "twitch",
    "reddit",
    "github",
    "wikipedia",
    "npr",
    "bbc",
    "hackernews",
    "pinterest",
    "blindlabs",
]

CHROMIUM_CANDIDATES: List[str] = [
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "brave-browser",
    "microsoft-edge",
]

WS_MAGIC_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"

PROBE_DOM_JS = r"""(() => {
  let domNodes = 0;
  const it = document.createNodeIterator(document, NodeFilter.SHOW_ALL);
  let node;
  while ((node = it.nextNode())) {
    if (node.nodeType !== 3 || (node.nodeValue && node.nodeValue.trim().length > 0)) {
      domNodes += 1;
    }
  }
  const elemNodes = document.querySelectorAll("*").length;
  const rawInner = document.body ? (document.body.innerText || "") : "";
  const visibleChars = rawInner.replace(/\s+/g, "").length;
  const links = document.querySelectorAll("a[href]").length;
  const images = document.querySelectorAll("img").length;
  const title = String(document.title || "");
  return JSON.stringify({
    final_url: String(location.href || ""),
    title: title,
    dom_nodes: domNodes,
    element_nodes: elemNodes,
    visible_text_chars: visibleChars,
    links: links,
    images: images
  });
})()"""


def to_ascii(text: str, max_len: int = 160) -> str:
    """Normalize text to printable 7-bit ASCII truncated to max_len."""
    out: List[str] = []
    for ch in text:
        if len(out) >= max_len:
            break
        code = ord(ch)
        if 0x20 <= code <= 0x7E:
            out.append(ch)
        elif ch in "\n\r\t":
            out.append(" ")
        else:
            out.append("?")
    return " ".join("".join(out).split())


def probe_binary_version(binary_path: str) -> str:
    """Query --version of a local browser executable safely."""
    try:
        proc = subprocess.run(
            [binary_path, "--version"],
            capture_output=True,
            text=True,
            timeout=5,
        )
        raw = (proc.stdout or proc.stderr or "").strip()
        return to_ascii(raw, 120) or "unknown"
    except (OSError, subprocess.SubprocessError) as exc:
        return f"error:{to_ascii(str(exc), 80)}"


def detect_browsers(
    explicit_bin: Optional[str] = None,
    env: Optional[Dict[str, str]] = None,
) -> Dict[str, Any]:
    """Discover local headless-capable Chromium and auxiliary browser tools."""
    search_env = env if env is not None else dict(os.environ)
    path_val = search_env.get("PATH", "")

    def which_in(name: str) -> Optional[str]:
        if os.path.isabs(name):
            return name if os.path.isfile(name) and os.access(name, os.X_OK) else None
        return shutil.which(name, path=path_val)

    chromium_found: List[Dict[str, str]] = []
    candidates: List[str] = []
    env_override = search_env.get("BLINDBROWSER_CHROME_BIN", "").strip()
    if explicit_bin:
        candidates.append(explicit_bin)
    elif env_override:
        candidates.append(env_override)
    candidates.extend(CHROMIUM_CANDIDATES)

    seen_paths = set()
    for cand in candidates:
        resolved = which_in(cand)
        if resolved and resolved not in seen_paths:
            seen_paths.add(resolved)
            chromium_found.append(
                {
                    "name": Path(resolved).name,
                    "path": resolved,
                    "version": probe_binary_version(resolved),
                }
            )

    auxiliary: Dict[str, Optional[str]] = {}
    for aux in ("firefox", "playwright"):
        auxiliary[aux] = which_in(aux)

    primary = chromium_found[0] if chromium_found else None
    return {
        "chromium_available": primary is not None,
        "primary_chromium": primary,
        "all_chromium": chromium_found,
        "auxiliary": auxiliary,
    }


def loopback_get(url: str, timeout_s: float = 10.0) -> bytes:
    """Fetch bytes from local loopback HTTP without proxy interference."""
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(url, timeout=timeout_s) as resp:
        return resp.read()


class _ThreadingLoopbackServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True


class LoopbackSnapshotServer:
    """Serves cached HTML and external script files over 127.0.0.1:0."""

    def __init__(self, cache_dir: Path) -> None:
        self.cache_dir = cache_dir.resolve()
        self._server: Optional[_ThreadingLoopbackServer] = None
        self._thread: Optional[threading.Thread] = None
        self.port: int = 0

    def __enter__(self) -> "LoopbackSnapshotServer":
        cache_root = self.cache_dir

        class SnapshotHandler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, fmt: str, *args: Any) -> None:
                return

            def do_GET(self) -> None:
                parsed = urllib.parse.urlparse(self.path)
                parts = [p for p in parsed.path.split("/") if p]
                if len(parts) < 3 or parts[0] != "sites":
                    self._send_text(404, "not found")
                    return
                site_id = parts[1]
                if ".." in parts or any(not re.fullmatch(r"[A-Za-z0-9._-]+", seg) for seg in parts[1:]):
                    self._send_text(403, "forbidden")
                    return
                rel_parts = parts[2:]
                if rel_parts == ["index.html"]:
                    target = (cache_root / site_id / "index.html").resolve()
                    ctype = "text/html; charset=utf-8"
                elif rel_parts == ["manifest.json"]:
                    target = (cache_root / site_id / "manifest.json").resolve()
                    ctype = "application/json; charset=utf-8"
                elif rel_parts == ["manifest.tsv"]:
                    target = (cache_root / site_id / "manifest.tsv").resolve()
                    ctype = "text/plain; charset=utf-8"
                elif rel_parts == ["eff_url.txt"]:
                    target = (cache_root / site_id / "eff_url.txt").resolve()
                    ctype = "text/plain; charset=utf-8"
                elif len(rel_parts) == 2 and rel_parts[0] == "ext":
                    target = (cache_root / site_id / "ext" / rel_parts[1]).resolve()
                    ctype = "application/javascript; charset=utf-8"
                else:
                    self._send_text(404, "not found")
                    return

                site_root = (cache_root / site_id).resolve()
                try:
                    target.relative_to(site_root)
                except ValueError:
                    self._send_text(403, "forbidden")
                    return
                if not target.is_file():
                    self._send_text(404, "missing")
                    return
                payload = target.read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(payload)))
                self.send_header("Cache-Control", "no-store")
                self.send_header("Access-Control-Allow-Origin", "*")
                self.end_headers()
                self.wfile.write(payload)

            def _send_text(self, code: int, msg: str) -> None:
                body = msg.encode("ascii", errors="replace")
                self.send_response(code)
                self.send_header("Content-Type", "text/plain; charset=ascii")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self._server = _ThreadingLoopbackServer(("127.0.0.1", 0), SnapshotHandler)
        self.port = int(self._server.server_address[1])
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)
        self._thread.start()
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        if self._server is not None:
            self._server.shutdown()
            self._server.server_close()
            self._server = None
        if self._thread is not None:
            self._thread.join(timeout=2.0)
            self._thread = None

    def site_url(self, site_id: str, rel_path: str) -> str:
        clean_rel = rel_path.lstrip("/")
        return f"http://127.0.0.1:{self.port}/sites/{site_id}/{clean_rel}"


def encode_ws_frame(payload: bytes, opcode: int = 0x1, mask: bool = True) -> bytes:
    """Encode a single RFC 6455 WebSocket frame."""
    n = len(payload)
    header = bytearray([0x80 | (opcode & 0x0F)])
    mask_bit = 0x80 if mask else 0x00
    if n < 126:
        header.append(mask_bit | n)
    elif n < 65536:
        header.append(mask_bit | 126)
        header.extend(struct.pack("!H", n))
    else:
        header.append(mask_bit | 127)
        header.extend(struct.pack("!Q", n))
    if mask:
        key = os.urandom(4)
        header.extend(key)
        masked = bytes(b ^ key[i & 3] for i, b in enumerate(payload))
        return bytes(header) + masked
    return bytes(header) + payload


def _recv_exact(sock: socket.socket, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(n - len(buf))
        if not chunk:
            raise EOFError("websocket stream closed")
        buf.extend(chunk)
    return bytes(buf)


def decode_ws_message(sock: socket.socket) -> Tuple[int, bytes]:
    """Read one complete RFC 6455 message (handling fragmentation and pings)."""
    fragments: List[bytes] = []
    msg_opcode: Optional[int] = None
    while True:
        b1, b2 = _recv_exact(sock, 2)
        fin = (b1 >> 7) & 1
        opcode = b1 & 0x0F
        length = b2 & 0x7F
        if length == 126:
            length = struct.unpack("!H", _recv_exact(sock, 2))[0]
        elif length == 127:
            length = struct.unpack("!Q", _recv_exact(sock, 8))[0]
        if b2 & 0x80:
            mask_key = _recv_exact(sock, 4)
            raw = _recv_exact(sock, length)
            payload = bytes(b ^ mask_key[i & 3] for i, b in enumerate(raw))
        else:
            payload = _recv_exact(sock, length)

        if opcode == 0x8:
            raise EOFError("websocket close frame")
        if opcode == 0x9:
            sock.sendall(encode_ws_frame(payload, opcode=0xA, mask=True))
            continue
        if opcode == 0xA:
            continue
        if msg_opcode is None:
            msg_opcode = opcode
        fragments.append(payload)
        if fin:
            return (msg_opcode, b"".join(fragments))


class CdpClient:
    """Minimal pure-stdlib Chrome DevTools Protocol client over RFC 6455."""

    def __init__(self, ws_url: str, timeout_s: float = 10.0) -> None:
        parsed = urllib.parse.urlparse(ws_url)
        host = parsed.hostname or "127.0.0.1"
        port = parsed.port or 80
        path = parsed.path or "/"
        if parsed.query:
            path = f"{path}?{parsed.query}"

        self._sock = socket.create_connection((host, port), timeout=timeout_s)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        handshake = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n\r\n"
        ).encode("ascii")
        self._sock.sendall(handshake)

        raw = b""
        while b"\r\n\r\n" not in raw:
            chunk = self._sock.recv(4096)
            if not chunk:
                raise RuntimeError("CDP websocket handshake failed")
            raw += chunk
        head = raw.split(b"\r\n\r\n", 1)[0].decode("latin-1", errors="replace")
        if " 101 " not in head.splitlines()[0]:
            raise RuntimeError(f"CDP websocket rejected: {to_ascii(head, 120)}")
        expected_accept = base64.b64encode(
            hashlib.sha1((key + WS_MAGIC_GUID).encode("ascii")).digest()
        ).decode("ascii")
        if expected_accept not in head:
            raise RuntimeError("CDP websocket Sec-WebSocket-Accept mismatch")
        self._msg_id = 0

    def settimeout(self, timeout_s: float) -> None:
        self._sock.settimeout(timeout_s)

    def send(self, method: str, params: Optional[Dict[str, Any]] = None) -> int:
        self._msg_id += 1
        payload = json.dumps(
            {"id": self._msg_id, "method": method, "params": params or {}},
            ensure_ascii=True,
        ).encode("utf-8")
        self._sock.sendall(encode_ws_frame(payload, opcode=0x1, mask=True))
        return self._msg_id

    def recv_json(self) -> Dict[str, Any]:
        _op, payload = decode_ws_message(self._sock)
        return json.loads(payload.decode("utf-8", errors="replace"))

    def close(self) -> None:
        try:
            self._sock.sendall(encode_ws_frame(b"", opcode=0x8, mask=True))
        except OSError:
            pass
        try:
            self._sock.close()
        except OSError:
            pass


def _load_site_bundle_meta(
    server: LoopbackSnapshotServer,
    site_id: str,
    cache_dir: Path,
) -> Tuple[str, Dict[str, str]]:
    """Load effective URL and script URL->loopback URL mapping via loopback."""
    site_dir = cache_dir / site_id
    if not (site_dir / "index.html").is_file():
        raise FileNotFoundError(f"missing index.html for site={site_id}")

    script_map: Dict[str, str] = {}
    eff_url = ""
    if (site_dir / "manifest.json").is_file():
        manifest = json.loads(
            loopback_get(server.site_url(site_id, "manifest.json")).decode("utf-8")
        )
        eff_url = str(manifest.get("eff_url") or manifest.get("url") or "").strip()
        for entry in manifest.get("scripts", []):
            if entry.get("status") == "ok" and entry.get("url") and entry.get("rel"):
                script_map[str(entry["url"])] = server.site_url(site_id, str(entry["rel"]))
    else:
        if (site_dir / "eff_url.txt").is_file():
            eff_url = loopback_get(server.site_url(site_id, "eff_url.txt")).decode(
                "utf-8", errors="replace"
            ).strip()
        if (site_dir / "manifest.tsv").is_file():
            tsv = loopback_get(server.site_url(site_id, "manifest.tsv")).decode(
                "utf-8", errors="replace"
            )
            for line in tsv.splitlines():
                parts = line.split("\t", 3)
                if len(parts) == 4 and parts[0] == "ok":
                    script_map[parts[3]] = server.site_url(site_id, parts[2])

    if not eff_url:
        eff_url = f"https://{site_id}.example/"
    return eff_url, script_map


def _wait_cdp_port(proc: subprocess.Popen[str], timeout_s: float) -> int:
    """Wait up to timeout_s for Chrome's DevTools listening ws:// URL on stderr."""
    assert proc.stderr is not None
    sel = selectors.DefaultSelector()
    sel.register(proc.stderr, selectors.EVENT_READ)
    deadline = time.monotonic() + timeout_s
    buf = ""
    try:
        while time.monotonic() < deadline:
            remaining = max(0.05, deadline - time.monotonic())
            events = sel.select(timeout=min(0.25, remaining))
            if not events:
                if proc.poll() is not None:
                    break
                continue
            chunk = os.read(proc.stderr.fileno(), 4096).decode("utf-8", errors="replace")
            if not chunk:
                break
            buf += chunk
            match = re.search(r"ws://127\.0\.0\.1:(\d+)/", buf)
            if match:
                return int(match.group(1))
    finally:
        sel.close()
    raise RuntimeError(f"chromium failed to expose CDP port: {to_ascii(buf, 160)}")


def evaluate_chromium_site(
    chrome_bin: str,
    server: LoopbackSnapshotServer,
    site_id: str,
    cache_dir: Path,
    timeout_s: float = 15.0,
    settle_ms: int = 1200,
) -> Dict[str, Any]:
    """Run headless Chromium P* on one site's loopback-served snapshot."""
    t0 = time.monotonic()
    eff_url, script_map = _load_site_bundle_meta(server, site_id, cache_dir)
    index_loopback_url = server.site_url(site_id, "index.html")
    html_bytes = loopback_get(index_loopback_url)
    ext_bytes_cache: Dict[str, bytes] = {}
    for orig_url, lb_url in script_map.items():
        ext_bytes_cache[orig_url] = loopback_get(lb_url)

    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as user_dir:
        cmd = [
            chrome_bin,
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--disable-dev-shm-usage",
            "--disable-extensions",
            "--disable-background-networking",
            "--no-first-run",
            "--disable-default-apps",
            "--mute-audio",
            "--window-size=1280,720",
            "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1",
            "--remote-debugging-port=0",
            f"--user-data-dir={user_dir}",
            "about:blank",
        ]
        proc = subprocess.Popen(
            cmd,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )
        client: Optional[CdpClient] = None
        try:
            cdp_port = _wait_cdp_port(proc, min(8.0, timeout_s))
            pages = json.loads(
                loopback_get(f"http://127.0.0.1:{cdp_port}/json/list", timeout_s=5.0).decode(
                    "utf-8"
                )
            )
            page_targets = [p for p in pages if p.get("type") == "page"]
            if not page_targets:
                raise RuntimeError("no CDP page target exposed by headless chromium")
            ws_url = page_targets[0]["webSocketDebuggerUrl"]

            client = CdpClient(ws_url, timeout_s=5.0)
            client.send("Page.enable")
            client.send("Runtime.enable")
            client.send("Log.enable")
            client.send("Fetch.enable", {"patterns": [{"urlPattern": "*", "requestStage": "Request"}]})
            client.send("Page.navigate", {"url": eff_url})
            client.settimeout(0.2)

            deadline = time.monotonic() + timeout_s
            force_eval_at = time.monotonic() + min(timeout_s * 0.65, 6.0)
            load_fired_at: Optional[float] = None
            eval_id: Optional[int] = None
            doc_hits = 0
            fulfilled_requests = 0
            blocked_requests = 0
            console_errors: List[str] = []
            metrics: Optional[Dict[str, Any]] = None

            while time.monotonic() < deadline:
                now = time.monotonic()
                if eval_id is None:
                    ready = (load_fired_at is not None and (now - load_fired_at) * 1000.0 >= settle_ms)
                    if ready or now >= force_eval_at:
                        eval_id = client.send(
                            "Runtime.evaluate",
                            {"expression": PROBE_DOM_JS, "returnByValue": True},
                        )

                try:
                    msg = client.recv_json()
                except socket.timeout:
                    continue
                except EOFError:
                    break

                if eval_id is not None and msg.get("id") == eval_id:
                    res = msg.get("result", {}).get("result", {})
                    if "value" in res:
                        metrics = json.loads(res["value"])
                    break

                method = msg.get("method")
                if method == "Page.loadEventFired":
                    if load_fired_at is None:
                        load_fired_at = time.monotonic()
                elif method == "Runtime.exceptionThrown":
                    ed = msg.get("params", {}).get("exceptionDetails", {})
                    desc = ed.get("exception", {}).get("description", "") or ed.get("text", "exception")
                    console_errors.append(to_ascii(str(desc), 140))
                elif method == "Runtime.consoleAPICalled":
                    params = msg.get("params", {})
                    if params.get("type") == "error":
                        args = [
                            str(a.get("value", a.get("description", "")))
                            for a in params.get("args", [])
                        ]
                        console_errors.append(to_ascii("console.error: " + " ".join(args), 140))
                elif method == "Log.entryAdded":
                    entry = msg.get("params", {}).get("entry", {})
                    if entry.get("level") == "error":
                        console_errors.append(to_ascii(str(entry.get("text", "log.error")), 140))
                elif method == "Fetch.requestPaused":
                    params = msg["params"]
                    rid = params["requestId"]
                    req_url = params["request"]["url"]
                    res_type = params.get("resourceType", "")
                    if res_type == "Document" and doc_hits == 0 and req_url.rstrip("/") == eff_url.rstrip("/"):
                        doc_hits += 1
                        fulfilled_requests += 1
                        client.send(
                            "Fetch.fulfillRequest",
                            {
                                "requestId": rid,
                                "responseCode": 200,
                                "responseHeaders": [
                                    {"name": "Content-Type", "value": "text/html; charset=utf-8"}
                                ],
                                "body": base64.b64encode(html_bytes).decode("ascii"),
                            },
                        )
                    elif res_type == "Document":
                        # Return 204 so self-redirecting JS/forms do not replace rendered DOM.
                        client.send(
                            "Fetch.fulfillRequest",
                            {"requestId": rid, "responseCode": 204, "responseHeaders": [], "body": ""},
                        )
                    elif req_url in ext_bytes_cache:
                        fulfilled_requests += 1
                        client.send(
                            "Fetch.fulfillRequest",
                            {
                                "requestId": rid,
                                "responseCode": 200,
                                "responseHeaders": [
                                    {"name": "Content-Type", "value": "application/javascript; charset=utf-8"},
                                    {"name": "Access-Control-Allow-Origin", "value": "*"},
                                ],
                                "body": base64.b64encode(ext_bytes_cache[req_url]).decode("ascii"),
                            },
                        )
                    else:
                        blocked_requests += 1
                        client.send(
                            "Fetch.failRequest",
                            {"requestId": rid, "errorReason": "BlockedByClient"},
                        )

            elapsed_ms = int((time.monotonic() - t0) * 1000)
            if metrics is None:
                return {
                    "site_id": site_id,
                    "status": "timeout",
                    "eff_url": eff_url,
                    "chromium_dom_nodes": 0,
                    "chromium_element_nodes": 0,
                    "chromium_visible_text_chars": 0,
                    "chromium_links": 0,
                    "chromium_images": 0,
                    "chromium_title": "",
                    "chromium_console_errors": len(console_errors),
                    "chromium_console_error_samples": console_errors[:5],
                    "fulfilled_loopback_requests": fulfilled_requests,
                    "blocked_external_requests": blocked_requests,
                    "elapsed_ms": elapsed_ms,
                }

            return {
                "site_id": site_id,
                "status": "ok",
                "eff_url": eff_url,
                "final_url": to_ascii(str(metrics.get("final_url", "")), 200),
                "chromium_dom_nodes": int(metrics.get("dom_nodes", 0)),
                "chromium_element_nodes": int(metrics.get("element_nodes", 0)),
                "chromium_visible_text_chars": int(metrics.get("visible_text_chars", 0)),
                "chromium_links": int(metrics.get("links", 0)),
                "chromium_images": int(metrics.get("images", 0)),
                "chromium_title": to_ascii(str(metrics.get("title", "")), 120),
                "chromium_console_errors": len(console_errors),
                "chromium_console_error_samples": console_errors[:5],
                "fulfilled_loopback_requests": fulfilled_requests,
                "blocked_external_requests": blocked_requests,
                "elapsed_ms": elapsed_ms,
            }
        finally:
            if client is not None:
                client.close()
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)


def eval_blindbrowser_via_loopback(
    bb_driver: Path,
    server: LoopbackSnapshotServer,
    site_id: str,
    cache_dir: Path,
    timeout_s: float = 25.0,
) -> Dict[str, Any]:
    """Run blindbrowser sweep driver on bytes fetched from the loopback HTTP server."""
    site_src = cache_dir / site_id
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as stage:
        stage_dir = Path(stage)
        (stage_dir / "ext").mkdir(parents=True, exist_ok=True)
        (stage_dir / "index.html").write_bytes(
            loopback_get(server.site_url(site_id, "index.html"))
        )
        if (site_src / "eff_url.txt").is_file():
            (stage_dir / "eff_url.txt").write_bytes(
                loopback_get(server.site_url(site_id, "eff_url.txt"))
            )
        if (site_src / "manifest.tsv").is_file():
            tsv_bytes = loopback_get(server.site_url(site_id, "manifest.tsv"))
            (stage_dir / "manifest.tsv").write_bytes(tsv_bytes)
            for line in tsv_bytes.decode("utf-8", errors="replace").splitlines():
                parts = line.split("\t", 3)
                if len(parts) == 4 and parts[0] == "ok":
                    rel = parts[2]
                    (stage_dir / rel).write_bytes(
                        loopback_get(server.site_url(site_id, rel))
                    )
        proc = subprocess.run(
            [str(bb_driver), "--eval-site", site_id, str(stage_dir)],
            capture_output=True,
            text=True,
            timeout=timeout_s,
        )
        if proc.returncode != 0 or not proc.stdout.strip():
            raise RuntimeError(
                f"bb_driver failed for {site_id}: rc={proc.returncode} err={to_ascii(proc.stderr, 120)}"
            )
        return json.loads(proc.stdout.strip())


def load_blindbrowser_records(
    sites: List[str],
    judge_json: Optional[Path],
    fresh_bb: bool,
    bb_driver: Optional[Path],
    server: Optional[LoopbackSnapshotServer],
    cache_dir: Path,
) -> Dict[str, Dict[str, Any]]:
    """Collect blindbrowser JS=OFF vs JS=ON records from judge JSON or driver."""
    by_id: Dict[str, Dict[str, Any]] = {}
    if not fresh_bb and judge_json is not None and judge_json.is_file():
        raw = json.loads(judge_json.read_text(encoding="utf-8"))
        for rec in raw.get("sites", []):
            sid = rec.get("site_id")
            if sid:
                by_id[str(sid)] = rec

    missing = [s for s in sites if s not in by_id]
    if (fresh_bb or missing) and bb_driver is not None and bb_driver.is_file() and server is not None:
        targets = sites if fresh_bb else missing
        for sid in targets:
            if (cache_dir / sid / "index.html").is_file():
                by_id[sid] = eval_blindbrowser_via_loopback(bb_driver, server, sid, cache_dir)
    return by_id


def compute_site_diff(
    site_id: str,
    chr_rec: Dict[str, Any],
    bb_rec: Optional[Dict[str, Any]],
) -> Dict[str, Any]:
    """Compute counterfactual ratios and worst-case gap against Chromium P*."""
    bb = bb_rec or {}
    bb_dom_off = int(bb.get("dom_nodes_off", 0))
    bb_dom_on = int(bb.get("dom_nodes", 0))
    bb_txt_off = int(bb.get("non_skeleton_text_chars_off", 0))
    bb_txt_on = int(bb.get("non_skeleton_text_chars", 0))
    bb_img_off = int(bb.get("draw_images_off", 0))
    bb_img_on = int(bb.get("draw_images", 0))

    chr_dom = int(chr_rec.get("chromium_dom_nodes", 0))
    chr_txt = int(chr_rec.get("chromium_visible_text_chars", 0))
    chr_img = int(chr_rec.get("chromium_images", 0))

    text_recall_ratio = round(bb_txt_on / max(1, chr_txt), 6)
    dom_ratio = round(bb_dom_on / max(1, chr_dom), 6)
    img_ratio = round(bb_img_on / max(1, chr_img), 6)
    gap = round(abs(1.0 - text_recall_ratio), 6)

    return {
        "site_id": site_id,
        "status": chr_rec.get("status", "unknown"),
        "eff_url": chr_rec.get("eff_url", ""),
        "chromium_title": to_ascii(str(chr_rec.get("chromium_title", "")), 90),
        "chromium_dom_nodes": chr_dom,
        "chromium_element_nodes": int(chr_rec.get("chromium_element_nodes", 0)),
        "chromium_visible_text_chars": chr_txt,
        "chromium_links": int(chr_rec.get("chromium_links", 0)),
        "chromium_images": chr_img,
        "chromium_console_errors": int(chr_rec.get("chromium_console_errors", 0)),
        "chromium_console_error_samples": chr_rec.get("chromium_console_error_samples", []),
        "fulfilled_loopback_requests": int(chr_rec.get("fulfilled_loopback_requests", 0)),
        "blocked_external_requests": int(chr_rec.get("blocked_external_requests", 0)),
        "chromium_elapsed_ms": int(chr_rec.get("elapsed_ms", 0)),
        "bb_dom_nodes_off": bb_dom_off,
        "bb_dom_nodes": bb_dom_on,
        "bb_text_chars_off": bb_txt_off,
        "bb_text_chars": bb_txt_on,
        "bb_images_off": bb_img_off,
        "bb_images": bb_img_on,
        "bb_hydrated": bool(bb.get("hydrated", False)),
        "bb_ssr_readable": bool(bb.get("ssr_readable", False)),
        "bb_js_causal_delta": bool(bb.get("js_causal_delta", False)),
        "bb_bot_walled": bool(bb.get("bot_walled", False)),
        "bb_present": bb_rec is not None,
        "text_recall_ratio": text_recall_ratio,
        "dom_ratio": dom_ratio,
        "img_ratio": img_ratio,
        "worst_case_site_gap": gap,
    }


def summarize_diffs(rows: List[Dict[str, Any]]) -> Dict[str, Any]:
    """Compute aggregate external P* parity and worst-case gap statistics."""
    valid = [r for r in rows if r.get("status") == "ok" and r.get("bb_present")]
    if not valid:
        return {
            "sites_total": len(rows),
            "sites_compared": 0,
            "worst_case_gap": 1.0,
            "worst_case_site": None,
            "mean_text_recall": 0.0,
            "median_text_recall": 0.0,
            "mean_dom_ratio": 0.0,
            "mean_img_ratio": 0.0,
            "bb_zero_text_sites": 0,
            "chromium_zero_text_sites": 0,
            "bb_js_causal_delta_sites": 0,
        }
    worst_row = max(valid, key=lambda r: r["worst_case_site_gap"])
    recalls = [r["text_recall_ratio"] for r in valid]
    doms = [r["dom_ratio"] for r in valid]
    imgs = [r["img_ratio"] for r in valid]
    return {
        "sites_total": len(rows),
        "sites_compared": len(valid),
        "worst_case_gap": round(worst_row["worst_case_site_gap"], 6),
        "worst_case_site": worst_row["site_id"],
        "mean_text_recall": round(statistics.mean(recalls), 6),
        "median_text_recall": round(statistics.median(recalls), 6),
        "mean_dom_ratio": round(statistics.mean(doms), 6),
        "mean_img_ratio": round(statistics.mean(imgs), 6),
        "bb_zero_text_sites": sum(1 for r in valid if r["bb_text_chars"] == 0),
        "chromium_zero_text_sites": sum(1 for r in valid if r["chromium_visible_text_chars"] == 0),
        "bb_js_causal_delta_sites": sum(1 for r in valid if r["bb_js_causal_delta"]),
    }


def format_ascii_table(rows: List[Dict[str, Any]], summary: Dict[str, Any]) -> str:
    """Render a clean 7-bit ASCII comparison table for terminal and logs."""
    headers = [
        "site",
        "bb_dom(off->on)",
        "chr_dom",
        "dom_ratio",
        "bb_txt(off->on)",
        "chr_txt",
        "txt_recall",
        "gap",
        "bb_img",
        "chr_img",
        "img_ratio",
        "chr_err",
    ]
    table_rows: List[List[str]] = []
    for r in rows:
        table_rows.append(
            [
                str(r["site_id"]),
                f"{r['bb_dom_nodes_off']}->{r['bb_dom_nodes']}",
                str(r["chromium_dom_nodes"]),
                f"{r['dom_ratio']:.3f}",
                f"{r['bb_text_chars_off']}->{r['bb_text_chars']}",
                str(r["chromium_visible_text_chars"]),
                f"{r['text_recall_ratio']:.3f}",
                f"{r['worst_case_site_gap']:.3f}",
                str(r["bb_images"]),
                str(r["chromium_images"]),
                f"{r['img_ratio']:.3f}",
                str(r["chromium_console_errors"]),
            ]
        )

    widths = [
        max([len(headers[i])] + [len(row[i]) for row in table_rows])
        for i in range(len(headers))
    ]
    sep = "+-" + "-+-".join("-" * w for w in widths) + "-+"
    fmt_row = lambda cols: "| " + " | ".join(
        cols[i].ljust(widths[i]) if i == 0 else cols[i].rjust(widths[i])
        for i in range(len(cols))
    ) + " |"

    lines = [sep, fmt_row(headers), sep]
    for row in table_rows:
        lines.append(fmt_row(row))
    lines.append(sep)
    lines.append(
        "SUMMARY: "
        f"compared={summary['sites_compared']}/{summary['sites_total']} "
        f"worst_case_gap={summary['worst_case_gap']:.4f} (site={summary['worst_case_site']}) "
        f"mean_text_recall={summary['mean_text_recall']:.4f} "
        f"median_text_recall={summary['median_text_recall']:.4f} "
        f"mean_dom_ratio={summary['mean_dom_ratio']:.4f} "
        f"mean_img_ratio={summary['mean_img_ratio']:.4f}"
    )
    return "\n".join(lines)


class _SelfTestSuite(unittest.TestCase):
    def test_websocket_frame_roundtrip(self) -> None:
        for size in (5, 200, 70000):
            payload = (b"abcde" * ((size // 5) + 1))[:size]
            frame = encode_ws_frame(payload, opcode=0x1, mask=True)
            a, b = socket.socketpair()
            try:
                t = threading.Thread(target=lambda: a.sendall(frame), daemon=True)
                t.start()
                op, decoded = decode_ws_message(b)
                t.join(timeout=2.0)
                self.assertEqual(op, 0x1)
                self.assertEqual(decoded, payload)
            finally:
                a.close()
                b.close()

    def test_loopback_server_serves_exact_bytes_and_blocks_traversal(self) -> None:
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as td:
            cache = Path(td)
            sdir = cache / "demo"
            (sdir / "ext").mkdir(parents=True)
            html = b"<html><body><h1>Hello</h1></body></html>"
            js = b"document.body.setAttribute('data-ok', '1');"
            (sdir / "index.html").write_bytes(html)
            (sdir / "ext" / "0.js").write_bytes(js)
            (sdir / "manifest.json").write_text(
                json.dumps(
                    {
                        "eff_url": "https://demo.example/",
                        "scripts": [{"status": "ok", "rel": "ext/0.js", "url": "https://demo.example/app.js"}],
                    }
                ),
                encoding="utf-8",
            )
            with LoopbackSnapshotServer(cache) as srv:
                self.assertEqual(loopback_get(srv.site_url("demo", "index.html")), html)
                self.assertEqual(loopback_get(srv.site_url("demo", "ext/0.js")), js)
                eff, smap = _load_site_bundle_meta(srv, "demo", cache)
                self.assertEqual(eff, "https://demo.example/")
                self.assertIn("https://demo.example/app.js", smap)
                with self.assertRaises(urllib.error.HTTPError) as ctx:
                    loopback_get(f"http://127.0.0.1:{srv.port}/sites/demo/../../etc/passwd")
                self.assertIn(ctx.exception.code, (403, 404))

    def test_diff_math_and_ascii_table(self) -> None:
        r1 = compute_site_diff(
            "alpha",
            {
                "status": "ok",
                "eff_url": "https://alpha.test/",
                "chromium_dom_nodes": 100,
                "chromium_visible_text_chars": 200,
                "chromium_images": 4,
                "chromium_console_errors": 0,
            },
            {
                "dom_nodes_off": 80,
                "dom_nodes": 90,
                "non_skeleton_text_chars_off": 100,
                "non_skeleton_text_chars": 150,
                "draw_images_off": 2,
                "draw_images": 3,
                "js_causal_delta": True,
            },
        )
        r2 = compute_site_diff(
            "zero_chr",
            {
                "status": "ok",
                "eff_url": "https://zero.test/",
                "chromium_dom_nodes": 0,
                "chromium_visible_text_chars": 0,
                "chromium_images": 0,
                "chromium_console_errors": 1,
            },
            {
                "dom_nodes_off": 10,
                "dom_nodes": 10,
                "non_skeleton_text_chars_off": 0,
                "non_skeleton_text_chars": 0,
                "draw_images_off": 0,
                "draw_images": 0,
                "js_causal_delta": False,
            },
        )
        self.assertAlmostEqual(r1["text_recall_ratio"], 0.75)
        self.assertAlmostEqual(r1["dom_ratio"], 0.9)
        self.assertAlmostEqual(r1["img_ratio"], 0.75)
        self.assertAlmostEqual(r1["worst_case_site_gap"], 0.25)
        self.assertAlmostEqual(r2["text_recall_ratio"], 0.0)
        self.assertAlmostEqual(r2["worst_case_site_gap"], 1.0)
        summary = summarize_diffs([r1, r2])
        self.assertAlmostEqual(summary["worst_case_gap"], 1.0)
        self.assertEqual(summary["worst_case_site"], "zero_chr")
        tbl = format_ascii_table([r1, r2], summary)
        tbl.encode("ascii")
        self.assertIn("worst_case_gap=1.0000", tbl)

    def test_missing_browser_graceful_detection(self) -> None:
        info = detect_browsers(env={"PATH": ""})
        self.assertFalse(info["chromium_available"])
        self.assertIsNone(info["primary_chromium"])


def run_self_tests() -> int:
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(_SelfTestSuite)
    stream = io.StringIO()
    runner = unittest.TextTestRunner(stream=stream, verbosity=2)
    res = runner.run(suite)
    print(stream.getvalue().rstrip())
    return 0 if res.wasSuccessful() else 1


def parse_args(argv: Optional[List[str]] = None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(
        description="External headless Chromium P* reference oracle against blindbrowser."
    )
    ap.add_argument(
        "--sites",
        default=",".join(DEFAULT_CANARY_SITES),
        help="Comma-separated site IDs in cache-dir (default: 10-site stratified canary).",
    )
    ap.add_argument("--cache-dir", type=Path, default=DEFAULT_CACHE_DIR)
    ap.add_argument("--judge-json", type=Path, default=DEFAULT_JUDGE_JSON)
    ap.add_argument("--out", type=Path, default=DEFAULT_OUT_PATH)
    ap.add_argument(
        "--bb-driver",
        type=Path,
        default=None,
        help="Optional path to compiled _bb_sweep_driver for fresh loopback blindbrowser eval.",
    )
    ap.add_argument(
        "--fresh-bb",
        action="store_true",
        help="Re-run _bb_sweep_driver against loopback-served bytes instead of judge-json.",
    )
    ap.add_argument("--chrome-bin", default=None, help="Explicit Chromium/Chrome binary path.")
    ap.add_argument("--site-timeout", type=float, default=15.0, help="Per-site Chromium timeout (s).")
    ap.add_argument("--settle-ms", type=int, default=1200, help="Post-load settle window (ms).")
    ap.add_argument("--check-env", action="store_true", help="Probe local browser availability and exit.")
    ap.add_argument("--self-test", action="store_true", help="Run offline unit tests and exit.")
    return ap.parse_args(argv)


def main(argv: Optional[List[str]] = None) -> int:
    args = parse_args(argv)
    if args.self_test:
        return run_self_tests()

    env_info = detect_browsers(explicit_bin=args.chrome_bin)
    if args.check_env:
        print(json.dumps(env_info, indent=2, ensure_ascii=True))
        return 0 if env_info["chromium_available"] else 2

    if not env_info["chromium_available"]:
        sys.stderr.write(
            "ERROR: No local Chromium/Chrome binary found in PATH or BLINDBROWSER_CHROME_BIN.\n"
            "Run with --check-env to inspect detected tools or --self-test for offline unit checks.\n"
        )
        return 2

    chrome_bin = str(env_info["primary_chromium"]["path"])
    sites = [s.strip() for s in args.sites.split(",") if s.strip()]
    if not sites:
        sys.stderr.write("ERROR: --sites list is empty.\n")
        return 2
    if not args.cache_dir.is_dir():
        sys.stderr.write(f"ERROR: cache directory not found: {args.cache_dir}\n")
        return 2

    bb_driver = args.bb_driver or (args.cache_dir / "_bb_sweep_driver")

    with LoopbackSnapshotServer(args.cache_dir) as server:
        bb_by_id = load_blindbrowser_records(
            sites=sites,
            judge_json=args.judge_json,
            fresh_bb=args.fresh_bb,
            bb_driver=bb_driver,
            server=server,
            cache_dir=args.cache_dir,
        )
        diff_rows: List[Dict[str, Any]] = []
        for sid in sites:
            site_dir = args.cache_dir / sid
            if not (site_dir / "index.html").is_file():
                chr_rec: Dict[str, Any] = {
                    "site_id": sid,
                    "status": "missing_cache",
                    "eff_url": "",
                    "chromium_dom_nodes": 0,
                    "chromium_element_nodes": 0,
                    "chromium_visible_text_chars": 0,
                    "chromium_links": 0,
                    "chromium_images": 0,
                    "chromium_title": "",
                    "chromium_console_errors": 0,
                    "chromium_console_error_samples": [],
                    "fulfilled_loopback_requests": 0,
                    "blocked_external_requests": 0,
                    "elapsed_ms": 0,
                }
            else:
                chr_rec = evaluate_chromium_site(
                    chrome_bin=chrome_bin,
                    server=server,
                    site_id=sid,
                    cache_dir=args.cache_dir,
                    timeout_s=args.site_timeout,
                    settle_ms=args.settle_ms,
                )
            diff_rows.append(compute_site_diff(sid, chr_rec, bb_by_id.get(sid)))

    summary = summarize_diffs(diff_rows)
    table_text = format_ascii_table(diff_rows, summary)
    report = {
        "schema": "chromium_pstar_v006_v1",
        "repo_root_name": REPO_ROOT.name,
        "chromium": env_info["primary_chromium"],
        "cache_dir": str(args.cache_dir),
        "judge_json": str(args.judge_json) if args.judge_json else None,
        "fresh_bb": bool(args.fresh_bb),
        "summary": summary,
        "sites": diff_rows,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2, ensure_ascii=True) + "\n", encoding="utf-8")

    print(table_text)
    print(f"WROTE: {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

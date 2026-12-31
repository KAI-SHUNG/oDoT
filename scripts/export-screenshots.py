#!/usr/bin/env python3
"""Export pixel-accurate UI screenshots directly from the compiled oDoT Web & Windows WASM frontends.

Captures three real UI views via headless Chrome/Edge (Chrome DevTools Protocol, stdlib-only):
  1. `docs/assets/screenshots/mobile-ui.png`  — Real `apps/web/app` (iOS Safari / PWA 390×844 viewport)
  2. `docs/assets/screenshots/win-island.png` — Real `apps/desktop/ui` Dynamic Island (collapsed pill + expanded)
  3. `docs/assets/screenshots/win-main.png`   — Resized `apps/desktop/ui` Main Window (320×684 @ 0.82 zoom, no min/max)

Prerequisites:
  - Build both frontends first:
      (cd apps/web/app && trunk build)
      (cd apps/desktop/ui  && trunk build)
  - Python 3 + Pillow (`PIL`) + Microsoft Edge or Google Chrome installed locally.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import io
import json
import mimetypes
import os
import shutil
import socket
import struct
import subprocess
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

from PIL import Image, ImageDraw, ImageFilter, ImageFont

REPO_ROOT = Path(__file__).resolve().parent.parent
WEB_DIST = REPO_ROOT / "apps" / "web" / "app" / "dist"
WIN_DIST = REPO_ROOT / "apps" / "desktop" / "ui" / "dist"
APP_ICON_32 = REPO_ROOT / "assets" / "icons" / "app" / "32x32.png"
OUT_DIR = REPO_ROOT / "docs" / "assets" / "screenshots"

# Matches `MAIN_WINDOW_ZOOM` in `apps/desktop/src-tauri/src/windows.rs`.
MAIN_WINDOW_ZOOM = 0.82
# Showcase the resizable window at its minimum width, close to the mobile CSS viewport.
MAIN_CAPTURE_SIZE = (320, 684)
TZ_SHANGHAI = timezone(timedelta(hours=8))

mimetypes.add_type("application/wasm", ".wasm")
mimetypes.add_type("application/javascript", ".js")
mimetypes.add_type("application/manifest+json", ".webmanifest")


def find_browser() -> str:
    candidates = [
        os.environ.get("ODOT_BROWSER"),
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        shutil.which("msedge"),
        shutil.which("chrome"),
        shutil.which("chromium"),
        shutil.which("google-chrome"),
    ]
    for path in candidates:
        if path and Path(path).is_file():
            return str(path)
    raise RuntimeError("Could not find Edge or Chrome. Set ODOT_BROWSER to the browser executable.")


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def load_font(size: int, bold: bool = False) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    win_fonts = Path(os.environ.get("WINDIR", r"C:\Windows")) / "Fonts"
    names = (
        ["msyhbd.ttc", "segoeuib.ttf", "arialbd.ttf", "msyh.ttc"]
        if bold
        else ["msyh.ttc", "segoeui.ttf", "arial.ttf"]
    )
    for name in names:
        p = win_fonts / name
        if p.is_file():
            try:
                return ImageFont.truetype(str(p), size)
            except OSError:
                continue
    return ImageFont.load_default()


def build_demo_data() -> dict[str, Any]:
    now = datetime.now(TZ_SHANGHAI).replace(microsecond=0)
    today_date = now.date()
    yesterday_date = today_date - timedelta(days=1)
    tomorrow_date = today_date + timedelta(days=1)
    later_date = today_date + timedelta(days=3)

    def ts(d, h: int, m: int) -> str:
        return datetime(d.year, d.month, d.day, h, m, 0, tzinfo=TZ_SHANGHAI).isoformat()

    created = ts(yesterday_date, 9, 0)
    now_iso = now.isoformat()
    tz_name = "Asia/Shanghai"

    items = [
        # Today (overdue)
        {
            "id": "01950000-0000-7000-8000-000000000001",
            "kind": "todo",
            "title": "提交报销单",
            "notes": "附电子发票 PDF",
            "status": "open",
            "schedule": {"type": "date", "date": yesterday_date.isoformat()},
            "reminders": [
                {
                    "id": "01950000-0000-7100-8000-000000000001",
                    "trigger": {"type": "before", "minutes": 0},
                    "fire_at": ts(yesterday_date, 9, 0),
                    "state": "fired",
                }
            ],
            "priority": 3,
            "tags": ["工作"],
            "sort_key": "A",
            "completed_at": None,
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 1,
            "rev": 1,
        },
        # Today (timed todo)
        {
            "id": "01950000-0000-7000-8000-000000000002",
            "kind": "todo",
            "title": "整理季度迭代复盘",
            "notes": "",
            "status": "open",
            "schedule": {"type": "datetime", "at": ts(today_date, 18, 0), "tz": tz_name},
            "reminders": [
                {
                    "id": "01950000-0000-7100-8000-000000000002",
                    "trigger": {"type": "before", "minutes": 15},
                    "fire_at": ts(today_date, 17, 45),
                    "state": "pending",
                }
            ],
            "priority": 2,
            "tags": ["工作"],
            "sort_key": "B",
            "completed_at": None,
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 1,
            "rev": 2,
        },
        # Today (timed event)
        {
            "id": "01950000-0000-7000-8000-000000000003",
            "kind": "event",
            "title": "团队技术分享",
            "notes": "Rust WASM 性能优化",
            "status": "open",
            "schedule": {
                "type": "time_range",
                "start": ts(today_date, 20, 0),
                "end": ts(today_date, 21, 0),
                "tz": tz_name,
            },
            "reminders": [
                {
                    "id": "01950000-0000-7100-8000-000000000003",
                    "trigger": {"type": "before", "minutes": 30},
                    "fire_at": ts(today_date, 19, 30),
                    "state": "pending",
                }
            ],
            "priority": 0,
            "tags": [],
            "sort_key": "C",
            "completed_at": None,
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 1,
            "rev": 3,
        },
        # Tomorrow (timed event)
        {
            "id": "01950000-0000-7000-8000-000000000004",
            "kind": "event",
            "title": "产品周会",
            "notes": "",
            "status": "open",
            "schedule": {
                "type": "time_range",
                "start": ts(tomorrow_date, 10, 0),
                "end": ts(tomorrow_date, 11, 0),
                "tz": tz_name,
            },
            "reminders": [
                {
                    "id": "01950000-0000-7100-8000-000000000004",
                    "trigger": {"type": "before", "minutes": 60},
                    "fire_at": ts(tomorrow_date, 9, 0),
                    "state": "pending",
                }
            ],
            "priority": 0,
            "tags": [],
            "sort_key": "D",
            "completed_at": None,
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 1,
            "rev": 4,
        },
        # Tomorrow (all-day todo)
        {
            "id": "01950000-0000-7000-8000-000000000005",
            "kind": "todo",
            "title": "交水电费",
            "notes": "",
            "status": "open",
            "schedule": {"type": "date", "date": tomorrow_date.isoformat()},
            "reminders": [],
            "priority": 0,
            "tags": ["生活"],
            "sort_key": "E",
            "completed_at": None,
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 1,
            "rev": 5,
        },
        # Upcoming open items (show up in "全部" count)
        {
            "id": "01950000-0000-7000-8000-000000000006",
            "kind": "todo",
            "title": "预约年度体检",
            "notes": "",
            "status": "open",
            "schedule": {"type": "date", "date": later_date.isoformat()},
            "reminders": [],
            "priority": 1,
            "tags": ["生活"],
            "sort_key": "F",
            "completed_at": None,
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 1,
            "rev": 6,
        },
        {
            "id": "01950000-0000-7000-8000-000000000007",
            "kind": "todo",
            "title": "整理桌面文档与备份",
            "notes": "",
            "status": "open",
            "schedule": None,
            "reminders": [],
            "priority": 0,
            "tags": [],
            "sort_key": "G",
            "completed_at": None,
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 1,
            "rev": 7,
        },
        # Completed items (show up in "完成" count = 3)
        {
            "id": "01950000-0000-7000-8000-000000000008",
            "kind": "todo",
            "title": "买咖啡豆",
            "notes": "",
            "status": "done",
            "schedule": {"type": "date", "date": today_date.isoformat()},
            "reminders": [],
            "priority": 0,
            "tags": ["生活"],
            "sort_key": "H",
            "completed_at": ts(today_date, 9, 20),
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 2,
            "rev": 8,
        },
        {
            "id": "01950000-0000-7000-8000-000000000009",
            "kind": "todo",
            "title": "检查服务端自动备份",
            "notes": "",
            "status": "done",
            "schedule": {"type": "date", "date": yesterday_date.isoformat()},
            "reminders": [],
            "priority": 0,
            "tags": ["工作"],
            "sort_key": "I",
            "completed_at": ts(yesterday_date, 18, 10),
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 2,
            "rev": 9,
        },
        {
            "id": "01950000-0000-7000-8000-000000000010",
            "kind": "todo",
            "title": "更新 iOS PWA 图标",
            "notes": "",
            "status": "done",
            "schedule": {"type": "date", "date": yesterday_date.isoformat()},
            "reminders": [],
            "priority": 0,
            "tags": [],
            "sort_key": "J",
            "completed_at": ts(yesterday_date, 15, 30),
            "deleted_at": None,
            "created_at": created,
            "updated_at": now_iso,
            "version": 2,
            "rev": 10,
        },
        # Deleted item (show up in "回收站" count = 1)
        {
            "id": "01950000-0000-7000-8000-000000000011",
            "kind": "todo",
            "title": "临时草稿记录",
            "notes": "",
            "status": "open",
            "schedule": None,
            "reminders": [],
            "priority": 0,
            "tags": [],
            "sort_key": "K",
            "completed_at": None,
            "deleted_at": ts(today_date, 8, 30),
            "created_at": created,
            "updated_at": now_iso,
            "version": 2,
            "rev": 11,
        },
    ]

    settings = {
        "timezone": tz_name,
        "week_start": 1,
        "all_day_reminder_time": "09:00",
        "default_reminders": {
            "todo_datetime": [{"type": "before", "minutes": 0}],
            "todo_date": [{"type": "before", "minutes": 0}],
            "event_timed": [{"type": "before", "minutes": 60}],
            "event_all_day": [{"type": "before", "minutes": 60}],
        },
        "quiet_hours": {
            "enabled": False,
            "start": "23:00",
            "end": "07:30",
            "allow_critical": True,
        },
        "web_base_url": None,
        "updated_at": now_iso,
    }

    local_settings = {
        "server_url": "https://api.todo.example.com",
        "web_base_url": "https://todo.example.com",
        "device_name": "Windows-PC",
        "theme": "light",
        "island": {
            "monitor": "primary",
            "top_margin": 8,
            "offset_x": 0,
            "position_locked": True,
            "collapsed_width": 268,
            "collapsed_height": 30,
            "expanded_width": 384,
            "expanded_max_height_ratio": 0.65,
            "glass_alpha": 0.64,
            "glass_veil_alpha": 0.20,
            "backdrop": "none",
            "hide_on_fullscreen": True,
        },
        "main_window": {"width": MAIN_CAPTURE_SIZE[0], "height": MAIN_CAPTURE_SIZE[1]},
        "hotkeys": {"island_toggle": "Alt+/", "main_toggle": "Alt+Shift+/"},
        "notify": {"toast": True, "sound": True},
        "startup": {"autostart": True},
    }

    return {
        "today": today_date.isoformat(),
        "now_iso": now_iso,
        "tz": tz_name,
        "items": items,
        "settings": settings,
        "local_settings": local_settings,
        "session_id": "01950000-0000-7200-8000-000000000001",
    }


def start_static_and_api_server(
    dist_dir: Path,
    demo: dict[str, Any] | None = None,
) -> tuple[ThreadingHTTPServer, int]:
    stop_sse = threading.Event()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: Any) -> None:
            return

        def _send_json(self, obj: Any, status: int = 200) -> None:
            body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self) -> None:
            parsed = urllib.parse.urlsplit(self.path)
            if demo and parsed.path == "/api/v1/events/ticket":
                self._send_json({"ticket": "demo-sse-ticket", "expires_in": 60})
                return
            self._send_json({"error": "not_found"}, status=404)

        def do_GET(self) -> None:
            parsed = urllib.parse.urlsplit(self.path)
            path = parsed.path

            if demo:
                if path == "/config.json":
                    port = self.server.server_address[1]
                    self._send_json(
                        {"api_base": f"http://127.0.0.1:{port}/api/v1", "app_name": "oDoT"}
                    )
                    return
                if path == "/api/v1/auth/session":
                    self._send_json(
                        {
                            "id": demo["session_id"],
                            "name": "iPhone Safari",
                            "kind": "web",
                            "created_at": demo["now_iso"],
                            "last_seen_at": demo["now_iso"],
                            "expires_at": None,
                            "current": True,
                        }
                    )
                    return
                if path == "/api/v1/settings":
                    self._send_json(demo["settings"])
                    return
                if path == "/api/v1/sync":
                    self._send_json(
                        {
                            "changes": demo["items"],
                            "next_rev": 11,
                            "has_more": False,
                            "server_time": demo["now_iso"],
                        }
                    )
                    return
                if path == "/api/v1/channels":
                    self._send_json([])
                    return
                if path == "/api/v1/events":
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream; charset=utf-8")
                    self.send_header("Cache-Control", "no-cache")
                    self.send_header("Connection", "keep-alive")
                    self.end_headers()
                    hello = json.dumps(
                        {
                            "session_id": demo["session_id"],
                            "rev": 11,
                            "server_time": demo["now_iso"],
                        }
                    )
                    try:
                        self.wfile.write(f"event: hello\ndata: {hello}\n\n".encode("utf-8"))
                        self.wfile.flush()
                        stop_sse.wait(timeout=30)
                    except OSError:
                        pass
                    return

            rel = path.lstrip("/") or "index.html"
            target = (dist_dir / rel).resolve()
            if not str(target).startswith(str(dist_dir.resolve())) or not target.is_file():
                target = dist_dir / "index.html"

            data = target.read_bytes()
            ctype, _ = mimetypes.guess_type(str(target))
            if target.suffix == ".wasm":
                ctype = "application/wasm"
            self.send_response(200)
            self.send_header("Content-Type", ctype or "application/octet-stream")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(data)

    class QuietServer(ThreadingHTTPServer):
        def handle_error(self, request: Any, client_address: Any) -> None:
            return

    server = QuietServer(("127.0.0.1", 0), Handler)
    server._stop_sse = stop_sse  # type: ignore[attr-defined]
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port


class SimpleCDPClient:
    """Minimal RFC 6455 WebSocket client for Chrome DevTools Protocol (stdlib-only)."""

    def __init__(self, ws_url: str) -> None:
        parsed = urllib.parse.urlsplit(ws_url)
        host = parsed.hostname or "127.0.0.1"
        port = parsed.port or 80
        path = parsed.path + (f"?{parsed.query}" if parsed.query else "")

        self.sock = socket.create_connection((host, port), timeout=20)
        self.sock.settimeout(20)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n\r\n"
        )
        self.sock.sendall(req.encode("ascii"))

        buf = b""
        while b"\r\n\r\n" not in buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise RuntimeError("WebSocket handshake closed unexpectedly")
            buf += chunk
        header_bytes, rest = buf.split(b"\r\n\r\n", 1)
        if b"101" not in header_bytes.split(b"\r\n", 1)[0]:
            raise RuntimeError(f"WebSocket handshake failed: {header_bytes!r}")

        self._rx = bytearray(rest)
        self._next_id = 1

    def _read_exact(self, n: int) -> bytes:
        while len(self._rx) < n:
            chunk = self.sock.recv(max(4096, n - len(self._rx)))
            if not chunk:
                raise RuntimeError("WebSocket connection closed")
            self._rx.extend(chunk)
        out = bytes(self._rx[:n])
        del self._rx[:n]
        return out

    def _send_text(self, text: str) -> None:
        payload = text.encode("utf-8")
        mask = os.urandom(4)
        header = bytearray([0x81])
        length = len(payload)
        if length < 126:
            header.append(0x80 | length)
        elif length < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack("!H", length))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack("!Q", length))
        header.extend(mask)
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        self.sock.sendall(bytes(header) + masked)

    def _recv_frame(self) -> tuple[int, bytes]:
        while True:
            b1, b2 = self._read_exact(2)
            opcode = b1 & 0x0F
            masked = bool(b2 & 0x80)
            length = b2 & 0x7F
            if length == 126:
                length = struct.unpack("!H", self._read_exact(2))[0]
            elif length == 127:
                length = struct.unpack("!Q", self._read_exact(8))[0]
            mask = self._read_exact(4) if masked else b""
            data = self._read_exact(length)
            if masked:
                data = bytes(b ^ mask[i % 4] for i, b in enumerate(data))
            if opcode == 0x9:  # Ping -> Pong
                self._send_pong(data)
                continue
            return opcode, data

    def _send_pong(self, payload: bytes) -> None:
        mask = os.urandom(4)
        header = bytearray([0x8A, 0x80 | len(payload)]) + mask
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        self.sock.sendall(bytes(header) + masked)

    def call(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        msg_id = self._next_id
        self._next_id += 1
        self._send_text(json.dumps({"id": msg_id, "method": method, "params": params or {}}))
        while True:
            opcode, data = self._recv_frame()
            if opcode != 0x1:
                continue
            msg = json.loads(data.decode("utf-8"))
            if msg.get("id") == msg_id:
                if "error" in msg:
                    raise RuntimeError(f"CDP {method} failed: {msg['error']}")
                return msg.get("result", {})

    def eval_js(self, expr: str, await_promise: bool = False) -> Any:
        res = self.call(
            "Runtime.evaluate",
            {"expression": expr, "returnByValue": True, "awaitPromise": await_promise},
        )
        if "exceptionDetails" in res:
            raise RuntimeError(f"JS exception: {res['exceptionDetails']}")
        return res.get("result", {}).get("value")

    def wait_for(self, js_condition: str, timeout_s: float = 15.0) -> None:
        deadline = time.monotonic() + timeout_s
        while time.monotonic() < deadline:
            if self.eval_js(js_condition):
                return
            time.sleep(0.08)
        raise TimeoutError(f"Timed out waiting for condition: {js_condition}")

    def close(self) -> None:
        try:
            self.sock.close()
        except OSError:
            pass


def launch_browser(browser_path: str, cdp_port: int, profile_dir: Path) -> subprocess.Popen[bytes]:
    args = [
        browser_path,
        "--headless=new",
        "--disable-gpu",
        "--no-sandbox",
        "--disable-dev-shm-usage",
        "--no-first-run",
        "--no-default-browser-check",
        "--hide-scrollbars",
        f"--remote-debugging-port={cdp_port}",
        f"--user-data-dir={profile_dir}",
        "about:blank",
    ]
    proc = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    deadline = time.monotonic() + 15.0
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{cdp_port}/json/list", timeout=1) as r:
                pages = json.loads(r.read().decode("utf-8"))
                if any(p.get("type") == "page" for p in pages):
                    return proc
        except Exception:
            time.sleep(0.15)
    proc.terminate()
    raise RuntimeError("Headless browser failed to start CDP endpoint")


def open_page_cdp(cdp_port: int) -> SimpleCDPClient:
    with urllib.request.urlopen(f"http://127.0.0.1:{cdp_port}/json/list", timeout=5) as r:
        pages = json.loads(r.read().decode("utf-8"))
    page = next(p for p in pages if p.get("type") == "page")
    cdp = SimpleCDPClient(page["webSocketDebuggerUrl"])
    cdp.call("Page.enable")
    cdp.call("Runtime.enable")
    return cdp


def make_tauri_mock_script(demo: dict[str, Any], label: str) -> str:
    snapshot = {
        "items": demo["items"],
        "rev": 11,
        "today": demo["today"],
        "tz": demo["tz"],
        "week_start": 1,
        "conn": "online",
        "can_undo": False,
        "can_redo": False,
    }
    auth = {
        "logged_in": True,
        "server_url": "https://api.todo.example.com",
        "web_base_url": "https://todo.example.com",
        "device_name": "Windows-PC",
    }
    return f"""
(() => {{
  const listeners = new Map();
  const snapshot = {json.dumps(snapshot, ensure_ascii=False)};
  const settings = {json.dumps(demo["local_settings"], ensure_ascii=False)};
  const auth = {json.dumps(auth, ensure_ascii=False)};

  window.__ODOT_MOCK_EMIT = (name, payload) => {{
    const list = listeners.get(name) || [];
    for (const cb of list) cb({{ event: name, payload }});
  }};

  window.__TAURI__ = {{
    webviewWindow: {{
      getCurrentWebviewWindow: () => ({{ label: {json.dumps(label)} }}),
    }},
    event: {{
      listen: async (name, cb) => {{
        if (!listeners.has(name)) listeners.set(name, []);
        listeners.get(name).push(cb);
        return () => {{}};
      }},
    }},
    core: {{
      invoke: async (cmd, args) => {{
        switch (cmd) {{
          case "store_snapshot": return snapshot;
          case "local_settings_get": return settings;
          case "auth_status": return auth;
          case "island_set_expanded_height": return null;
          case "island_expand":
            window.__ODOT_MOCK_EMIT("island://expand", {{}});
            return null;
          case "island_collapse":
          case "island_blur":
            window.__ODOT_MOCK_EMIT("island://collapse", {{}});
            return null;
          default:
            return null;
        }}
      }},
    }},
  }};
}})();
"""


def capture_png(cdp: SimpleCDPClient, clip: dict[str, Any] | None = None, omit_bg: bool = False) -> Image.Image:
    params: dict[str, Any] = {"format": "png", "fromSurface": True}
    if clip:
        params["clip"] = clip
    if omit_bg:
        params["omitBackground"] = True
    res = cdp.call("Page.captureScreenshot", params)
    return Image.open(io.BytesIO(base64.b64decode(res["data"]))).convert("RGBA")


def round_corners(img: Image.Image, radius: int) -> Image.Image:
    mask = Image.new("L", img.size, 0)
    draw = ImageDraw.Draw(mask)
    draw.rounded_rectangle([0, 0, img.width - 1, img.height - 1], radius=radius, fill=255)
    out = Image.new("RGBA", img.size, (0, 0, 0, 0))
    out.paste(img, (0, 0), mask)
    return out


def add_drop_shadow(
    img: Image.Image,
    pad: int = 36,
    offset: tuple[int, int] = (0, 14),
    blur: int = 20,
    opacity: int = 52,
    bg_color: tuple[int, int, int, int] = (232, 238, 247, 255),
) -> Image.Image:
    canvas = Image.new("RGBA", (img.width + pad * 2, img.height + pad * 2), bg_color)
    alpha = img.getchannel("A")
    shadow_alpha = alpha.point(lambda a: int(a * (opacity / 255.0)))
    shadow = Image.new("RGBA", img.size, (15, 23, 42, 0))
    shadow.putalpha(shadow_alpha)
    shadow_layer = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    shadow_layer.paste(shadow, (pad + offset[0], pad + offset[1]))
    shadow_layer = shadow_layer.filter(ImageFilter.GaussianBlur(blur))
    canvas.alpha_composite(shadow_layer)
    canvas.alpha_composite(img, (pad, pad))
    return canvas


def build_desktop_wallpaper(width: int, height: int) -> Image.Image:
    """Create a calm, bright Windows-11-inspired soft abstract wallpaper for Dynamic Island showcase."""
    base = Image.new("RGBA", (width, height), (219, 231, 248, 255))
    draw = ImageDraw.Draw(base)
    # Soft vertical gradient
    for y in range(height):
        t = y / max(1, height - 1)
        r = int(218 + (192 - 218) * t)
        g = int(231 + (213 - 231) * t)
        b = int(248 + (242 - 248) * t)
        draw.line([(0, y), (width, y)], fill=(r, g, b, 255))

    blobs = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    bd = ImageDraw.Draw(blobs)
    bd.ellipse([-120, -140, int(width * 0.48), int(height * 0.72)], fill=(96, 165, 250, 95))
    bd.ellipse([int(width * 0.50), -80, int(width * 1.08), int(height * 0.80)], fill=(56, 189, 248, 82))
    bd.ellipse([int(width * 0.22), int(height * 0.36), int(width * 0.85), int(height * 1.18)], fill=(129, 140, 248, 72))
    blobs = blobs.filter(ImageFilter.GaussianBlur(95))
    base.alpha_composite(blobs)

    # Subtle background desktop app surface hint so glass translucency is clearly visible
    win_layer = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    wd = ImageDraw.Draw(win_layer)
    wd.rounded_rectangle(
        [36, 36, width - 36, height - 36],
        radius=18,
        fill=(255, 255, 255, 72),
        outline=(255, 255, 255, 145),
        width=2,
    )
    base.alpha_composite(win_layer)
    return base


def paste_frosted_island(
    backdrop: Image.Image,
    island_rgba: Image.Image,
    xy: tuple[int, int],
    blur_radius: int = 18,
    shadow_opacity: int = 44,
) -> None:
    """Composite a real semi-transparent island capture over backdrop with realistic acrylic blur."""
    x, y = xy
    w, h = island_rgba.size
    region = backdrop.crop((x, y, x + w, y + h)).filter(ImageFilter.GaussianBlur(blur_radius))

    # Shape mask from non-transparent pixels of the real rendered island
    alpha = island_rgba.getchannel("A")
    # Build solid interior mask (pixels with alpha >= 40)
    interior_mask = alpha.point(lambda a: 255 if a >= 40 else 0)

    # Subtle outer drop shadow
    shadow_layer = Image.new("RGBA", backdrop.size, (0, 0, 0, 0))
    shadow = Image.new("RGBA", (w, h), (15, 23, 42, 0))
    shadow.putalpha(interior_mask.point(lambda a: int(a * (shadow_opacity / 255.0))))
    shadow_layer.paste(shadow, (x, y + 10))
    shadow_layer = shadow_layer.filter(ImageFilter.GaussianBlur(18))
    backdrop.alpha_composite(shadow_layer)

    # Paste frosted blurred backdrop behind the island shape, then alpha-composite real island PNG
    backdrop.paste(region, (x, y), interior_mask)
    backdrop.alpha_composite(island_rgba, (x, y))


def export_mobile_ui(cdp: SimpleCDPClient, web_port: int, demo: dict[str, Any]) -> Path:
    scale = 2
    # Slightly taller iPhone 16 Pro viewport (393x852) minus status/home bars so Home cards + Trash fit cleanly
    vp_w, vp_h = 393, 868
    api_base = f"http://127.0.0.1:{web_port}/api/v1"
    auth_payload = {
        "token": "demo-token",
        "session_id": demo["session_id"],
        "expires_at": None,
        "api_base": api_base,
        "public_device": False,
    }
    init_js = f"""
(() => {{
  localStorage.setItem("odot.auth.v1", {json.dumps(json.dumps(auth_payload))});
  localStorage.setItem("odot.ui.v1", JSON.stringify({{ theme: "light" }}));
}})();
"""
    script_id = cdp.call("Page.addScriptToEvaluateOnNewDocument", {"source": init_js})["identifier"]
    cdp.call(
        "Emulation.setDeviceMetricsOverride",
        {
            "width": vp_w,
            "height": vp_h,
            "deviceScaleFactor": scale,
            "mobile": True,
        },
    )
    cdp.call("Emulation.setDefaultBackgroundColorOverride", {"color": {"r": 241, "g": 242, "b": 248, "a": 1}})
    cdp.call("Page.navigate", {"url": f"http://127.0.0.1:{web_port}/"})
    cdp.wait_for(
        "Boolean(document.querySelector('.dtd-day-card') && document.querySelectorAll('.clean-row').length >= 4 && document.querySelector('.dtd-bottom-dock'))"
    )
    time.sleep(0.5)
    raw = capture_png(cdp)
    cdp.call("Page.removeScriptToEvaluateOnNewDocument", {"identifier": script_id})

    # Frame cleanly in a minimalist iPhone bezel with crisp status bar & home indicator
    sw, sh = raw.size  # 780 x 1688
    top_bar = 44 * scale
    bot_bar = 22 * scale
    screen_w = sw
    screen_h = sh + top_bar + bot_bar

    screen = Image.new("RGBA", (screen_w, screen_h), (241, 242, 248, 255))
    screen.paste(raw, (0, top_bar))

    sd = ImageDraw.Draw(screen)
    # Minimal iOS status bar (9:41 + Dynamic Island + battery)
    font_sb = load_font(15 * scale, bold=True)
    sd.text((28 * scale, 13 * scale), "9:41", fill=(38, 52, 73, 255), font=font_sb)
    # iPhone Dynamic Island cutout
    di_w, di_h = 112 * scale, 30 * scale
    di_x = (screen_w - di_w) // 2
    sd.rounded_rectangle([di_x, 9 * scale, di_x + di_w, 9 * scale + di_h], radius=15 * scale, fill=(15, 23, 42, 255))
    # Battery glyph
    bx, by = screen_w - 50 * scale, 17 * scale
    sd.rounded_rectangle([bx, by, bx + 24 * scale, by + 12 * scale], radius=3 * scale, outline=(38, 52, 73, 255), width=scale)
    sd.rounded_rectangle([bx + 2 * scale, by + 2 * scale, bx + 19 * scale, by + 10 * scale], radius=2 * scale, fill=(38, 52, 73, 255))
    sd.rectangle([bx + 25 * scale, by + 4 * scale, bx + 27 * scale, by + 8 * scale], fill=(38, 52, 73, 255))
    # Home indicator
    hi_w, hi_h = 132 * scale, 5 * scale
    hi_x = (screen_w - hi_w) // 2
    sd.rounded_rectangle(
        [hi_x, screen_h - 13 * scale, hi_x + hi_w, screen_h - 13 * scale + hi_h],
        radius=3 * scale,
        fill=(38, 52, 73, 72),
    )

    screen = round_corners(screen, 40 * scale)

    bezel = 12 * scale
    phone = Image.new("RGBA", (screen.width + bezel * 2, screen.height + bezel * 2), (0, 0, 0, 0))
    pd = ImageDraw.Draw(phone)
    pd.rounded_rectangle(
        [0, 0, phone.width - 1, phone.height - 1],
        radius=50 * scale,
        fill=(28, 36, 49, 255),
        outline=(71, 85, 105, 255),
        width=2,
    )
    phone.alpha_composite(screen, (bezel, bezel))

    final = add_drop_shadow(phone, pad=36 * scale, offset=(0, 14 * scale), blur=20 * scale, opacity=58)
    # Resize to crisp 2x web-ready resolution (~840px wide)
    target_w = 840
    target_h = round(final.height * (target_w / final.width))
    final = final.resize((target_w, target_h), Image.Resampling.LANCZOS)

    out_path = OUT_DIR / "mobile-ui.png"
    final.save(out_path, format="PNG", optimize=True)
    return out_path


def export_win_island(cdp: SimpleCDPClient, win_port: int, demo: dict[str, Any]) -> Path:
    scale = 2
    vp_w, vp_h = 520, 560
    script_id = cdp.call(
        "Page.addScriptToEvaluateOnNewDocument",
        {"source": make_tauri_mock_script(demo, "island")},
    )["identifier"]
    cdp.call(
        "Emulation.setDeviceMetricsOverride",
        {"width": vp_w, "height": vp_h, "deviceScaleFactor": scale, "mobile": False},
    )
    cdp.call("Emulation.setDefaultBackgroundColorOverride", {"color": {"r": 0, "g": 0, "b": 0, "a": 0}})
    cdp.call("Page.navigate", {"url": f"http://127.0.0.1:{win_port}/"})
    cdp.wait_for("Boolean(document.querySelector('#island-surface') && document.querySelector('.island-headline'))")
    # Pin a clean daytime clock value inside the pill so screenshots look crisp and consistent
    cdp.eval_js(
        """(() => {
            const clk = document.querySelector('.island-clk');
            if (clk) clk.textContent = '14:30';
        })()"""
    )
    time.sleep(0.35)

    pill_rect = cdp.eval_js(
        """(() => {
            const r = document.querySelector('#island-surface').getBoundingClientRect();
            return { x: r.x, y: r.y, width: r.width, height: r.height };
        })()"""
    )
    pill_img = capture_png(
        cdp,
        clip={
            "x": max(0, pill_rect["x"] - 2),
            "y": max(0, pill_rect["y"] - 2),
            "width": pill_rect["width"] + 4,
            "height": pill_rect["height"] + 4,
            "scale": 1,
        },
        omit_bg=True,
    )

    # Expand Dynamic Island using the real Tauri event path + real Leptos height sync
    cdp.eval_js("window.__ODOT_MOCK_EMIT('island://expand', {})")
    cdp.wait_for("document.querySelector('#island-surface').classList.contains('expanded')")
    time.sleep(0.55)

    # Measure exact expanded surface rect (including subtle shadow)
    exp_rect = cdp.eval_js(
        """(() => {
            const inner = document.querySelector('#island-exp-inner');
            const surf = document.querySelector('#island-surface');
            if (inner && surf) {
                const h = Math.ceil(inner.scrollHeight) + 2;
                surf.style.setProperty('--island-exp-h', h + 'px');
            }
            const r = surf.getBoundingClientRect();
            return { x: r.x, y: r.y, width: r.width, height: r.height };
        })()"""
    )
    time.sleep(0.35)
    exp_rect = cdp.eval_js(
        """(() => {
            const r = document.querySelector('#island-surface').getBoundingClientRect();
            return { x: r.x, y: r.y, width: r.width, height: r.height };
        })()"""
    )
    exp_img = capture_png(
        cdp,
        clip={
            "x": max(0, exp_rect["x"] - 4),
            "y": max(0, exp_rect["y"] - 4),
            "width": exp_rect["width"] + 8,
            "height": exp_rect["height"] + 8,
            "scale": 1,
        },
        omit_bg=True,
    )
    cdp.call("Page.removeScriptToEvaluateOnNewDocument", {"identifier": script_id})

    # Compose side-by-side showcase over a bright soft Windows 11 desktop backdrop
    cw = 1640
    ch = max(780, exp_img.height + 190)
    backdrop = build_desktop_wallpaper(cw, ch)
    draw = ImageDraw.Draw(backdrop)

    font_lbl = load_font(22, bold=True)
    font_sub = load_font(18, bold=False)

    # Left column: Collapsed pill centered vertically with expanded island
    left_cx = 365
    pill_x = left_cx - pill_img.width // 2
    pill_y = (ch - pill_img.height) // 2
    draw.text((left_cx, pill_y - 52), "收起态 · 顶部常驻微胶囊", fill=(38, 52, 73, 235), font=font_lbl, anchor="mm")
    paste_frosted_island(backdrop, pill_img, (pill_x, pill_y), blur_radius=14, shadow_opacity=40)
    draw.text((left_cx, pill_y + pill_img.height + 42), "透明悬浮 · 不遮正文与标签页", fill=(71, 85, 105, 220), font=font_sub, anchor="mm")

    # Right column: Expanded Dynamic Island
    right_cx = 1170
    exp_x = right_cx - exp_img.width // 2
    exp_y = 122
    draw.text((right_cx, 80), "展开态 · 弹性形变（快速输入 + 今明待办）", fill=(38, 52, 73, 235), font=font_lbl, anchor="mm")
    paste_frosted_island(backdrop, exp_img, (exp_x, exp_y), blur_radius=18, shadow_opacity=48)

    # Subtle transition arrow badge between pill and expanded island
    ax1 = pill_x + pill_img.width + 24
    ax2 = exp_x - 24
    ay = pill_y + pill_img.height // 2
    draw.line([(ax1, ay), (ax2, ay)], fill=(24, 117, 234, 175), width=3)
    draw.polygon([(ax2, ay), (ax2 - 12, ay - 7), (ax2 - 12, ay + 7)], fill=(24, 117, 234, 195))
    mid_x = (ax1 + ax2) // 2
    draw.rounded_rectangle([mid_x - 46, ay - 38, mid_x + 46, ay - 10], radius=14, fill=(237, 244, 255, 235), outline=(145, 186, 255, 230), width=2)
    draw.text((mid_x, ay - 24), "Alt + /", fill=(17, 98, 206, 255), font=load_font(16, bold=True), anchor="mm")

    final = round_corners(backdrop, 24)
    # Resize to crisp 1280px wide for fast README loading while preserving Retina sharpness
    target_w = 1280
    target_h = round(final.height * (target_w / final.width))
    final = final.resize((target_w, target_h), Image.Resampling.LANCZOS)

    out_path = OUT_DIR / "win-island.png"
    final.save(out_path, format="PNG", optimize=True)
    return out_path


def export_win_main(cdp: SimpleCDPClient, win_port: int, demo: dict[str, Any]) -> Path:
    scale = 2
    phys_w, phys_h = MAIN_CAPTURE_SIZE
    vp_w = round(phys_w / MAIN_WINDOW_ZOOM)
    vp_h = round(phys_h / MAIN_WINDOW_ZOOM)
    script_id = cdp.call(
        "Page.addScriptToEvaluateOnNewDocument",
        {"source": make_tauri_mock_script(demo, "main")},
    )["identifier"]
    cdp.call(
        "Emulation.setDeviceMetricsOverride",
        {"width": vp_w, "height": vp_h, "deviceScaleFactor": scale, "mobile": False},
    )
    cdp.call("Emulation.setDefaultBackgroundColorOverride", {"color": {"r": 241, "g": 242, "b": 248, "a": 1}})
    cdp.call("Page.navigate", {"url": f"http://127.0.0.1:{win_port}/?window=main"})
    cdp.wait_for(
        "Boolean(document.querySelector('.dtd-day-card') && document.querySelectorAll('.clean-row').length >= 4 && document.querySelector('.dtd-bottom-dock'))"
    )
    time.sleep(0.45)
    raw_content = capture_png(cdp)
    cdp.call("Page.removeScriptToEvaluateOnNewDocument", {"identifier": script_id})

    content = raw_content.resize((phys_w * scale, phys_h * scale), Image.Resampling.LANCZOS)

    # Add authentic Windows 11 native light titlebar with ONLY Close (`×`) button
    # (reflecting `.minimizable(false).maximizable(false)` in `apps/desktop/src-tauri/src/windows.rs`)
    tb_h = 32 * scale
    win_w = content.width
    win_h = content.height + tb_h
    win_img = Image.new("RGBA", (win_w, win_h), (241, 242, 248, 255))
    td = ImageDraw.Draw(win_img)
    td.rectangle([0, 0, win_w, tb_h], fill=(243, 244, 248, 255))
    td.line([(0, tb_h - 1), (win_w, tb_h - 1)], fill=(229, 233, 239, 255), width=1)

    # Small app icon + title on left
    if APP_ICON_32.is_file():
        ico = Image.open(APP_ICON_32).convert("RGBA").resize((16 * scale, 16 * scale), Image.Resampling.LANCZOS)
        win_img.alpha_composite(ico, (12 * scale, (tb_h - 16 * scale) // 2))
    td.text((34 * scale, tb_h // 2), "oDoT", fill=(38, 52, 73, 255), font=load_font(12 * scale), anchor="lm")

    # Only Close (`×`) button on right (no minimize/maximize buttons!)
    cx = win_w - 23 * scale
    cy = tb_h // 2
    r = 5 * scale
    td.line([(cx - r, cy - r), (cx + r, cy + r)], fill=(51, 65, 85, 255), width=max(2, scale))
    td.line([(cx + r, cy - r), (cx - r, cy + r)], fill=(51, 65, 85, 255), width=max(2, scale))

    win_img.paste(content, (0, tb_h))
    win_img = round_corners(win_img, 10 * scale)

    # Subtle 1px Win11 window border
    border = Image.new("RGBA", win_img.size, (0, 0, 0, 0))
    bd = ImageDraw.Draw(border)
    bd.rounded_rectangle(
        [0, 0, win_img.width - 1, win_img.height - 1],
        radius=10 * scale,
        outline=(180, 190, 206, 210),
        width=2,
    )
    win_img.alpha_composite(border)

    final = add_drop_shadow(
        win_img,
        pad=36 * scale,
        offset=(0, 14 * scale),
        blur=20 * scale,
        opacity=58,
        bg_color=(226, 234, 246, 255),
    )

    out_path = OUT_DIR / "win-main.png"
    final.save(out_path, format="PNG", optimize=True)
    return out_path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--main-only", action="store_true", help="Export only win-main.png using the desktop build.")
    args = parser.parse_args()
    if not args.main_only and not (WEB_DIST / "index.html").is_file():
        raise FileNotFoundError(f"Missing Web dist: {WEB_DIST}. Run `trunk build` in apps/web/app.")
    if not (WIN_DIST / "index.html").is_file():
        raise FileNotFoundError(f"Missing Desktop UI dist: {WIN_DIST}. Run `trunk build` in apps/desktop/ui.")

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    demo = build_demo_data()
    browser_path = find_browser()
    cdp_port = find_free_port()

    web_srv = None
    if not args.main_only:
        web_srv, web_port = start_static_and_api_server(WEB_DIST, demo=demo)
    win_srv, win_port = start_static_and_api_server(WIN_DIST, demo=None)

    profile_dir = Path(tempfile.mkdtemp(prefix="odot-shots-"))
    proc = launch_browser(browser_path, cdp_port, profile_dir)
    cdp = None
    try:
        cdp = open_page_cdp(cdp_port)
        if web_srv is not None:
            p1 = export_mobile_ui(cdp, web_port, demo)
            print(f"Exported: {p1.relative_to(REPO_ROOT)} ({p1.stat().st_size} bytes)")
            p2 = export_win_island(cdp, win_port, demo)
            print(f"Exported: {p2.relative_to(REPO_ROOT)} ({p2.stat().st_size} bytes)")
        p3 = export_win_main(cdp, win_port, demo)
        print(f"Exported: {p3.relative_to(REPO_ROOT)} ({p3.stat().st_size} bytes)")
    finally:
        if cdp is not None:
            cdp.close()
        if web_srv is not None:
            web_srv._stop_sse.set()  # type: ignore[attr-defined]
            web_srv.shutdown()
        win_srv.shutdown()
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
        shutil.rmtree(profile_dir, ignore_errors=True)


if __name__ == "__main__":
    main()

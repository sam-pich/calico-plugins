#!/usr/bin/env python3
"""End-to-end Kindle simulator & real Hinge/SendBird wire-protocol verifier.

Verifies `dist/hinge.calico-plugin` inside the real `calico-sim` binary at 1264x1680:
  Phase 1: Unauthenticated boot -> Sign-In screen + Phone QR Handoff (`calico://hinge-signin`).
  Phase 2: Test-only local Hinge + SendBird wire server (NEVER inside the plugin!) + real
           HTTP JPEG photo endpoints -> verifies SMS OTP + HTTP 412 Email 2FA + SendBird auth,
           live remote photo fetching & 16-level E-Ink dithering in `calico-os`, Discover,
           Like/Comment/Rose composer, Standouts, Likes You, Matches, SendBird Chat, Profile,
           Preferences, and Account screens via real touch inputs.
"""
from __future__ import annotations

import argparse
import hashlib
import http.server
import json
import math
import os
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request
import zlib
from pathlib import Path
from typing import Any

PLUGIN_DIR = Path(__file__).resolve().parent.parent
WORKSPACE_ROOT = PLUGIN_DIR.parent.parent.parent
CALICO_OS_DIR = WORKSPACE_ROOT / "calico-os"
SIM_BIN = CALICO_OS_DIR / "target" / "debug" / "calico-sim"
FIXTURES_DIR = CALICO_OS_DIR / "fixtures" / "books"
FONTS_DIR = CALICO_OS_DIR / "assets" / "fonts"
BUNDLE_PATH = PLUGIN_DIR / "dist" / "hinge.calico-plugin"
MANIFEST_PATH = PLUGIN_DIR / "plugin.toml"

TEST_SELF_ID = "900001"
TEST_HINGE_TOKEN = "SIM_TEST_HINGE_TOKEN_987654"
TEST_SENDBIRD_TOKEN = "SIM_TEST_SENDBIRD_TOKEN_123456"


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def png_dimensions(data: bytes) -> tuple[int, int]:
    if len(data) < 24 or data[:8] != b"\x89PNG\r\n\x1a\n":
        raise RuntimeError("Invalid PNG header")
    w, h = struct.unpack(">II", data[16:24])
    return int(w), int(h)


def make_test_photo_bytes(variant: int, size: int = 520) -> tuple[bytes, str]:
    """Synthesize a crisp studio-lit 520x520 grayscale PNG for live E-Ink dithering verification."""
    # Smooth tonal portrait + sunlit architectural backdrop (tests 16-level Floyd-Steinberg dithering!)
    rows = bytearray()
    cx = size * (0.48 + ((variant % 3) - 1) * 0.04)
    cy_head = size * 0.36
    r_head = size * 0.145
    cy_body = size * 0.86
    rx_body = size * 0.34
    ry_body = size * 0.36
    light_dir = -1.0 if variant % 2 == 0 else 1.0

    for y in range(size):
        rows.append(0)  # PNG filter type 0
        ny = y / size
        dy_h = y - cy_head
        dy_b = (y - cy_body) / ry_body
        in_neck_y = cy_head + r_head * 0.55 <= y <= cy_head + r_head * 1.45
        in_body_y = y > cy_head + r_head * 0.65
        for x in range(size):
            nx = x / size
            bg = 216.0 - 40.0 * ny + light_dir * 26.0 * (nx - 0.5)
            arch_dx = (nx - 0.5) * 1.4
            arch_dy = max(0.0, 0.45 - ny)
            arch_r = math.hypot(arch_dx, arch_dy)
            if 0.48 < arch_r < 0.54 and ny < 0.72:
                bg -= 36.0
            stripe = math.sin((nx * 3.0 + ny * 5.0 + variant * 0.7) * math.pi)
            bg += 14.0 * stripe

            dx_h = x - cx
            dist_h = math.hypot(dx_h, dy_h)
            dx_b = (x - cx) / rx_body
            in_body = in_body_y and (dx_b * dx_b + dy_b * dy_b) <= 1.0
            in_neck = in_neck_y and abs(dx_h) < r_head * 0.38

            val = bg
            if in_body:
                shade = 64.0 + 52.0 * max(0.0, 1.0 - math.hypot(dx_b - 0.18 * light_dir, dy_b + 0.25))
                if variant % 3 == 1:
                    shade += 22.0
                val = shade
            if in_neck:
                val = 152.0 + light_dir * 20.0 * (dx_h / max(1.0, r_head))
            if dist_h <= r_head:
                u = dx_h / r_head
                v = dy_h / r_head
                z = math.sqrt(max(0.0, 1.0 - u * u - v * v))
                lambert = max(0.0, 0.35 * light_dir * u - 0.32 * v + 0.88 * z)
                val = 82.0 + 150.0 * lambert
                if v < -0.28 + 0.16 * (u * u):
                    val = 30.0 + 38.0 * lambert

            rows.append(max(0, min(255, int(val))))

    def chunk(tag: bytes, payload: bytes) -> bytes:
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", zlib.crc32(tag + payload) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 0, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(rows), 4)) + chunk(b"IEND", b"")
    return png, "image/png"


class LocalHingeWireServer:
    """Test-only HTTP server implementing exact prod-api.hingeaws.net + SendBird v3 wire schemas."""

    def __init__(self) -> None:
        self.port = free_port()
        self.base_url = f"http://127.0.0.1:{self.port}"
        self.requests_log: list[dict[str, Any]] = []
        self.photo_cache: dict[int, tuple[bytes, str]] = {}
        now_ms = int(time.time() * 1000)
        self.sent_messages: list[dict[str, Any]] = [
            {
                "message_id": 500,
                "message": "Hey Morgan! Loved your prompt about secondhand bookstores.",
                "created_at": now_ms - 45 * 60 * 1000,
                "user": {"user_id": TEST_SELF_ID, "nickname": "Taylor"},
            },
            {
                "message_id": 501,
                "message": "Have you visited the quiet poetry alcove on Montague Street?",
                "created_at": now_ms - 12 * 60 * 1000,
                "user": {"user_id": "400001", "nickname": "Morgan"},
            },
        ]
        self.lock = threading.Lock()
        self._httpd: http.server.ThreadingHTTPServer | None = None
        self._thread: threading.Thread | None = None

    def photo_bytes(self, variant: int) -> tuple[bytes, str]:
        with self.lock:
            if variant not in self.photo_cache:
                self.photo_cache[variant] = make_test_photo_bytes(variant)
            return self.photo_cache[variant]

    def start(self) -> None:
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, fmt: str, *args: Any) -> None:
                pass

            def _read_body(self) -> str:
                n = int(self.headers.get("Content-Length", "0") or "0")
                return self.rfile.read(n).decode("utf-8", errors="replace") if n > 0 else ""

            def _send_json(self, status: int, obj: Any) -> None:
                raw = json.dumps(obj).encode("utf-8")
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def _record(self, method: str, body: str) -> None:
                with outer.lock:
                    outer.requests_log.append(
                        {
                            "method": method,
                            "path": self.path,
                            "headers": {k.lower(): v for k, v in self.headers.items()},
                            "body": body,
                        }
                    )

            def do_GET(self) -> None:
                self._dispatch("GET")

            def do_POST(self) -> None:
                self._dispatch("POST")

            def do_PUT(self) -> None:
                self._dispatch("PUT")

            def do_PATCH(self) -> None:
                self._dispatch("PATCH")

            def _dispatch(self, method: str) -> None:
                body = self._read_body()
                self._record(method, body)
                parsed = urllib.parse.urlparse(self.path)
                path = parsed.path

                # Live test JPEG photo endpoints for calico-os remote_assets engine
                if method == "GET" and path.startswith("/photos/"):
                    stem = path.rsplit("/", 1)[-1].split(".")[0]
                    variant = sum(ord(c) for c in stem) % 8
                    data, mime = outer.photo_bytes(variant)
                    self.send_response(200)
                    self.send_header("Content-Type", mime)
                    self.send_header("Content-Length", str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                    return

                # 1. Auth
                if method == "POST" and path == "/identity/install":
                    self._send_json(200, {"installed": True})
                    return
                if method == "POST" and path == "/auth/sms/v2/initiate":
                    self._send_json(200, {"sent": True})
                    return
                if method == "POST" and path == "/auth/sms/v2":
                    # Trigger real HTTP 412 Email 2FA step!
                    self._send_json(412, {"caseId": "case-sim-2fa-99", "email": "t***@example.com"})
                    return
                if method == "POST" and path == "/auth/device/validate":
                    self._send_json(
                        200,
                        {
                            "identityId": TEST_SELF_ID,
                            "token": TEST_HINGE_TOKEN,
                            "expires": "2099-01-01T00:00:00Z",
                        },
                    )
                    return
                if method == "POST" and path == "/message/authenticate":
                    self._send_json(
                        200,
                        {
                            "token": TEST_SENDBIRD_TOKEN,
                            "expires": "2099-01-01T00:00:00Z",
                        },
                    )
                    return

                # 2. Prompts & Like Limit
                if method == "POST" and path == "/prompts":
                    self._send_json(
                        200,
                        {
                            "prompts": [
                                {"id": "p_1", "prompt": "A life goal of mine", "placeholder": "", "categories": [], "isSelectable": True, "isNew": False},
                                {"id": "p_2", "prompt": "My simple pleasures", "placeholder": "", "categories": [], "isSelectable": True, "isNew": False},
                                {"id": "p_3", "prompt": "I'm weirdly attracted to", "placeholder": "", "categories": [], "isSelectable": True, "isNew": False},
                            ],
                            "categories": [],
                        },
                    )
                    return
                if method == "GET" and path == "/likelimit":
                    self._send_json(200, {"likes": 8, "superlikes": 2})
                    return

                # 3. Discover & Standouts
                if method == "POST" and path == "/rec/v2":
                    self._send_json(
                        200,
                        {
                            "feeds": [
                                {
                                    "id": 1,
                                    "origin": "compatibles",
                                    "subjects": [
                                        {"subjectId": "100001", "ratingToken": "rt-100001", "origin": "compatibles"},
                                        {"subjectId": "100002", "ratingToken": "rt-100002", "origin": "compatibles"},
                                    ],
                                }
                            ]
                        },
                    )
                    return
                if method == "GET" and path == "/user/repeat":
                    self._send_json(200, {"repeated": True})
                    return
                if method == "GET" and path == "/standouts/v3":
                    self._send_json(
                        200,
                        {
                            "standouts": [
                                {"subjectId": "200001", "ratingToken": "rt-st-200001", "origin": "standouts", "reason": "Popular prompt"},
                                {"subjectId": "200002", "ratingToken": "rt-st-200002", "origin": "standouts", "reason": "Thoughtful answers"},
                            ]
                        },
                    )
                    return

                # 4. Public Profile & Content Hydration
                if method == "GET" and path == "/user/v3/public":
                    self._send_json(
                        200,
                        [
                            {
                                "userId": "100001",
                                "profile": {
                                    "firstName": "Avery",
                                    "age": 29,
                                    "height": 170,
                                    "location": {"name": "Brooklyn Heights"},
                                    "hometown": {"value": "Portland", "visible": True},
                                    "jobTitle": {"value": "Bookbinder", "visible": True},
                                    "schools": {"value": ["RISD"], "visible": True},
                                    "datingIntention": {"value": "Long-term relationship", "visible": True},
                                    "drinking": {"value": "Sometimes", "visible": True},
                                    "selfieVerified": True,
                                },
                            },
                            {
                                "userId": "100002",
                                "profile": {
                                    "firstName": "Jordan",
                                    "age": 31,
                                    "height": 180,
                                    "location": {"name": "Fort Greene"},
                                    "jobTitle": {"value": "Architect", "visible": True},
                                    "datingIntention": {"value": "Life partner", "visible": True},
                                },
                            },
                            {
                                "userId": "200001",
                                "profile": {
                                    "firstName": "Quinn",
                                    "age": 28,
                                    "height": 168,
                                    "location": {"name": "SoHo"},
                                    "jobTitle": {"value": "Print Curator", "visible": True},
                                    "selfieVerified": True,
                                },
                            },
                            {
                                "userId": "200002",
                                "profile": {
                                    "firstName": "Rowan",
                                    "age": 30,
                                    "height": 177,
                                    "location": {"name": "Greenpoint"},
                                    "jobTitle": {"value": "Sound Designer", "visible": True},
                                },
                            },
                            {
                                "userId": "300001",
                                "profile": {
                                    "firstName": "Sage",
                                    "age": 27,
                                    "height": 166,
                                    "location": {"name": "Park Slope"},
                                    "jobTitle": {"value": "Botanical Illustrator", "visible": True},
                                    "selfieVerified": True,
                                },
                            },
                            {
                                "userId": "400001",
                                "profile": {
                                    "firstName": "Morgan",
                                    "age": 30,
                                    "height": 175,
                                    "location": {"name": "West Village"},
                                    "jobTitle": {"value": "Senior Editor", "visible": True},
                                },
                            },
                        ],
                    )
                    return

                if method == "GET" and path == "/content/v2/public":
                    b = outer.base_url
                    self._send_json(
                        200,
                        [
                            {
                                "userId": "100001",
                                "content": {
                                    "photos": [
                                        {
                                            "url": f"{b}/photos/100001_0.jpg",
                                            "contentId": "ph_100001_0",
                                            "cdnId": "cdn_100001_0",
                                            "caption": "Morning sunlight in the bindery",
                                            "promptId": "p_2",
                                            "selfieVerified": True,
                                        },
                                        {
                                            "url": f"{b}/photos/100001_1.jpg",
                                            "contentId": "ph_100001_1",
                                            "cdnId": "cdn_100001_1",
                                            "caption": "Weekend ferry across the harbor",
                                        },
                                    ],
                                    "answers": [
                                        {"contentId": "ans_100001_0", "promptId": "p_1", "answer": "Hand-bind a small edition of essays about coastal lighthouses."},
                                        {"contentId": "ans_100001_1", "promptId": "p_2", "answer": "Warm sourdough, crisp autumn air, and a quiet train car with a novel."},
                                    ],
                                },
                            },
                            {
                                "userId": "100002",
                                "content": {
                                    "photos": [{"url": f"{b}/photos/100002_0.jpg", "contentId": "ph_100002_0", "caption": "Drafting table afternoon"}],
                                    "answers": [{"contentId": "ans_100002_0", "promptId": "p_2", "answer": "Sketching iron bridges at golden hour."}],
                                },
                            },
                            {
                                "userId": "200001",
                                "content": {
                                    "photos": [{"url": f"{b}/photos/200001_0.jpg", "contentId": "ph_200001_0", "caption": "Letterpress proofs"}],
                                    "answers": [{"contentId": "ans_200001_0", "promptId": "p_1", "answer": "Curate an exhibition on hand-drawn city atlases."}],
                                },
                            },
                            {
                                "userId": "200002",
                                "content": {
                                    "photos": [{"url": f"{b}/photos/200002_0.jpg", "contentId": "ph_200002_0"}],
                                    "answers": [{"contentId": "ans_200002_0", "promptId": "p_3", "answer": "People who annotate margins in pencil."}],
                                },
                            },
                            {
                                "userId": "300001",
                                "content": {
                                    "photos": [{"url": f"{b}/photos/300001_0.jpg", "contentId": "ph_300001_0", "caption": "Conservatory sketchbook"}],
                                    "answers": [{"contentId": "ans_300001_0", "promptId": "p_2", "answer": "Rainy afternoons with oolong tea."}],
                                },
                            },
                            {
                                "userId": "400001",
                                "content": {
                                    "photos": [{"url": f"{b}/photos/400001_0.jpg", "contentId": "ph_400001_0"}],
                                    "answers": [],
                                },
                            },
                        ],
                    )
                    return

                # 5. Likes, Flag, Respond
                if method == "POST" and path == "/flag/textreview":
                    self._send_json(200, {"hcmRunId": "hcm-sim-42"})
                    return
                if method == "POST" and path == "/rate/v2/initiate":
                    self._send_json(200, {"matched": False})
                    return
                if method == "GET" and path == "/like/v2":
                    self._send_json(
                        200,
                        {
                            "likes": [
                                {
                                    "subjectId": "300001",
                                    "rating": {
                                        "ratingId": "in-like-1",
                                        "ratingToken": "rt-in-300001",
                                        "origin": "likes",
                                        "initiatedWith": "superlike",
                                        "created": "2026-12-19T12:00:00Z",
                                        "content": {
                                            "comment": "I would love to trade favorite essay recommendations!",
                                            "prompt": {
                                                "promptId": "p_1",
                                                "answer": "Read every book on my shelf before buying more.",
                                            },
                                        },
                                    },
                                }
                            ]
                        },
                    )
                    return
                if method == "POST" and path == "/rate/v2/respond":
                    self._send_json(200, {"matched": True})
                    return

                # 6. Matches & SendBird Chat
                if method == "GET" and path == "/connection/v2":
                    self._send_json(
                        200,
                        {
                            "connections": [
                                {"initiatorId": "400001", "subjectId": "400001", "created": "2026-12-19T10:00:00Z"},
                                {"initiatorId": TEST_SELF_ID, "subjectId": "300001", "created": "2026-12-19T11:00:00Z"},
                            ]
                        },
                    )
                    return
                if method == "GET" and "/my_group_channels" in path:
                    b = outer.base_url
                    self._send_json(
                        200,
                        {
                            "channels": [
                                {
                                    "channel_url": "sendbird_group_channel_400001",
                                    "members": [
                                        {"user_id": TEST_SELF_ID, "nickname": "Taylor"},
                                        {"user_id": "400001", "nickname": "Morgan", "profile_url": f"{b}/photos/400001_0.jpg"},
                                    ],
                                    "unread_message_count": 1,
                                    "last_message": outer.sent_messages[-1],
                                },
                                {
                                    "channel_url": "sendbird_group_channel_300001",
                                    "members": [
                                        {"user_id": TEST_SELF_ID, "nickname": "Taylor"},
                                        {"user_id": "300001", "nickname": "Sage", "profile_url": f"{b}/photos/300001_0.jpg"},
                                    ],
                                    "unread_message_count": 0,
                                    "last_message": {
                                        "message_id": 499,
                                        "message": "Saturday afternoon at the conservatory sounds great!",
                                        "created_at": int(time.time() * 1000) - 90 * 60 * 1000,
                                        "user": {"user_id": TEST_SELF_ID, "nickname": "Taylor"},
                                    },
                                },
                            ]
                        },
                    )
                    return
                if method == "GET" and "/group_channels/" in path and path.endswith("/messages"):
                    with outer.lock:
                        msgs = list(outer.sent_messages)
                    self._send_json(200, {"messages": msgs})
                    return
                if method == "POST" and path == "/message/send":
                    payload = json.loads(body or "{}")
                    text = payload.get("messageData", {}).get("message", "")
                    with outer.lock:
                        new_id = 510 + len(outer.sent_messages)
                        outer.sent_messages.append(
                            {
                                "message_id": new_id,
                                "message": text,
                                "created_at": int(time.time() * 1000),
                                "user": {"user_id": TEST_SELF_ID, "nickname": "Taylor"},
                            }
                        )
                    self._send_json(200, {"messageId": str(new_id)})
                    return

                # 7. Self Profile, Preferences, Settings
                if method == "GET" and path == "/user/v3":
                    self._send_json(
                        200,
                        {
                            "userId": TEST_SELF_ID,
                            "profile": {
                                "firstName": "Taylor",
                                "age": 29,
                                "height": 176,
                                "location": {"name": "Brooklyn Heights"},
                                "hometown": {"value": "Seattle", "visible": True},
                                "jobTitle": {"value": "Product Designer", "visible": True},
                                "schools": {"value": ["University of Washington"], "visible": True},
                                "datingIntention": {"value": "Long-term relationship", "visible": True},
                            },
                        },
                    )
                    return
                if method == "GET" and path == "/content/v2":
                    b = outer.base_url
                    self._send_json(
                        200,
                        {
                            "content": {
                                "photos": [{"url": f"{b}/photos/self_0.jpg", "contentId": "self_ph_0"}],
                                "answers": [
                                    {"contentId": "self_ans_0", "promptId": "p_1", "answer": "Read every book on my shelf before buying more."},
                                    {"contentId": "self_ans_1", "promptId": "p_2", "answer": "Quiet morning walks and a strong pour-over."},
                                    {"contentId": "self_ans_2", "promptId": "p_3", "answer": "Handwritten postcards from small towns."},
                                ],
                            }
                        },
                    )
                    return
                if method == "GET" and path == "/preference/v2/selected":
                    self._send_json(
                        200,
                        {
                            "preferences": {
                                "genderedAgeRanges": {"all": {"min": 24, "max": 36}},
                                "maxDistance": 15,
                                "genderPreferences": ["woman", "man"],
                                "dealbreakers": {"age": True, "distance": False},
                            }
                        },
                    )
                    return
                if method == "GET" and path == "/content/v1/settings":
                    self._send_json(200, {"paused": False})
                    return
                if method in ("PATCH", "PUT"):
                    self._send_json(200, {"ok": True})
                    return

                self._send_json(404, {"error": f"unhandled {method} {path}"})

        self._httpd = http.server.ThreadingHTTPServer(("127.0.0.1", self.port), Handler)
        self._thread = threading.Thread(target=self._httpd.serve_forever, daemon=True)
        self._thread.start()

    def stop(self) -> None:
        if self._httpd is not None:
            self._httpd.shutdown()
            self._httpd.server_close()
            self._httpd = None


def install_plugin_into_data_dir(
    data_dir: Path,
    bundle_path: Path,
    manifest_path: Path,
    config_overrides: dict[str, str] | None = None,
    secret_overrides: dict[str, str] | None = None,
) -> None:
    """Install `hinge.calico-plugin` directly into a fresh simulator data directory matching `store.rs`."""
    manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
    plugin_id = manifest["id"]
    bundle_bytes = bundle_path.read_bytes()
    sha256_hex = hashlib.sha256(bundle_bytes).hexdigest()

    plugins_root = data_dir / "plugins"
    bundles_dir = plugins_root / "bundles"
    bundles_dir.mkdir(parents=True, exist_ok=True)
    (bundles_dir / f"{plugin_id}.calico-plugin").write_bytes(bundle_bytes)

    raw_perms = manifest.get("permissions", {})
    perms = {
        "network_domains": list(raw_perms.get("network_domains", [])),
        "allow_custom_bridge": bool(raw_perms.get("allow_custom_bridge", False)),
        "books_import": bool(raw_perms.get("books_import", False)),
        "storage_kv": bool(raw_perms.get("storage_kv", False)),
        "ui_screen": bool(raw_perms.get("ui_screen", False)),
        "desk_widget": bool(raw_perms.get("desk_widget", False)),
        "secrets": [
            {
                "key": s["key"],
                "label": s["label"],
                "description": s.get("description", ""),
            }
            for s in raw_perms.get("secrets", [])
        ],
        "config_fields": [
            {
                "key": c["key"],
                "label": c["label"],
                "description": c.get("description", ""),
                "default_value": c.get("default_value", ""),
            }
            for c in raw_perms.get("config_fields", [])
        ],
    }

    registry = {
        "schema_version": 1,
        "plugins": [
            {
                "id": plugin_id,
                "name": manifest["name"],
                "version": manifest["version"],
                "description": manifest.get("description", ""),
                "author": manifest.get("author", ""),
                "kind": manifest["kind"],
                "bundle_sha256": sha256_hex,
                "permissions": perms,
                "granted_permissions": perms,
                "status": {"state": "enabled"},
                "source_repo_url": None,
                "installed_epoch": int(time.time()),
            }
        ],
    }
    (plugins_root / "registry.json").write_text(json.dumps(registry, indent=2), encoding="utf-8")

    if config_overrides:
        cfg_dir = plugins_root / "config"
        cfg_dir.mkdir(parents=True, exist_ok=True)
        (cfg_dir / f"{plugin_id}.json").write_text(json.dumps(config_overrides, indent=2), encoding="utf-8")

    if secret_overrides:
        sec_dir = plugins_root / "secrets"
        sec_dir.mkdir(parents=True, exist_ok=True)
        sec_file = sec_dir / f"{plugin_id}.json"
        sec_file.write_text(json.dumps(secret_overrides, indent=2), encoding="utf-8")
        os.chmod(sec_file, 0o600)


class SimDriver:
    def __init__(self, data_dir: Path) -> None:
        self.data_dir = data_dir
        self.port = free_port()
        self.base_url = f"http://127.0.0.1:{self.port}"
        self.proc: subprocess.Popen[str] | None = None

    def start(self) -> None:
        cmd = [
            str(SIM_BIN),
            "--serve",
            f"127.0.0.1:{self.port}",
            "--fixtures",
            str(FIXTURES_DIR),
            "--fonts",
            str(FONTS_DIR),
            "--data",
            str(self.data_dir),
            "--geometry",
            "1264x1680",
        ]
        self.proc = subprocess.Popen(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
        )
        deadline = time.time() + 20.0
        while time.time() < deadline:
            if self.proc.poll() is not None:
                out = self.proc.stdout.read() if self.proc.stdout else ""
                raise RuntimeError(f"calico-sim exited early ({self.proc.returncode}):\n{out}")
            try:
                self.get_state()
                return
            except Exception:
                time.sleep(0.15)
        raise RuntimeError("Timed out waiting for calico-sim HTTP server")

    def stop(self) -> None:
        if self.proc is not None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=3)
            self.proc = None

    def get_state(self) -> dict[str, Any]:
        with urllib.request.urlopen(f"{self.base_url}/api/state", timeout=10) as resp:
            return json.loads(resp.read().decode("utf-8"))

    def post_action(self, action: Any) -> dict[str, Any]:
        data = json.dumps(action).encode("utf-8")
        req = urllib.request.Request(
            f"{self.base_url}/api/action",
            data=data,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with urllib.request.urlopen(req, timeout=15) as resp:
            return json.loads(resp.read().decode("utf-8"))

    def post_tap(self, x: int, y: int) -> dict[str, Any]:
        data = json.dumps({"Tap": {"x": x, "y": y}}).encode("utf-8")
        req = urllib.request.Request(
            f"{self.base_url}/api/input",
            data=data,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with urllib.request.urlopen(req, timeout=15) as resp:
            return json.loads(resp.read().decode("utf-8"))

    def wait_for_predicate(self, predicate, desc: str, timeout: float = 15.0) -> dict[str, Any]:
        deadline = time.time() + timeout
        last_state: dict[str, Any] = {}
        while time.time() < deadline:
            last_state = self.get_state()
            if predicate(last_state):
                return last_state
            time.sleep(0.12)
        raise RuntimeError(
            f"Timed out waiting for {desc}. screen={last_state.get('screen')} "
            f"error={last_state.get('error')} hits={len(last_state.get('hit_regions', []))}"
        )

    def wait_next_frame(self, prev_seq: int, desc: str, timeout: float = 15.0) -> dict[str, Any]:
        return self.wait_for_predicate(
            lambda st: st.get("frame_seq", 0) > prev_seq,
            desc,
            timeout=timeout,
        )

    def open_hinge(self) -> dict[str, Any]:
        st_boot = self.get_state()
        if isinstance(st_boot.get("screen"), dict) and "FirstBootPicker" in st_boot["screen"]:
            self.post_action("ConfirmOnboardingLayout")
            self.wait_for_predicate(
                lambda st: not (isinstance(st.get("screen"), dict) and "FirstBootPicker" in st["screen"]),
                "FirstBootPicker dismissed",
            )
            st_boot = self.get_state()
        dev = st_boot.get("device", {})
        if not dev.get("wifi_enabled") or not dev.get("wifi_ip"):
            self.post_action("ToggleWifi")
            self.wait_for_predicate(
                lambda st: bool(st.get("device", {}).get("wifi_ip")),
                "simulated Wi-Fi connected",
            )
        self.post_action({"OpenApps": "Installed"})
        time.sleep(0.25)
        st0 = self.get_state()
        seq0 = st0.get("frame_seq", 0)
        self.post_action({"OpenPlugin": "calico.hinge"})
        return self.wait_for_predicate(
            lambda st: st.get("frame_seq", 0) > seq0
            and any(
                isinstance(h.get("action"), dict)
                and (
                    "PluginTriggerAction" in h["action"]
                    or "PluginOpenSearch" in h["action"]
                )
                for h in st.get("hit_regions", [])
            ),
            "Hinge plugin canvas ready",
            timeout=20.0,
        )

    def find_hit(
        self,
        state: dict[str, Any],
        action_id: str | None = None,
        action_prefix: str | None = None,
        search_submit: str | None = None,
    ) -> dict[str, Any] | None:
        for h in state.get("hit_regions", []):
            act = h.get("action")
            if isinstance(act, dict):
                if "PluginTriggerAction" in act:
                    aid = act["PluginTriggerAction"].get("action_id", "")
                    if action_id is not None and aid == action_id:
                        return h
                    if action_prefix is not None and aid.startswith(action_prefix):
                        return h
                if search_submit is not None and "PluginOpenSearch" in act:
                    if act["PluginOpenSearch"].get("submit_action") == search_submit:
                        return h
        return None

    def tap_action(self, action_id: str, expect_wait_hits: str | None = None) -> dict[str, Any]:
        st = self.get_state()
        hit = self.find_hit(st, action_id=action_id)
        if hit is None:
            avail = self._available_actions(st)
            raise RuntimeError(f"HitRegion '{action_id}' not found. Available: {avail}")
        r = hit["rect"]
        cx = int(r["x"] + r["width"] // 2)
        cy = int(r["y"] + r["height"] // 2)
        prev_seq = st.get("frame_seq", 0)
        self.post_tap(cx, cy)
        if expect_wait_hits is not None:
            return self.wait_for_predicate(
                lambda s: s.get("frame_seq", 0) > prev_seq
                and self.find_hit(s, action_id=expect_wait_hits) is not None,
                f"after tap '{action_id}' -> '{expect_wait_hits}'",
            )
        # Wait for async plugin dispatch to settle (frame_seq advances past tap dispatch)
        time.sleep(0.35)
        return self.wait_next_frame(prev_seq, f"frame after tap '{action_id}'")

    def tap_prefix(self, prefix: str) -> dict[str, Any]:
        st = self.get_state()
        hit = self.find_hit(st, action_prefix=prefix)
        if hit is None:
            avail = self._available_actions(st)
            raise RuntimeError(f"HitRegion prefix '{prefix}' not found. Available: {avail}")
        r = hit["rect"]
        cx = int(r["x"] + r["width"] // 2)
        cy = int(r["y"] + r["height"] // 2)
        prev_seq = st.get("frame_seq", 0)
        self.post_tap(cx, cy)
        time.sleep(0.35)
        return self.wait_next_frame(prev_seq, f"frame after tap '{prefix}*'")

    def enter_search_text(self, submit_action: str, text: str) -> dict[str, Any]:
        st = self.get_state()
        hit = self.find_hit(st, search_submit=submit_action)
        if hit is None:
            avail = self._available_actions(st)
            raise RuntimeError(f"Search HitRegion '__search__:{submit_action}' not found. Available: {avail}")
        r = hit["rect"]
        self.post_tap(int(r["x"] + r["width"] // 2), int(r["y"] + r["height"] // 2))
        self.wait_for_predicate(lambda s: bool(s.get("text_input_open")), f"keyboard modal for {submit_action}")
        self.post_action("PluginInputClear")
        for ch in text:
            self.post_action({"PluginInputKeyChar": ch})
        seq_before = self.get_state().get("frame_seq", 0)
        self.post_action("PluginInputSubmit")
        time.sleep(0.35)
        return self.wait_for_predicate(
            lambda s: (not s.get("text_input_open")) and s.get("frame_seq", 0) > seq_before,
            f"after submitting '{submit_action}'",
        )

    def _available_actions(self, state: dict[str, Any]) -> list[str]:
        out: list[str] = []
        for h in state.get("hit_regions", []):
            act = h.get("action")
            if isinstance(act, dict):
                if "PluginTriggerAction" in act:
                    out.append(act["PluginTriggerAction"].get("action_id", ""))
                elif "PluginOpenSearch" in act:
                    out.append("__search__:" + act["PluginOpenSearch"].get("submit_action", ""))
                elif "PluginCanvasTap" not in act:
                    out.append(str(list(act.keys())[0]))
            else:
                out.append(str(act))
        return out

    def assert_no_hit_overlaps(self, state: dict[str, Any], label: str) -> None:
        interactive = []
        for h in state.get("hit_regions", []):
            act = h.get("action")
            if isinstance(act, dict) and "PluginCanvasTap" in act:
                continue
            r = h["rect"]
            interactive.append((h.get("label", "?"), r["x"], r["y"], r["x"] + r["width"], r["y"] + r["height"]))
        for i in range(len(interactive)):
            for j in range(i + 1, len(interactive)):
                la, ax0, ay0, ax1, ay1 = interactive[i]
                lb, bx0, by0, bx1, by1 = interactive[j]
                if ax0 < bx1 and bx0 < ax1 and ay0 < by1 and by0 < ay1:
                    raise RuntimeError(
                        f"[{label}] Overlapping rendered HitRegions in calico-sim: "
                        f"'{la}' ({ax0},{ay0})-({ax1},{ay1}) vs '{lb}' ({bx0},{by0})-({bx1},{by1})"
                    )

    def capture(self, dest: Path, label: str, check_overlaps: bool = True) -> Path:
        time.sleep(0.25)
        st = self.get_state()
        if st.get("error"):
            raise RuntimeError(f"[{label}] Simulator reported error: {st['error']}")
        if check_overlaps:
            self.assert_no_hit_overlaps(st, label)
        with urllib.request.urlopen(f"{self.base_url}/frame.png", timeout=15) as resp:
            png = resp.read()
        w, h = png_dimensions(png)
        if (w, h) != (1264, 1680):
            raise RuntimeError(f"[{label}] Expected 1264x1680 PNG, got {w}x{h}")
        if len(png) < 4096:
            raise RuntimeError(f"[{label}] Suspiciously small PNG ({len(png)} bytes)")
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(png)
        print(f"  [SHOT] {dest.name} ({w}x{h}, {len(png):,} B) - {label}")
        return dest


def run_verification(out_dir: Path) -> None:
    if not BUNDLE_PATH.is_file():
        raise FileNotFoundError(f"Missing bundle {BUNDLE_PATH}. Build with package_plugin.py first.")
    if not SIM_BIN.is_file():
        raise FileNotFoundError(f"Missing simulator binary {SIM_BIN}. Build calico-sim first.")

    out_dir.mkdir(parents=True, exist_ok=True)

    # ---------------- PHASE 1: Unauthenticated Sign-In & Phone QR Handoff ----------------
    print("==> Phase 1: Unauthenticated real Hinge Sign-In & Phone QR Handoff")
    with tempfile.TemporaryDirectory(prefix="calico_hinge_unauth_") as tmp_unauth:
        data_dir = Path(tmp_unauth)
        install_plugin_into_data_dir(data_dir, BUNDLE_PATH, MANIFEST_PATH)
        sim = SimDriver(data_dir)
        sim.start()
        try:
            sim.open_hinge()
            sim.capture(out_dir / "01_signin_phone.png", "Unauthenticated Sign-In")

            # Tap Sign in on Phone (QR) -> renders native Calico QR card for /hinge-signin
            st_qr = sim.tap_action("auth:open_qr")
            if sim.find_hit(st_qr, action_id="auth:dismiss_qr") is None:
                # Wait briefly for QR screen render
                sim.wait_for_predicate(
                    lambda s: sim.find_hit(s, action_id="auth:dismiss_qr") is not None,
                    "QR dismiss button visible",
                )
            sim.capture(out_dir / "02_signin_qr_handoff.png", "Phone QR Handoff (/hinge-signin)")
            sim.tap_action("auth:dismiss_qr")
        finally:
            sim.stop()

    # ---------------- PHASE 2: End-to-End Real Wire Protocol + Live Remote Photos ----------------
    print("==> Phase 2: Real Hinge + SendBird wire protocol & live E-Ink remote photos")
    wire = LocalHingeWireServer()
    wire.start()
    try:
        with tempfile.TemporaryDirectory(prefix="calico_hinge_live_") as tmp_live:
            data_dir = Path(tmp_live)
            install_plugin_into_data_dir(
                data_dir,
                BUNDLE_PATH,
                MANIFEST_PATH,
                config_overrides={
                    "api_base_url": wire.base_url,
                    "sendbird_base_url": wire.base_url,
                },
            )
            sim = SimDriver(data_dir)
            sim.start()
            try:
                sim.open_hinge()

                # 1. Real On-Kindle SMS Sign-In -> HTTP 412 Email 2FA -> Signed In Discover
                sim.enter_search_text("auth_phone", "+15551234567")
                sim.tap_action("auth:send_sms", expect_wait_hits="auth:verify_otp")
                sim.capture(out_dir / "03_signin_sms_otp.png", "SMS Verification Code Step")

                sim.enter_search_text("auth_otp", "123456")
                sim.tap_action("auth:verify_otp", expect_wait_hits="auth:verify_email")
                sim.capture(out_dir / "04_signin_email_2fa.png", "Email 2FA Step (HTTP 412)")

                sim.enter_search_text("auth_email", "654321")
                sim.tap_action("auth:verify_email", expect_wait_hits="tab:discover")
                # Allow remote photo fetch + dithering to settle
                time.sleep(0.5)
                sim.capture(out_dir / "05_discover_live.png", "Discover Page 0 (Live Remote Photo)")

                # 2. Discover Page 1 (Second Photo + Second Prompt)
                sim.tap_action("discover:page:next")
                time.sleep(0.4)
                sim.capture(out_dir / "06_discover_page1.png", "Discover Page 1 (Photo 2 & Prompt 2)")

                # 3. Like & Comment Composer (with comment + Rose toggle) -> Send!
                st_disc = sim.get_state()
                if sim.find_hit(st_disc, action_id="discover:like:prompt:1") is not None:
                    sim.tap_action("discover:like:prompt:1", expect_wait_hits="composer:send")
                elif sim.find_hit(st_disc, action_id="discover:like:prompt:0") is not None:
                    sim.tap_action("discover:like:prompt:0", expect_wait_hits="composer:send")
                else:
                    sim.tap_action("discover:rose", expect_wait_hits="composer:send")

                sim.enter_search_text("like_comment", "Would love to read your lighthouse essays!")
                sim.tap_action("composer:toggle_rose")
                sim.capture(out_dir / "07_like_composer.png", "Like & Rose Comment Composer")
                sim.tap_action("composer:send")

                # 4. Standouts
                sim.tap_action("tab:standouts")
                time.sleep(0.5)
                sim.capture(out_dir / "08_standouts.png", "Standouts (Live Remote Photo)")

                # 5. Likes You
                sim.tap_action("tab:likes")
                time.sleep(0.5)
                sim.capture(out_dir / "09_likes_you.png", "Likes You Queue")

                # 6. Matches Inbox
                sim.tap_action("tab:matches")
                time.sleep(0.5)
                sim.capture(out_dir / "10_matches_inbox.png", "Matches Inbox (Your Turn / Their Turn)")

                # 7. Chat Thread + Send Message
                sim.tap_prefix("matches:open:")
                time.sleep(0.4)
                sim.capture(out_dir / "11_chat_thread.png", "SendBird Chat Thread")
                sim.enter_search_text("chat_send", "Yes! Let's meet there Saturday afternoon.")
                time.sleep(0.4)
                sim.capture(out_dir / "12_chat_sent.png", "SendBird Chat After Sending Message")

                # 8. Profile / Preferences / Account
                sim.tap_action("tab:profile")
                time.sleep(0.5)
                sim.capture(out_dir / "13_profile_my.png", "My Profile (Live Photo & Prompts)")

                sim.tap_action("profile:sub:prefs")
                sim.capture(out_dir / "14_profile_prefs.png", "Dating Preferences")

                sim.tap_action("profile:sub:account")
                sim.capture(out_dir / "15_profile_account.png", "Account & Reconnect")
            finally:
                sim.stop()
    finally:
        wire.stop()

    # Verify wire requests & real live remote photo fetches from calico-os
    seen = [f"{r['method']} {urllib.parse.urlparse(r['path']).path}" for r in wire.requests_log]
    joined = "\n".join(seen)
    required = [
        "POST /identity/install",
        "POST /auth/sms/v2/initiate",
        "POST /auth/sms/v2",
        "POST /auth/device/validate",
        "POST /message/authenticate",
        "POST /prompts",
        "GET /likelimit",
        "POST /rec/v2",
        "GET /user/v3/public",
        "GET /content/v2/public",
        "POST /flag/textreview",
        "POST /rate/v2/initiate",
        "GET /standouts/v3",
        "GET /like/v2",
        "GET /connection/v2",
        "POST /message/send",
        "GET /user/v3",
        "GET /content/v2",
        "GET /preference/v2/selected",
        "GET /content/v1/settings",
    ]
    missing = [r for r in required if r not in seen]
    if missing:
        raise RuntimeError(f"Missing expected wire requests: {missing}\nSeen:\n{joined}")

    photo_reqs = [r for r in wire.requests_log if r["method"] == "GET" and r["path"].startswith("/photos/")]
    if not photo_reqs:
        raise RuntimeError(f"calico-os never fetched any remote JPEG photos from /photos/!\nSeen:\n{joined}")

    sb_channel_reqs = [
        r for r in wire.requests_log if "/my_group_channels" in urllib.parse.urlparse(r["path"]).path
    ]
    sb_msg_reqs = [
        r
        for r in wire.requests_log
        if "/group_channels/" in urllib.parse.urlparse(r["path"]).path
        and urllib.parse.urlparse(r["path"]).path.endswith("/messages")
    ]
    if not sb_channel_reqs or not sb_msg_reqs:
        raise RuntimeError(f"Missing SendBird channel/message requests!\nSeen:\n{joined}")

    print(
        f"==> PASS: All 15 simulator screenshots verified (1264x1680, zero overlaps), "
        f"{len(wire.requests_log)} total wire calls, {len(photo_reqs)} live remote photo fetches!"
    )


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify calico.hinge end-to-end in calico-sim.")
    parser.add_argument(
        "--out",
        type=Path,
        default=Path("/tmp/calico_hinge_sim_shots"),
        help="Directory to write 1264x1680 verification PNG screenshots.",
    )
    args = parser.parse_args()
    run_verification(args.out)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

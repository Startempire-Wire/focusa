#!/usr/bin/env python3
"""Shared provider-agnostic SMS ingest ledger (iPhone Shortcuts / Mac relay / future adapters).

One canonical implementation (DRY) used by the SMS broker, contract tests, and CLI.
"""
from __future__ import annotations

import hashlib
import hmac
import json
import os
import sys
import threading
import time
from pathlib import Path

INGEST_SCHEMA = "focusa.sms_ingest.v1"
SUPPORTED_INGEST_PROVIDERS = ("iphone_shortcuts_ingest", "iphone_mac_relay")
DEFAULT_INGEST_FILE = Path("/var/lib/focusa-sms-broker/ingest.jsonl")
DEFAULT_SECRET_FILE = Path("/etc/focusa/sms/ingest-secret")
_LOCK = threading.Lock()


def ingest_file(override: Path | None = None) -> Path:
    if override is not None:
        return override
    return Path(os.environ.get("FOCUSA_SMS_INGEST_FILE", str(DEFAULT_INGEST_FILE)))


def load_ingest_secret(override: str | None = None) -> str:
    if override is not None:
        return override
    env_val = os.environ.get("FOCUSA_SMS_INGEST_SECRET", "").strip()
    if env_val:
        return env_val
    path = Path(os.environ.get("FOCUSA_SMS_INGEST_SECRET_FILE", str(DEFAULT_SECRET_FILE)))
    if path.exists():
        return path.read_text(encoding="utf-8").strip()
    return ""


def canonical_signing_payload(body: dict) -> bytes:
    parts = [
        str(body.get("provider", "")),
        str(body.get("sender_handle", "")),
        str(body.get("received_at", "")),
        str(body.get("body", "")),
    ]
    return "|".join(parts).encode("utf-8")


def sign_envelope(body: dict, secret: str) -> str:
    return hmac.new(secret.encode("utf-8"), canonical_signing_payload(body), hashlib.sha256).hexdigest()


def verify_signature(body: dict, secret: str) -> bool:
    provided = str(body.get("hmac_sha256", "")).strip().lower()
    if not secret or not provided:
        return False
    expected = sign_envelope(body, secret).lower()
    return hmac.compare_digest(provided, expected)


def thread_handle_for(provider: str, sender_handle: str) -> str:
    digest = hashlib.sha256(f"{provider}\0{sender_handle}".encode("utf-8")).hexdigest()[:16]
    return f"ingest-{digest}"


def ingest_message(
    body: dict,
    *,
    secret: str | None = None,
    ledger_path: Path | None = None,
    require_signature: bool = True,
) -> dict:
    if not isinstance(body, dict):
        raise ValueError("invalid_payload")
    if body.get("schema") != INGEST_SCHEMA:
        raise ValueError("invalid_schema")
    provider = str(body.get("provider", "")).strip()
    if provider not in SUPPORTED_INGEST_PROVIDERS:
        raise ValueError("unsupported_provider")
    sender = str(body.get("sender_handle", "")).strip()
    text = str(body.get("body", "")).strip()
    if not sender or not text:
        raise ValueError("missing_sender_or_body")

    if require_signature:
        resolved_secret = load_ingest_secret(secret)
        if not resolved_secret:
            raise ValueError("ingest_secret_unconfigured")
        if not verify_signature(body, resolved_secret):
            raise ValueError("invalid_signature")

    received_at = str(body.get("received_at") or time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()))
    display_name = str(body.get("display_name") or sender).strip()
    t_handle = thread_handle_for(provider, sender)
    ts = time.time()
    msg_id = "msg-" + hashlib.sha256(f"{t_handle}\0{received_at}\0{text}\0{ts}".encode("utf-8")).hexdigest()[:16]

    record = {
        "schema": INGEST_SCHEMA,
        "provider": provider,
        "connector_id": str(body.get("connector_id") or "communications-iphone-1"),
        "thread_handle": t_handle,
        "message_id": msg_id,
        "sender_handle": sender,
        "display_name": display_name,
        "received_at": received_at,
        "ingested_at": ts,
        "body": text,
    }
    target = ingest_file(ledger_path)
    target.parent.mkdir(parents=True, exist_ok=True)
    with _LOCK:
        with target.open("a", encoding="utf-8") as fh:
            fh.write(json.dumps(record, separators=(",", ":")) + "\n")
    return {
        "provider": provider,
        "thread_handle": t_handle,
        "message_id": msg_id,
        "received_at": received_at,
    }


def _load_records(ledger_path: Path | None = None) -> list[dict]:
    target = ingest_file(ledger_path)
    if not target.exists():
        return []
    rows = []
    with _LOCK:
        for line in target.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                rows.append(json.loads(line))
            except Exception:
                continue
    return rows


def list_ingested_threads(limit: int = 50, *, ledger_path: Path | None = None) -> list[dict]:
    by_thread: dict[str, dict] = {}
    for rec in _load_records(ledger_path):
        th = rec.get("thread_handle", "")
        if not th:
            continue
        by_thread[th] = {
            "thread_handle": th,
            "display_name": rec.get("display_name") or rec.get("sender_handle", ""),
            "participant_handles": [rec.get("sender_handle", "")],
            "unread_count": 0,
            "last_message_at": rec.get("received_at", ""),
            "snippet": rec.get("body", "")[:140],
            "provider": rec.get("provider", "iphone_shortcuts_ingest"),
            "source_kind": "ingest",
            "_ts": float(rec.get("ingested_at", 0.0)),
        }
    ordered = sorted(by_thread.values(), key=lambda r: r["_ts"], reverse=True)[:limit]
    for item in ordered:
        item.pop("_ts", None)
    return ordered


def read_ingested_messages(thread_handle: str, limit: int = 50, *, ledger_path: Path | None = None) -> list[dict]:
    matches = [
        {
            "message_id": rec.get("message_id", ""),
            "sender": rec.get("display_name") or rec.get("sender_handle", ""),
            "body": rec.get("body", ""),
            "received_at": rec.get("received_at", ""),
            "provider": rec.get("provider", ""),
        }
        for rec in _load_records(ledger_path)
        if rec.get("thread_handle") == thread_handle
    ]
    return matches[-limit:]


def find_recent_ingested_otp_candidates(after_ts: float, *, ledger_path: Path | None = None) -> list[dict]:
    return [
        {
            "provider": rec.get("provider", ""),
            "sender_handle": rec.get("sender_handle", ""),
            "display_name": rec.get("display_name", ""),
            "body": rec.get("body", ""),
            "received_at": rec.get("received_at", ""),
            "ingested_at": float(rec.get("ingested_at", 0.0)),
        }
        for rec in _load_records(ledger_path)
        if float(rec.get("ingested_at", 0.0)) >= after_ts
    ]


def describe() -> dict:
    return {
        "schema": "focusa.sms_ingest_describe.v1",
        "ingest_schema": INGEST_SCHEMA,
        "supported_providers": list(SUPPORTED_INGEST_PROVIDERS),
        "endpoint": "/v1/sms/ingest",
        "secret_file_default": str(DEFAULT_SECRET_FILE),
        "secret_file_env": "FOCUSA_SMS_INGEST_SECRET_FILE",
        "ledger_file_default": str(DEFAULT_INGEST_FILE),
        "ledger_file_env": "FOCUSA_SMS_INGEST_FILE",
        "signing": "HMAC-SHA256 hex over '<provider>|<sender_handle>|<received_at>|<body_text>'",
    }


if __name__ == "__main__":
    if len(sys.argv) >= 2 and sys.argv[1] == "--describe":
        print(json.dumps(describe(), indent=2))
        raise SystemExit(0)
    print(json.dumps({"ok": False, "error": "usage: focusa_sms_ingest.py --describe"}))
    raise SystemExit(2)

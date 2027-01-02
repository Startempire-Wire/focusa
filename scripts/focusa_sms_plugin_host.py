#!/usr/bin/env python3
"""Focusa SMS plugin host — hooks and filters for the pair-once connector.

One implementation shared by the broker, supervisor, tests, and tooling (DRY).
Plugins are standalone modules exposing a ``focusa.sms_plugin.v1`` manifest plus
optional ``on_hook(event, payload)`` / ``on_filter(name, value, context)`` callables.

Hooks are notifications: a failing hook is audited and never propagates.
Filters transform values in load order: a failing filter is audited and skipped.
Plugins must be side-effect-safe under concurrency and must never raise into the
connector on the hook path; on the filter path the first failure is skipped so one
bad plugin cannot strand a value.

Manifest schema (focusa.sms_plugin.v1):
    PLUGIN = {
        "schema": "focusa.sms_plugin.v1",
        "plugin_id": str,            # unique, stable
        "version": str,              # semantic version
        "hooks": [event, ...],       # subscribed hook events (see HOOK_EVENTS)
        "filters": [name, ...],      # subscribed filter names (see FILTER_NAMES)
    }
"""
from __future__ import annotations

import importlib.util
import json
import os
import sys
from pathlib import Path
from typing import Any, Callable, Iterable

PLUGIN_SCHEMA = "focusa.sms_plugin.v1"
DEFAULT_PLUGIN_DIR = Path("/etc/focusa/sms/plugins")

#: Hook events the connector emits. Value-free unless a payload says otherwise.
HOOK_EVENTS = (
    "otp.challenged",
    "otp.injected",
    "threads.listed",
    "messages.read",
    "messages.searched",
    "message.sent",
    "message.ingested",
    "checkpoint.sealed",
    "grant.authorized",
    "grant.rejected",
    "connector.revoked",
)

#: Filter points. A filter returns the (possibly transformed) value.
FILTER_NAMES = ("send.body", "thread.result", "otp.message")


def plugin_dir() -> Path:
    return Path(os.environ.get("FOCUSA_SMS_PLUGIN_DIR", str(DEFAULT_PLUGIN_DIR)))


def load_plugins(
    directory: Path | None = None,
    audit: Callable[..., None] | None = None,
) -> list[dict]:
    """Load plugin modules from the plugin directory; invalid ones are audited+skipped."""
    root = directory or plugin_dir()
    loaded: list[dict] = []
    if not root.is_dir():
        return loaded
    for path in sorted(root.glob("*.py")):
        try:
            loaded.append(_load_one(path))
        except Exception as exc:  # a broken plugin never breaks the connector
            if audit is not None:
                audit("plugin.load", "blocked", failure_class=type(exc).__name__, target_handle=path.name)
    return loaded


def _load_one(path: Path) -> dict:
    """Import and validate one plugin module; raises ValueError when invalid."""
    spec = importlib.util.spec_from_file_location(f"focusa_sms_plugin_{path.stem}", path)
    if spec is None or spec.loader is None:
        raise ValueError("unimportable plugin module")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    manifest = getattr(module, "PLUGIN", None)
    if not isinstance(manifest, dict):
        raise ValueError("missing PLUGIN manifest")
    if manifest.get("schema") != PLUGIN_SCHEMA:
        raise ValueError("schema mismatch")
    if not manifest.get("plugin_id") or not manifest.get("version"):
        raise ValueError("missing plugin_id or version")
    return {"plugin_id": manifest["plugin_id"], "manifest": manifest, "module": module}


def dispatch_hook(
    plugins: Iterable[dict],
    event: str,
    payload: dict,
    audit: Callable[..., None] | None = None,
) -> None:
    """Notify every subscribed plugin; hook failures are audited, never raised."""
    for entry in plugins:
        if event not in entry["manifest"].get("hooks", []):
            continue
        hook = getattr(entry["module"], "on_hook", None)
        if hook is None:
            if audit is not None:
                audit("plugin.hook", "blocked", failure_class="missing_on_hook", target_handle=entry["plugin_id"])
            continue
        try:
            hook(event, payload)
        except Exception as exc:
            if audit is not None:
                audit("plugin.hook", "blocked", failure_class=type(exc).__name__, target_handle=entry["plugin_id"])


def apply_filter(
    plugins: Iterable[dict],
    name: str,
    value: Any,
    context: dict,
    audit: Callable[..., None] | None = None,
) -> Any:
    """Run subscribed filters in load order; a failing filter is audited and skipped."""
    for entry in plugins:
        if name not in entry["manifest"].get("filters", []):
            continue
        fn = getattr(entry["module"], "on_filter", None)
        if fn is None:
            if audit is not None:
                audit("plugin.filter", "blocked", failure_class="missing_on_filter", target_handle=entry["plugin_id"])
            continue
        try:
            value = fn(name, value, context)
        except Exception as exc:
            if audit is not None:
                audit("plugin.filter", "blocked", failure_class=type(exc).__name__, target_handle=entry["plugin_id"])
    return value


PLUGIN_TEMPLATE = '''#!/usr/bin/env python3
"""__PLUGIN_ID__ — Focusa SMS plugin (agent-authored).

Contract: __SCHEMA__ — discover live with:
  python3 focusa_sms_plugin_host.py --describe

Hooks are notifications: raising is safe (the host audits and isolates).
Filters transform values: return the new value; raising is audited and skipped.
Keep payloads value-free unless the operation guarantees non-secret content.
"""
from __future__ import annotations

PLUGIN = {
    "schema": "__SCHEMA__",
    "plugin_id": "__PLUGIN_ID__",
    "version": "0.1.0",
    "hooks": [],  # e.g. ["otp.injected", "message.sent"]
    "filters": [],  # e.g. ["send.body"]
}


def on_hook(event: str, payload: dict) -> None:
    """React to connector events."""


def on_filter(name: str, value, context: dict):
    """Transform a value; return it unchanged when not interested."""
    return value
'''


def describe() -> dict:
    return {
        "schema": "focusa.sms_plugin_describe.v1",
        "plugin_schema": PLUGIN_SCHEMA,
        "plugin_dir_default": str(DEFAULT_PLUGIN_DIR),
        "plugin_dir_env": "FOCUSA_SMS_PLUGIN_DIR",
        "hook_events": list(HOOK_EVENTS),
        "filters": list(FILTER_NAMES),
        "manifest_fields": ["schema", "plugin_id", "version", "hooks", "filters"],
        "docs": {
            "spec": "/home/wirebot/focusa/docs/100-focusa-sms-connector-framework-and-operations-spec.md",
            "api_and_examples": "/home/wirebot/focusa/docs/196-focusa-sms-extensible-api-and-agent-surface-guide.md",
            "skill": "/root/.pi/agent/skills/sms-plugin-authoring/SKILL.md",
        },
        "callables": {
            "on_hook(event, payload)": "notification; failures audited (plugin.hook), never raised into the connector",
            "on_filter(name, value, context)": "transform; failures audited (plugin.filter) and skipped; must return the value",
        },
        "agent_authoring_loop": [
            "python3 focusa_sms_plugin_host.py --describe",
            "python3 focusa_sms_plugin_host.py --scaffold <plugin_id>",
            "edit the scaffolded plugin file",
            "python3 focusa_sms_plugin_host.py --check <plugin.py>",
            "python3 test_focusa_sms_plugin_host.py (extend with a contract test)",
            "systemctl restart focusa-sms-appliance.service",
            "verify via /var/lib/focusa-sms-broker/audit.jsonl (plugin.load / plugin.hook entries)",
        ],
    }


def scaffold(plugin_id: str) -> Path:
    directory = plugin_dir()
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / f"{plugin_id}.py"
    if path.exists():
        raise ValueError(f"plugin already exists: {path}")
    path.write_text(
        PLUGIN_TEMPLATE.replace("__PLUGIN_ID__", plugin_id).replace("__SCHEMA__", PLUGIN_SCHEMA),
        encoding="utf-8",
    )
    return path


def check(path: Path) -> dict:
    try:
        entry = _load_one(path)
    except Exception as exc:
        return {"ok": False, "plugin_id": path.stem, "failure_class": type(exc).__name__, "error": str(exc)}
    manifest = entry["manifest"]
    missing = [
        name
        for name, subscribed in (("on_hook", manifest.get("hooks")), ("on_filter", manifest.get("filters")))
        if subscribed and not hasattr(entry["module"], name)
    ]
    return {
        "ok": not missing,
        "plugin_id": entry["plugin_id"],
        "version": manifest.get("version"),
        "hooks": manifest.get("hooks", []),
        "filters": manifest.get("filters", []),
        "missing_callables": missing,
    }


def main(argv: list[str]) -> int:
    if len(argv) >= 2 and argv[1] == "--describe":
        print(json.dumps(describe(), indent=2))
        return 0
    if len(argv) >= 3 and argv[1] == "--scaffold":
        try:
            path = scaffold(argv[2])
        except ValueError as exc:
            print(json.dumps({"ok": False, "error": str(exc)}))
            return 1
        print(json.dumps({"ok": True, "path": str(path)}))
        return 0
    if len(argv) >= 3 and argv[1] == "--check":
        verdict = check(Path(argv[2]))
        print(json.dumps(verdict, indent=2))
        return 0 if verdict["ok"] else 1
    print(json.dumps({"ok": False, "error": "usage: focusa_sms_plugin_host.py --describe | --scaffold <plugin_id> | --check <plugin.py>"}))
    return 2


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
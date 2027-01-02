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
import os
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
            loaded.append({"plugin_id": manifest["plugin_id"], "manifest": manifest, "module": module})
        except Exception as exc:  # a broken plugin never breaks the connector
            if audit is not None:
                audit("plugin.load", "blocked", failure_class=type(exc).__name__, target_handle=path.name)
    return loaded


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
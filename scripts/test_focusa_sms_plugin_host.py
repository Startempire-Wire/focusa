#!/usr/bin/env python3
"""Contract tests for the Focusa SMS plugin host: hooks, filters, fail-soft loading."""
from __future__ import annotations

import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from focusa_sms_plugin_host import PLUGIN_SCHEMA, apply_filter, dispatch_hook, load_plugins

GOOD = f'''
PLUGIN = {{"schema": "{PLUGIN_SCHEMA}", "plugin_id": "test-good", "version": "0.1.0",
           "hooks": ["otp.injected"], "filters": ["send.body"]}}
SEEN = []
def on_hook(event, payload):
    SEEN.append((event, payload))
def on_filter(name, value, context):
    return str(value).upper()
'''

BAD_HOOK = f'''
PLUGIN = {{"schema": "{PLUGIN_SCHEMA}", "plugin_id": "test-bad-hook", "version": "0.1.0",
           "hooks": ["otp.injected"], "filters": []}}
def on_hook(event, payload):
    raise RuntimeError("boom")
'''

BAD_FILTER = f'''
PLUGIN = {{"schema": "{PLUGIN_SCHEMA}", "plugin_id": "test-bad-filter", "version": "0.1.0",
           "hooks": [], "filters": ["send.body"]}}
def on_filter(name, value, context):
    raise ValueError("no transform")
'''

BAD_MANIFEST = "VALUE = 1\n"


def main() -> int:
    audits: list[tuple] = []

    def audit(action, status, **kw):
        audits.append((action, status, kw.get("failure_class"), kw.get("target_handle")))

    with tempfile.TemporaryDirectory() as raw:
        root = Path(raw)
        (root / "good.py").write_text(GOOD, encoding="utf-8")
        (root / "bad_hook.py").write_text(BAD_HOOK, encoding="utf-8")
        (root / "bad_filter.py").write_text(BAD_FILTER, encoding="utf-8")
        (root / "bad_manifest.py").write_text(BAD_MANIFEST, encoding="utf-8")

        plugins = load_plugins(root, audit=audit)
        ids = [p["plugin_id"] for p in plugins]
        assert ids == ["test-bad-filter", "test-bad-hook", "test-good"], ids
        assert any(a[0] == "plugin.load" and a[3] == "bad_manifest.py" for a in audits), audits

        dispatch_hook(plugins, "otp.injected", {"provider": "test"}, audit=audit)
        good = next(p for p in plugins if p["plugin_id"] == "test-good")["module"]
        assert good.SEEN == [("otp.injected", {"provider": "test"})], good.SEEN

        value = apply_filter(plugins, "send.body", "hello", {}, audit=audit)
        assert value == "HELLO", value
        assert any(a[0] == "plugin.filter" and a[3] == "test-bad-filter" for a in audits), audits

        dispatch_hook(plugins, "checkpoint.sealed", {}, audit=audit)
        assert good.SEEN[-1] == ("otp.injected", {"provider": "test"}), "unsubscribed hook fired"

    print("PLUGIN HOST CONTRACT TESTS: OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
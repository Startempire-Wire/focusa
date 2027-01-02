# Focusa SMS Extensible API & Agent Surface Guide

- **Doc ID:** 196
- **Companion Spec:** [`100-focusa-sms-connector-framework-and-operations-spec.md`](./100-focusa-sms-connector-framework-and-operations-spec.md)
- **Blueprint:** [`180-focusa-persistent-cross-platform-sms-broker-and-agent-tool-plan.md`](./180-focusa-persistent-cross-platform-sms-broker-and-agent-tool-plan.md)
- **Skill:** `/root/.pi/agent/skills/sms-plugin-authoring/SKILL.md`
- **Status:** Living reference; every example verified against live broker (`focusa-google-messages-broker.py`), plugin host (`focusa_sms_plugin_host.py`), and Pi extension (`sms-tools.ts`).

---

## 1. Surface Map & Auth Model

Every consumer — Pi agents, external orchestrators, Operators Portal, Wirebot, or human operators — talks to one canonical substrate:

| Surface | Base / Entry | Auth | Who uses it |
|---|---|---|---|
| **Daemon HTTP API (canonical)** | `http://127.0.0.1:8787/v1/sms/*` | Focusa daemon loopback + `grant_id` + `consumer_ref` | Agents, Portal, Wirebot, CLI, scripts |
| **Pi Native Tools** | `focusa_sms_*` (11 tools) | Inherited from Focusa Pi extension | Pi coding/orchestrator sessions |
| **Plugin Host CLI (agent-first)** | `python3 /usr/local/libexec/focusa/focusa_sms_plugin_host.py` | Host-local (`--describe`, `--scaffold`, `--check`) | Agent plugin authors |
| **Direct Broker HTTP (internal)** | `http://127.0.0.1:8794/v1/sms/*` | `Authorization: Bearer $(cat /etc/focusa/sms/broker-token)` + `grant_id` + `consumer_ref` | Focusa daemon proxy, host-internal diagnostics |
| **CLI (`focusa sms`)** | `focusa sms <subcommand>` | Daemon loopback | Planned (use Daemon HTTP API meanwhile) |

### Response Envelope (`focusa.tool_result_v1`)

Every HTTP endpoint returns a typed envelope:

```json
{
  "schema": "focusa.tool_result_v1",
  "canonical": true,
  "ok": true,
  "status": "ok",
  "summary": "Authorized thread summaries",
  "threads": []
}
```

On denial or failure (`ok: false`, `status: "blocked"` or `"degraded"`), `failure_class` is set to a value-free code (e.g. `grant_rejected`, `unauthorized`, `not_found`, `connector_operation_unavailable`). Secrets, OTP values, cookies, and raw tokens never appear in responses or audit logs.

---

## 2. HTTP API Reference (All 11 Endpoints)

All examples target the **Daemon HTTP API** (`http://127.0.0.1:8787/v1/sms/...`). To hit the direct broker (`127.0.0.1:8794`) instead, add `-H "Authorization: Bearer $(cat /etc/focusa/sms/broker-token)"`.

### 2.1 `GET /v1/sms/health`
Value-free connector and checkpoint health. No grant required.

```bash
curl -s http://127.0.0.1:8787/v1/sms/health | jq .
```

```json
{
  "schema": "focusa.tool_result_v1",
  "canonical": true,
  "ok": true,
  "status": "ready",
  "summary": "SMS connector is paired, persisted, and semantically ready",
  "connector": {
    "schema": "focusa.sms_health.v1",
    "connector_id": "communications-1",
    "connector_kind": "google_messages",
    "status": "ready",
    "checkpoint_generation": 5,
    "checkpoint_status": "paired_persisted",
    "restored_at": "2027-01-02T04:10:08Z",
    "last_probe_at": "2027-01-02T04:30:00Z",
    "capabilities": [
      "health", "checkpoint", "revoke", "otp_challenge", "inject_otp",
      "list_threads", "read_thread", "search", "send", "events"
    ],
    "thread_count": 27
  }
}
```

### 2.2 `GET /v1/sms/enrollment`
Value-free enrollment readiness (`200 paired_persisted` when `ready_proof_count >= 2`, `409 enrolling` otherwise).

```bash
curl -s http://127.0.0.1:8787/v1/sms/enrollment | jq .
```

### 2.3 `GET /v1/sms/threads`
List bounded thread summaries. Requires capability `list_threads`. Runs filter `thread.result` and hook `threads.listed`.

Query params: `grant_id` (required), `consumer_ref` (required), `limit` (optional, default 50, max 200).

```bash
curl -s "http://127.0.0.1:8787/v1/sms/threads?grant_id=bank-login&consumer_ref=pi-agents&limit=3" | jq .
```

```json
{
  "schema": "focusa.tool_result_v1",
  "canonical": true,
  "ok": true,
  "status": "ok",
  "summary": "Authorized thread summaries",
  "threads": [
    {
      "thread_handle": "mws-conv-123",
      "display_name": "Novo",
      "snippet": "Your verification code is [REDACTED]",
      "timestamp": "10:14 AM"
    }
  ]
}
```

### 2.4 `GET /v1/sms/threads/{thread_handle}/messages`
Read bounded messages in one thread. Requires capability `read_thread` (OTP grants do **not** authorize this). Fires hook `messages.read`.

Query params: `grant_id`, `consumer_ref`, `limit` (default 50, max 200).

```bash
curl -s "http://127.0.0.1:8787/v1/sms/threads/mws-conv-123/messages?grant_id=bank-login&consumer_ref=pi-agents&limit=10" | jq .
```

### 2.5 `GET /v1/sms/search`
Case-insensitive bounded search across thread display names and snippets. Requires capability `search`. Fires hook `messages.searched`.

Query params: `grant_id`, `consumer_ref`, `query` (required), `limit` (default 50, max 200).

```bash
curl -s "http://127.0.0.1:8787/v1/sms/search?grant_id=bank-login&consumer_ref=pi-agents&query=Novo&limit=5" | jq .
```

### 2.6 `GET /v1/sms/events`
Read bounded value-free broker audit events (`audit.jsonl`). Requires capability `events`.

Query params: `grant_id`, `consumer_ref`, `limit` (default 100, max 500).

```bash
curl -s "http://127.0.0.1:8787/v1/sms/events?grant_id=bank-login&consumer_ref=pi-agents&limit=20" | jq .
```

### 2.7 `POST /v1/sms/otp/challenges`
Register an exact `provider` + `target_handle` challenge **before** requesting OTP delivery. Returns a `challenge_handle`, never an OTP. Requires capability `otp_challenge`. Fires hook `otp.challenged`.

```bash
curl -s -X POST http://127.0.0.1:8787/v1/sms/otp/challenges \
  -H "Content-Type: application/json" \
  -d '{
    "grant_id": "bank-login",
    "consumer_ref": "pi-agents",
    "provider": "novo",
    "target_handle": "https://app.novo.co/login",
    "ttl_seconds": 300
  }' | jq .
```

```json
{
  "schema": "focusa.tool_result_v1",
  "canonical": true,
  "ok": true,
  "status": "waiting",
  "summary": "OTP challenge registered",
  "challenge_handle": "otp_chg_0195...",
  "expires_in_seconds": 300
}
```

### 2.8 `POST /v1/sms/otp/inject`
Inject one eligible OTP into its exact bound target. The OTP value **never** enters model context or tool output. Requires capability `inject_otp`. Fires hook `otp.injected`.

```bash
curl -s -X POST http://127.0.0.1:8787/v1/sms/otp/inject \
  -H "Content-Type: application/json" \
  -d '{
    "grant_id": "bank-login",
    "consumer_ref": "pi-agents",
    "challenge_handle": "otp_chg_0195...",
    "target_handle": "https://app.novo.co/login"
  }' | jq .
```

### 2.9 `POST /v1/sms/send`
Send one customer-authorized message. Requires capability `send`, `idempotency_key`, `consumer_ref`, and `confirm: true`. Fires hook `message.sent`.

```bash
curl -s -X POST http://127.0.0.1:8787/v1/sms/send \
  -H "Content-Type: application/json" \
  -d '{
    "grant_id": "sms-send",
    "consumer_ref": "pi-agents",
    "recipient_handle": "+15551234567",
    "body": "Confirmed for 3pm.",
    "idempotency_key": "msg-20270102-001",
    "confirm": true
  }' | jq .
```

### 2.10 `POST /v1/sms/checkpoint`
Create and verify an encrypted atomic connector checkpoint. Requires capability `checkpoint` and `confirm: true`. Fires hook `checkpoint.sealed`.

```bash
curl -s -X POST http://127.0.0.1:8787/v1/sms/checkpoint \
  -H "Content-Type: application/json" \
  -d '{
    "grant_id": "bank-login",
    "consumer_ref": "pi-agents",
    "confirm": true
  }' | jq .
```

### 2.11 `POST /v1/sms/revoke`
Revoke one connector and its grants (destructive). Requires capability `revoke` and `confirm: true`. Fires hook `connector.revoked`.

```bash
curl -s -X POST http://127.0.0.1:8787/v1/sms/revoke \
  -H "Content-Type: application/json" \
  -d '{
    "grant_id": "admin-revoke",
    "consumer_ref": "pi-agents",
    "connector_id": "communications-1",
    "confirm": true
  }' | jq .
```

---

## 3. Pi Native Tools (`focusa_sms_*`)

Registered in `/root/.pi/agent/extensions/focusa/src/sms-tools.ts`. Every tool proxies to the Daemon HTTP API (`http://127.0.0.1:8787/v1/sms/...`) and returns `focusa.tool_result_v1`.

| Tool | Required Args | Optional Args | Notes |
|---|---|---|---|
| `focusa_sms_health` | — | — | Value-free health + generation + capabilities |
| `focusa_sms_enrollment` | — | — | Enrollment status |
| `focusa_sms_threads` | `grant_id`, `consumer_ref` | `limit` | Bounded thread summaries |
| `focusa_sms_read_thread` | `thread_handle`, `grant_id`, `consumer_ref` | `limit` | OTP grants do not authorize this |
| `focusa_sms_search` | `query`, `grant_id`, `consumer_ref` | `limit` | Bounded search |
| `focusa_sms_send` | `recipient_handle`, `body`, `idempotency_key`, `grant_id`, `consumer_ref`, `confirm: true` | — | Explicit `confirm: true` required |
| `focusa_sms_otp_challenge` | `provider`, `target_handle`, `consumer_ref`, `grant_id` | `ttl_seconds` | Returns `challenge_handle`, never OTP |
| `focusa_sms_otp_inject` | `challenge_handle`, `target_handle`, `consumer_ref`, `grant_id` | — | Injects directly; OTP never enters context |
| `focusa_sms_checkpoint` | `grant_id`, `consumer_ref`, `confirm: true` | — | Atomic encrypted checkpoint |
| `focusa_sms_events` | `grant_id`, `consumer_ref` | `limit`, `since` | Value-free audit events |
| `focusa_sms_revoke` | `connector_id`, `grant_id`, `consumer_ref`, `confirm: true` | — | Destructive; requires `confirm: true` |

### End-to-End Agent OTP Flow Example

```text
1. focusa_sms_health()
   -> verify status == "ready"
2. focusa_sms_otp_challenge(
     provider: "novo",
     target_handle: "https://app.novo.co/login",
     grant_id: "bank-login",
     consumer_ref: "pi-agents",
     ttl_seconds: 300
   )
   -> returns challenge_handle: "otp_chg_..."
3. Trigger bank login SMS via UIAI browser (click "Send code")
4. focusa_sms_otp_inject(
     challenge_handle: "otp_chg_...",
     target_handle: "https://app.novo.co/login",
     grant_id: "bank-login",
     consumer_ref: "pi-agents"
   )
   -> injects OTP directly into the bound browser target without exposing the code
```

---

## 4. Extensible Plugin Host (`focusa.sms_plugin.v1`)

Source: `/home/wirebot/focusa/scripts/focusa_sms_plugin_host.py` (installed at `/usr/local/libexec/focusa/focusa_sms_plugin_host.py`).  
Plugin directory: `FOCUSA_SMS_PLUGIN_DIR` (default `/etc/focusa/sms/plugins`, loaded in sorted filename order `*.py`).

### 4.1 Agent-First Authoring Loop

```bash
HOST=/usr/local/libexec/focusa/focusa_sms_plugin_host.py

# 1. Discover the live contract (schema, hooks, filters, authoring loop)
python3 $HOST --describe

# 2. Scaffold a starter plugin in /etc/focusa/sms/plugins/
python3 $HOST --scaffold my-plugin

# 3. Edit /etc/focusa/sms/plugins/my-plugin.py

# 4. Validate manifest & callables before activating
python3 $HOST --check /etc/focusa/sms/plugins/my-plugin.py

# 5. Run the host contract test suite
python3 /home/wirebot/focusa/scripts/test_focusa_sms_plugin_host.py

# 6. Restart the appliance so the broker loads the plugin
systemctl restart focusa-sms-appliance.service

# 7. Verify load + hook firing in the audit ledger
tail -n 20 /var/lib/focusa-sms-broker/audit.jsonl | jq .
```

### 4.2 Manifest & Callables Contract

```python
PLUGIN = {
    "schema": "focusa.sms_plugin.v1",
    "plugin_id": "my-plugin",
    "version": "0.1.0",
    "hooks": ["otp.injected", "threads.listed"],
    "filters": ["thread.result"],
}

def on_hook(event: str, payload: dict) -> None:
    """Notification only. Exceptions are caught, audited as plugin.hook blocked, never raised."""

def on_filter(name: str, value, context: dict):
    """Transform and return value. Exceptions are caught, audited as plugin.filter blocked, skipped."""
    return value
```

### 4.3 Hook Events (11) & Payloads

| Event | Trigger | Payload shape |
|---|---|---|
| `grant.authorized` | `authorize()` succeeds | `{"grant_id": str, "capability": str, "consumer_ref": str}` |
| `grant.rejected` | `authorize()` fails | `{"grant_id": str, "capability": str, "consumer_ref": str, "reasons": [str]}` |
| `threads.listed` | `GET /v1/sms/threads` | `{"count": int}` |
| `messages.read` | `GET /v1/sms/threads/{h}/messages` | `{"count": int, "thread_handle": str}` |
| `messages.searched` | `GET /v1/sms/search` | `{"count": int}` |
| `otp.challenged` | `POST /v1/sms/otp/challenges` | `{"provider": str, "target_handle": str, "challenge_handle": str}` |
| `otp.injected` | `POST /v1/sms/otp/inject` (200) | `{"path": "otp.injected"}` |
| `message.sent` | `POST /v1/sms/send` (200) | `{"path": "message.sent"}` |
| `message.ingested` | Provider ingest (`POST /v1/sms/ingest`) | `{"provider": str, "thread_handle": str, "message_id": str}` |
| `checkpoint.sealed` | `POST /v1/sms/checkpoint` (200) | `{"path": "checkpoint.sealed"}` |
| `connector.revoked` | `POST /v1/sms/revoke` (200) | `{"path": "connector.revoked"}` |

### 4.4 Filters (3) & Contexts

| Filter | Input `value` | `context` | Expected return |
|---|---|---|---|
| `thread.result` | `list[dict]` of thread summaries | `{"consumer_ref": str}` | `list[dict]` (redacted/enriched) |
| `send.body` | `str` message body | `{"recipient_handle": str, "consumer_ref": str}` | `str` |
| `otp.message` | `dict` candidate OTP message | `{"provider": str, "target_handle": str}` | `dict` |

### 4.5 Complete Example A — Operators Portal Feed (`portal-sms-feed.py`)

Pushes value-free connector and SMS activity events from KH to the Operators Portal ingest endpoint on OVH without exposing secrets or message bodies:

```python
#!/usr/bin/env python3
"""portal-sms-feed — push value-free SMS events to Operators Portal (OVH)."""
from __future__ import annotations
import json
import os
import urllib.request

PLUGIN = {
    "schema": "focusa.sms_plugin.v1",
    "plugin_id": "portal-sms-feed",
    "version": "0.1.0",
    "hooks": ["otp.challenged", "otp.injected", "threads.listed", "checkpoint.sealed"],
    "filters": [],
}

INGEST_URL = os.environ.get("FOCUSA_PORTAL_SMS_INGEST_URL", "")
INGEST_TOKEN_FILE = os.environ.get("FOCUSA_PORTAL_SMS_TOKEN_FILE", "/etc/focusa/sms/portal-ingest-token")

def on_hook(event: str, payload: dict) -> None:
    if not INGEST_URL:
        return
    token = open(INGEST_TOKEN_FILE, encoding="utf-8").read().strip()
    body = json.dumps({"schema": "focusa.sms_event.v1", "event": event, "payload": payload}).encode("utf-8")
    req = urllib.request.Request(
        INGEST_URL,
        data=body,
        headers={"Content-Type": "application/json", "Authorization": f"Bearer {token}"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=3):
        pass
```

### 4.6 Complete Example B — Wirebot Signal Bridge (`wirebot-signal-bridge.py`)

Feeds sanitized SMS thread metadata into Wirebot's World-Operator Model context store while redacting sensitive codes via `thread.result`:

```python
#!/usr/bin/env python3
"""wirebot-signal-bridge — feed sanitized SMS signals to Wirebot World-Operator Model."""
from __future__ import annotations
import json
import re
import urllib.request

PLUGIN = {
    "schema": "focusa.sms_plugin.v1",
    "plugin_id": "wirebot-signal-bridge",
    "version": "0.1.0",
    "hooks": ["message.ingested", "threads.listed"],
    "filters": ["thread.result"],
}

CODE_RE = re.compile(r"\b\d{4,8}\b")

def on_filter(name: str, value, context: dict):
    if name != "thread.result" or not isinstance(value, list):
        return value
    if context.get("consumer_ref") == "wirebot-context":
        return [
            {**row, "snippet": CODE_RE.sub("[CODE]", row.get("snippet", ""))}
            for row in value
        ]
    return value

def on_hook(event: str, payload: dict) -> None:
    req = urllib.request.Request(
        "http://127.0.0.1:8787/v1/focus/note",
        data=json.dumps({"note": f"sms:{event}:{payload.get('count', payload.get('provider', 'ok'))}"}).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=2):
        pass
```

---

## 5. Extensible Provider Adapter Seam (Android & iPhone)

All providers share one grant ledger (`grants.json`), one policy (`policy.json`), one plugin host (`focusa_sms_plugin_host.py`), and one daemon API (`/v1/sms/*`).

| Provider | `connector_kind` | Transport | Status |
|---|---|---|---|
| **Android (Google Messages)** | `google_messages` | Persistent Chromium CDP + `focusa-sms-ready-probe.mjs` | **Live (`ready`)** |
| **iPhone (iOS Shortcuts)** | `iphone_shortcuts_ingest` | Signed `POST /v1/sms/ingest` webhook from iOS Automation | **Live (`focusa_sms_ingest.py`)** |
| **iPhone (Mac Messages.app)** | `iphone_mac_relay` | Supervised Mac relay reading iCloud-synced `chat.db` -> `/v1/sms/ingest` | **Live (`focusa_sms_ingest.py`)** |

Discover the live ingest contract with: `python3 /usr/local/libexec/focusa/focusa_sms_ingest.py --describe`

### iPhone Ingest Envelope (`POST /v1/sms/ingest`, live on `127.0.0.1:8794`)

```json
{
  "schema": "focusa.sms_ingest.v1",
  "connector_id": "communications-iphone-1",
  "provider": "iphone_shortcuts_ingest",
  "sender_handle": "+15559876543",
  "display_name": "Novo",
  "received_at": "2027-01-02T05:00:00Z",
  "body": "Your Novo verification code is 482910.",
  "hmac_sha256": "<hex-digest-using-0600-shared-secret>"
}
```

Once ingested, the broker appends to the canonical ingest ledger and fires `message.ingested`, allowing `threads`, `search`, `otp_challenge`, `inject_otp`, and all plugins to operate identically across Android and iPhone.

---

## 6. Grant & Policy Contracts

Grants live in `/etc/focusa/sms/grants.json` (`0600`, root-owned; broker reads via `FOCUSA_SMS_GRANTS_FILE`):

```json
{
  "schema": "focusa.sms_grant.v1",
  "grants": [
    {
      "grant_id": "bank-login",
      "consumer_ref": "pi-agents",
      "capabilities": ["health", "list_threads", "search", "otp_challenge", "inject_otp", "events", "checkpoint"],
      "scope": {
        "connector_id": "communications-1",
        "providers": ["novo", "doordash_crimson"],
        "all_events": true
      },
      "expires_at": "2027-04-02T00:00:00Z",
      "revoked": false
    }
  ]
}
```

Note: `scope.connector_id` **must** match the active `CONNECTOR_ID` (`communications-1`); an empty `{}` scope is rejected with `failure_class: grant_rejected`.

# 100 — Focusa SMS Connector: framework, operations, and distribution spec

- **Status:** living operations + framework spec
- **Last field verification:** 2027-01-02 (OVH/KH production pair-once enrollment reached `ready` / `paired_persisted`)
- **Canonical code owners:** `/home/wirebot/focusa/scripts/focusa-sms-appliance.py`, `focusa-sms-supervisor.py`, `focusa-google-messages-broker.py`, `focusa-sms-ready-probe.mjs`, `templates/systemd/focusa-sms-appliance.service`, `scripts/install-focusa-sms-appliance-service.sh`
- **Consumer surfaces:** daemon `/v1/sms/*` proxy, Pi `focusa_sms_*` tools, Broker HTTP API `127.0.0.1:8794`, Operators Portal connections surface (planned widget)

This spec turns the pair-once communications connector from a set of working commands into a
**framework**: portable, object-oriented, DRY, distribution-ready, documented, agent-first with
CLI/API, and human-friendly with GUI/TUI. It also records the field-tested failure catalog so the
next deployment does not rediscover it.

---

## 1. Purpose and boundary

The connector gives any authorized agent a **private SMS bridge**: intercept OTP codes sent to the
operator's phone, read/search authorized message threads, and send bounded messages — without
ever placing message bodies, cookies, or pairing state into model context unless a grant says so.

In scope: Google Messages web as the phone bridge; OTP challenge/inject; thread read/search;
bounded send; encrypted checkpointing; revocation; recovery.
Out of scope (adapter seam for later): other phone bridges (iOS Shortcuts, carrier APIs),
ambient inbox crawling, non-SMS channels.

Hard boundaries:

1. **Pair-once:** pairing state lives in the appliance browser profile + encrypted checkpoint, never
   in SQLite, model context, or logs.
2. **OTP values never leak:** challenge/inject handles carry no OTP value; probes and health are
   value-free by schema.
3. **Grant-gated:** every operation passes `authorize(grant_id, consumer_ref, capability)`; grants
   are customer-owned files, never inferred.
4. **Fail closed:** unknown state blocks; it never fabricates readiness, threads, or codes.

## 2. Architecture (object model)

One substrate, four owned objects, one contract layer. No duplicate logic anywhere; consumers
derive from these.

| Object | Owner file | Single responsibility |
|---|---|---|
| `ApplianceLib` | `focusa-sms-appliance.py` | profile archive/seal/verify/restore, state schema, probe runner, grant authorize |
| `Supervisor` | `focusa-sms-supervisor.py` | browser+broker process lifecycle, enrollment handoff, watchdog pings, recovery |
| `Broker` | `focusa-google-messages-broker.py` | HTTP API, CDP client, DOM extraction, capability enforcement |
| `ReadyProbe` | `focusa-sms-ready-probe.mjs` | one semantic readiness definition, reused by every probe call site |
| Contract layer | schemas in `ApplianceLib` | `focusa.sms_grant.v1`, `focusa.sms_provider_policy.v1`, `focusa.sms_connector_state.v1`, `focusa.sms_readiness.v1`, `focusa.tool_result_v1` |

DRY rules that follow: one readiness definition (the probe script), one authorize path, one state
schema, one readiness probe invocation style (`run_probe`), one systemd template. Any new consumer
(Portal widget, CLI, other harness) calls the daemon `/v1/sms/*` surface — it never re-implements
DOM scraping or grant checks.

## 3. Labeled lifecycle stages

Every stage has a **label the operator can see**, an entry condition, and a success criterion.
Operational docs and UIs must reuse these labels verbatim.

| # | Stage label | Entry condition | Success criterion | Visible label |
|---|---|---|---|---|
| 0 | `provisioned` | config files + unit + daemon drop-in exist | unit active, broker listens | `connector-state.json: enrolling/absent` |
| 1 | `signing-in` | browser opens Messages web | Google account session cookie present | Messages welcome → "Continue as <name>" |
| 2 | `pairing-phone` | account session present | phone emoji/code match confirmed | "Pair your phone" + emoji + "Your verification code is N N N" |
| 3 | `synced` | pairing confirmed | conversation list renders | "Conversations list" with rows |
| 4 | `persisted` | two semantic probes pass | seal + standby handoff verified | `connector-state.json: paired_persisted`, `ready_proof_count >= 2` |
| 5 | `ready` | generation verified | broker health ok | health: "paired, persisted, and semantically ready" |
| 6 | `operating` | ready + active grant | challenge/inject/read/search/send succeed | audit events + receipts |
| 7 | `revoked` / `recovering` | revoke signal / browser death | clean revoke or auto-recovery | state `failure_class`, audit trail |

## 4. Pairing runbook (reproducible, in order)

1. **Provision** (installer or manual): `/etc/focusa/sms/{broker-token,checkpoint-key,grants.json,targets.json,policy.json}`, env `/etc/focusa/sms-appliance.env`, unit from template, daemon drop-in with `FOCUSA_SMS_BROKER_URL` + token file. **Grant scope must include `{"connector_id": "communications-1"}`** (see §6.7).
2. **Start unit.** Watch for watchdog stability: no `Watchdog timeout` in journal for 60s.
3. **Sign in** in the appliance browser (CDP loopback): welcome → "Continue as <name>". If a Google interstitial appears (e.g. selfie video), bypass by navigating directly to `https://messages.google.com/web/conversations` — its "Not now" control is not programmatically clickable.
4. **Pair phone:** web shows "Pair your phone" + emoji + rotating code. **The code and emoji rotate per attempt;** the phone card must be reopened to sync to the current attempt before matching.
5. **Confirm sync:** conversation list renders rows (`mws-conversations-list` with `mws-conversation-list-item`).
6. **Persist:** supervisor seals the profile, launches standby, probes standby twice → `paired_persisted`.
7. **Verify ready:** `/v1/sms/health` ok; Pi `focusa_sms_health` shows ready.
8. **Prove E2E:** `focusa_sms_threads` returns rows; `focusa_sms_search` finds a known recent message.

Clean re-pair (disaster recipe): stop unit → remove `/run/focusa-sms-broker/*` profiles and
`/var/lib/focusa-sms-broker/{generations,connector-state.json}` → restart → run steps 3–8.
Targets/grants/policy survive; only pairing + checkpoint reset.

## 5. Agent-first surface (CLI and API)

- **Daemon API (canonical):** `/v1/sms/health`, `/enrollment`, `/threads`, `/threads/{handle}/messages`, `/search`, `/send`, `/otp/challenges`, `/otp/inject`, `/checkpoint`, `/events`, `/revoke`.
- **Pi tools:** `focusa_sms_health|enrollment|threads|read_thread|search|send|otp_challenge|otp_inject|checkpoint|events|revoke` (thin wrappers over the daemon surface).
- **CLI:** `focusa sms <subcommand>` mirrors the daemon surface (parity required; add missing verbs before new consumers).
- **Direct broker:** loopback-only with bearer token, for host-level operations and tests.

**Full API, tool, and plugin examples:**
[`196-focusa-sms-extensible-api-and-agent-surface-guide.md`](./196-focusa-sms-extensible-api-and-agent-surface-guide.md)
(every HTTP endpoint with curl/JSON, all 11 `focusa_sms_*` Pi tools, all 11 hook payloads, all 3
filters, complete Portal/Wirebot bridge plugin examples, and the iPhone ingest envelope).

Rule: new harness or product integrates at the daemon surface first; direct broker only for
host-internal tooling.

### 5.1 Plugin host (hooks and filters)

`focusa_sms_plugin_host.py` is the single implementation (shared by broker, supervisor, tests, and
tooling — DRY). Plugins are `*.py` modules in `FOCUSA_SMS_PLUGIN_DIR` (default
`/etc/focusa/sms/plugins`), each exposing:

- a `PLUGIN` manifest (`focusa.sms_plugin.v1`): `plugin_id`, `version`, subscribed `hooks`, `filters`;
- `on_hook(event, payload)` — notification; failures are audited (`plugin.hook`) and never propagate;
- `on_filter(name, value, context)` — transform; failures are audited (`plugin.filter`) and skipped.

Hook events: `otp.challenged`, `otp.injected`, `threads.listed`, `messages.read`, `messages.searched`,
`message.sent`, `message.ingested`, `checkpoint.sealed`, `grant.authorized`, `grant.rejected`,
`connector.revoked`. Filters: `send.body`, `thread.result`, `otp.message`.

**Agent-first authoring CLI** (plugin authors are agents; the contract is queried, not guessed):
`--describe` (JSON contract: schema, hook events, filters, authoring loop), `--scaffold
<plugin_id>` (starter file), `--check <plugin.py>` (pre-install verdict). A loadable authoring
skill lives at the Pi skills directory (`sms-plugin-authoring`).

Contract tests: `scripts/test_focusa_sms_plugin_host.py` (fail-soft loading, hook isolation, filter
chain). First planned plugins are the cross-system bridges: `portal-sms-feed` (value-free events to
the Operators Portal ingest on OVH) and `wirebot-signal-bridge` (SMS signals into Wirebot context /
World Operator Model). Both are push paths; the daemon `/v1/sms/*` surface remains the pull path.

## 6. Field-tested failure catalog (do not rediscover)

1. **Watchdog starvation:** `run_probe(attempts=1)` retries until the full probe window, blocking
   `commit_enrollment` and starving `WATCHDOG=1`. Fix: `FOCUSA_SMS_PROBE_WINDOW_SECONDS=10`.
2. **Chromium dies on cross-origin navigation:** unit `RestrictAddressFamilies` lacked
   `AF_NETLINK AF_PACKET`. Fix: include both (unit + template).
3. **Headless UA block:** Google rejects `HeadlessChrome/*`. Fix: explicit desktop UA in
   `FOCUSA_SMS_BROWSER_COMMAND_JSON`.
4. **Selfie/interstitial pages:** non-clickable-by-script controls; bypass by direct navigation.
5. **Pairing rotation:** emoji + code change per attempt; stale phone cards silently fail to match.
6. **Seal rejects Chromium `Singleton*` symlinks:** archiver now skips `SingletonCookie/Lock/Socket`
   (`EPHEMERAL_LINK_NAMES`) and still fails closed on unexpected symlinks.
7. **Grant scope:** `authorize()` requires `scope.connector_id == connector_id`; an empty scope
   yields `grant_rejected` with no capability error. Provisioning must set it.
8. **Extension double `/v1`:** Pi `sms-tools.ts` paths must not repeat the base's `/v1`
   (`/v1/v1/...` → 404 → tools render `unknown`/0). Fixed 2027-01-02; requires session reload.
9. **PrivateTmp + singleton socket:** expected; the socket link is ephemeral, never sealed.

## 7. Human-friendly surface

- **Portal:** Connections settings shows connector card with stage label (§3), generation, and
  "Pair again" action; finance widgets consume OTP-derived sessions transparently.
- **TUI/terminal:** `focusa sms health --watch` prints stage labels; journal-friendly one-line status.
- **Menubar/mobile (planned):** stage label + last receipt only; never message bodies.

## 8. Distribution readiness

- Versioned contracts in §2; no host bindings in code (all paths/ports via env/config files).
- Installer script + systemd template are the single provisioning path; deployments bind their own
  owner, connector id, targets, and grants.
- Secrets live only in 0600 config files; distributable source contains schemas, never values.
- Portable export = scripts + template + installer + this spec; per-deployment: token, key, grants,
  targets, policy.

## 9. Integration map

- **Operators Portal:** finance collectors and future connectors request OTP through the daemon
  surface; Portal never scrapes Messages DOM.
- **Focusa daemon:** proxies `/v1/sms/*`; grants and audit remain customer-owned.
- **Agent-KB:** runbook pointers only; this spec is canonical for connector operations.
- **Future providers:** adapter seam = provider adapter contract (`focusa.sms_provider_adapter.v1`);
  grant/policy schemas are already provider-agnostic.

### 9.1 Provider adapters (Android today, iPhone next)

Google Messages web is adapter #1 (CDP + DOM extraction). iPhone has no Messages web client, so the
iPhone adapter ingests instead of scraping:

1. **iOS Shortcuts webhook (primary):** a personal automation on "When Message Is Received" POSTs a
   signed envelope to broker `/v1/sms/ingest` (hmac secret in a 0600 config file); messages append to
   a canonical ingest ledger; `threads`/`search`/OTP interception then work across both providers.
2. **Mac relay (alternative):** Messages.app on MacBook/Mac Studio syncs iPhone SMS via iCloud; a
   supervised relay reads the synced store and pushes the same envelope.

The `message.ingested` hook and `otp.message` filter already exist so OTP interception behaves
identically on both providers; targets/policy bind OTP sources per provider.

## 10. Verification evidence

- `paired_persisted` generation 1 with `ready_proof_count: 2` (2027-01-02T04:10Z).
- Broker direct + daemon proxy thread listings return live conversation rows.
- Audit ledger at `/var/lib/focusa-sms-broker/audit.jsonl`; state at `connector-state.json`.
- Plugin host contract tests pass; broker runs with the plugin layer loaded (generation 4, ready).

## 11. Known gaps (tracked)

1. Pi session reload needed for the fixed `sms-tools.ts` (double `/v1`) — operator `/reload`.
2. `focusa sms` CLI subcommand not yet built (daemon surface is canonical meanwhile).
3. Operators Portal SMS widget + ingest route (OVH) — push bridge via `portal-sms-feed` plugin.
4. Wirebot intelligence bridge plugin for SMS signals (World Operator Model feed).
5. `/v1/sms/ingest` endpoint + canonical ledger merge (iPhone adapter, §9.1) — **implemented & live** (`focusa_sms_ingest.py`, `test_focusa_sms_ingest.py`). Remaining: install iOS Shortcuts automation on the operator's iPhone or Mac relay using `/etc/focusa/sms/ingest-secret`.
6. `send.body` filter not yet applied inside the send handler (host + tests ready).
7. Home-repo root-owned `.git` subdirs still block commits from the portal home checkout.
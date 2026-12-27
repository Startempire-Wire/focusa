# focusa upgrade command

Status: exact-release, rollback-safe stable upgrade path implemented.

## Why

Evaluator gap: stale daemon versions confused Cursor/evaluator runs. Operators need one command that shows current vs latest version and upgrades through the same self-healing installer path.

## Commands

```bash
focusa upgrade --dry-run
focusa upgrade --dry-run --channel preview
focusa upgrade --dry-run --check-github
focusa upgrade --channel stable
bash focusa-installer-<exact-nightly-tag>.sh --channel=nightly --release-tag=<exact-nightly-tag> --system-install
focusa --json upgrade --dry-run
```

## Behavior

- `focusa upgrade --dry-run` resolves and validates the same exact immutable release tag used by a real upgrade, then prints the plan without swapping binaries.
- Stable upgrades use an explicit valid `FOCUSA_RELEASE_TAG` when supplied; otherwise they resolve GitHub's published, non-prerelease Latest release through the canonical Releases API. Lookup or identity ambiguity fails closed.
- `--check-github` remains accepted for CLI compatibility; stable resolution is always authoritative and no longer depends on a local `gh` executable.
- Preview/nightly keep their channel-qualified compiled tag unless an exact valid `FOCUSA_RELEASE_TAG` is supplied.
- Real `focusa upgrade` binds the resolved tag into every delegated installer download; asset, Pi-extension, and agent-context surfaces cannot drift to another tag.
- Every upgrade downloads, verifies, and atomically installs the four canonical binaries: CLI, daemon, TUI, and session runner.
- When the running CLI comes from the authoritative `/usr/local/bin` surface, upgrade transactionally promotes all four links there, verifies all four exact versions, restarts an active system daemon against the promoted bytes, and restores/restarts the prior system installation on failure.
- An older system CLI that predates exact-tag upgrade support is bridged only through the verified shell bootstrap's explicit Linux-only `--system-install` flag. The shell passes the flag to the downloaded, checksum-verified Rust installer; it never copies or relinks product binaries itself.
- The installer path owns atomic stash and rollback, checksum verification, service rendering, authoritative-path promotion, and license-preserved behavior.
- Failure output includes `failure_class=upgrade_failed`, `recovery_hint`, and next tools: `focusa recover --dry-run`, `focusa doctor --scope host`, and `focusa install --dry-run`.

## Protecting lifetime access during activation (pending release)

The installer, activation flow and key redemption serialize local license replacement. For a verified permanent grant on this device, an older response from the same account, conflicting rights at the same sequence, or a dated replacement for the same product code is rejected. Retrying the identical signed grant is safe. Keep the existing license file if a retry fails; software repair alone does not migrate a dated license.

## Manual stable repair (source change, pending release)

The manual canonical `focusa upgrade` and consent-checked `update apply` paths can replace an existing stable installation with a signed, manifest-bound stable release without changing its license. The installed CLI and version marker must both exist. Automatic updates, fresh installs, compatibility canaries, rollback and nonstable channels keep their existing checks. This does not unlock paid use or change the behavior of already installed older executables. Once published, run `bash install-focusa.sh --repair` using the official bootstrap and Cosign for older personal installations. It verifies the checksum signature against the exact release workflow tag, then runs the downloaded CLI rather than the blocked installed CLI. The upgrade verifies that same tag’s production manifest, provenance, deployment proof and asset digests before replacement.

## Acceptance proof

- Implementation: `crates/focusa-cli/src/commands/upgrade.rs`
- CLI wiring: `crates/focusa-cli/src/main.rs`, `crates/focusa-cli/src/commands/mod.rs`
- Static guard: `tests/spec_upgrade_cmd_static_test.sh`
- Regression tests: exact Latest parsing, channel/tag validation, immutable release binding, system-surface detection, four-binary promotion, session-runner version reporting, and rollback restoration.

## Safety boundary

Upgrade does not implement a second install path. It is a thin, auditable command over the existing self-healing installer so atomicity, license authority, and rollback logic stay DRY.

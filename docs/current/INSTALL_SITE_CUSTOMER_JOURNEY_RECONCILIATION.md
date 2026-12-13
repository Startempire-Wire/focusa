# Focusa install-site and customer onboarding reconciliation

December 12, 2026 — review/implementation handoff, not a release receipt.

## Objective
Reconcile the human-facing and machine-facing install.focusa.dev surfaces with the current Focusa release, licensing, activation, recovery and website contracts. This is a brownfield integration: preserve working routes and customer rights. The install site is a registered branded presenter and bounded authority proxy, not a new installer, issuer, merchant, or runtime authority.

## Concrete source observations
Reviewed source reference 54364b679e5e56b1489ec6c7b768bcfd2202fb49. Re-read latest main and active PRs before modifying anything.
- The public https://focusa.dev/install/ page still advertises legacy focusa.dev/install.sh and install.ps1 URLs and an "under a minute" claim. Verify those aliases and preserve them if used; update instructions to the qualified canonical path, not an assumed redirect.
- [Current Unix](../../scripts/install-focusa.sh) and [PowerShell](../../scripts/install-focusa.ps1) bootstrap source forward Evaluation intent to the authority activation client under Specs 152/172 and do not locally issue evaluation. [Install purchase status](../INSTALL_PURCHASE_PUBLIC_STATUS.md) and [friendly onboarding](FOCUSA_FRIENDLY_ONBOARDING.md) contain older status language describing local issuance. A source change alone is not evidence the corresponding bootstrapper or release is deployed. Reconcile claims to observed runtime and signed release receipts.
- [Unix sync](../../scripts/sync-install-bootstrapper.sh), [Windows sync](../../scripts/sync-install-bootstrapper-windows.sh) and [parity guard](../../scripts/verify-bootstrapper-parity.sh) exist. The Unix parity guard and sync script name different document roots; Unix sync check verifies the nested installer but not the public alias it writes. Verify actual hosting/vhost root before changing either; consolidate read-only checks on the actual canonical owner/path and all public aliases. Do not run a blind sync.
- [Generated route manifest](../contracts/spec152e-installer-route-manifest.v1.json) has four convenience URLs and five transactional links. Engine and bundle assets are historically pinned deployed-only assets, unlike repository-owned Unix/Windows wrappers. Treat old digest pins as evidence of the original observation, not proof of current bytes.
- [Facade registry](../contracts/spec152e-facade-registry.v1.json) and [install route contract](../contracts/spec152e-install-facade-routes.v1.php) already define the branded install presenter with exact origins, scoped proxy actions and masked responses. [Prior source tests](../evidence/spec152e/focusa-vbcqu.20.13.27-acceptance.txt) are historical contract evidence, not live acceptance.
- Public web text retrieval of install.focusa.dev and its raw bootstrapper was unsuccessful in this review. This does not establish an outage. Obtain real HTTP responses and origin/host inventory through the approved server path.

## 1. Discover and preserve existing implementation
Read AGENTS.md, current release/installer policy, Specs 112, 150/150A, 152/152A–E, 172 and applicable supersession/interop records. Reconcile newer work, including current installer/lifecycle PRs and active agents, before editing. Locate actual install-site owning repo, deploy revision, WordPress templates, plugins, vhost/docroot, redirects, protected account and activation routes, merchant handoff and asset publication. Reuse existing source; recover any authorized deployed-only files into their correct owning repo with provenance, without importing credentials or customer data. Do not create a parallel registry or site.

Capture timestamped restricted before-state: configuration and source revision, route/action inventory, raw headers/body hashes for assets, desktop/mobile rendered screens, existing content/anchors, supported package metadata, protected database/media backup and tested rollback. Keep private deployment details, customer and order records, keys, tokens and credentials out of public Git and screenshots. Do not use customer data in tests.

## 2. Authoritative route and artifact matrix
Use the existing generated route manifest, facade registry, install route contract and source-owned generators. Extend only through their owners. Preserve stable convenience URLs and exact semantics.

| Existing source contract | Verify live and preserve |
|---|---|
| /focusa | Unix installer; canonical verified bytes, correct shell content type, not HTML/redirect to a marketing page |
| /powershell | PowerShell installer; canonical verified bytes and correct content type |
| /focusa.ps1 and /install.ps1 | Existing Windows sync aliases; verify equivalent bytes and compatibility |
| /bundle and /engine | Existing published convenience routes; reconcile qualified sources and entitlement behavior, not guessed package content |
| /installers/* exact assets | Resolve each manifest-listed file, hash, content type, signature/trust metadata |
| /activate, /activate/verify, /activate/offers, /activate/checkout, /activate/existing, /activate/poll, /activate/refresh | Existing activation contract; verify actual HTTP methods, state, scope, errors and recovery |
| /account and existing node-management routes | Preserve valid customer lookup, device management, recovery and access isolation |
| /activate/success, /activate/cancel, /activate/recovery and registered callbacks | Keep stable paths, safe exact origin and return handling; never treat a browser redirect as paid/entitled truth |
| /license, /buy, other existing aliases and email/install links | Resolve actual published targets and preserve or safely redirect only with tested parity |
| focusa.dev legacy install scripts and docs links | Audit cross-domain URLs, preserve working aliases and update current public instructions consistently |

Do not hand-edit generated manifests or immutable release assets. Verify actual origin and CDN response (GET, redirect chain, content type, cache headers, SHA-256) without executing downloaded code on production. Use source-owned generators and check-mode workflows. The exact qualified release, not a branch label or latest-looking version, is authoritative. Validate complete release artifact/signature/provenance matrix for supported operating systems and channels; do not invent unsupported platforms or bypass candidate/release gates. Reject HTML masquerading as an installer. Verify compatibility with existing installs, backups, rollback, no automatic downgrades or license/data loss.

## 3. Unified customer journey
The software evaluation and direct license purchase paths remain independent of the professional deployment service. Use current commercial offer/eligibility data from the canonical WPUIAI EDD authority. Maintain existing customers' lifetime rights and recovery paths. The limited lifetime allocation and its truthful availability projection belong to that authority; install and marketing presenters consume the same approved aggregate result, never infer inventory from key counts. Preserve existing offer identities, QR/direct checkout and callback linkage. A later offer may appear only after authority and owner approval. No locally calculated price, second checkout, locally issued grant, alternate issuer or automatic changes to existing license rights.

Prove the following actual journeys with approved isolated accounts and test fixtures:
1. Visitor selects a supported OS, sees verified requirements and command or download; no outdated promise about setup duration.
2. Evaluation eligibility and verified email/device activation use the current authority contract; no self-issued or missing-license evaluation. Distinguish historical --eval from current authority-forwarded intent.
3. Purchase direct or through the registered presenter → verified native merchant receipt → entitlement/lease → authorized installer continuation. Pending/failed/canceled/duplicate/uncertain effects recover without a second charge or issuance. The site must not expose license keys, payment details or identity data in URLs or analytics.
4. Existing owner → verified account/recovery → existing entitlement → node admission/rebind as authorized → installation/update; no new purchase for already entitled functionality.
5. Signed release → native installer → runtime and Pi/qualified adapter health → verified project identity → real Workpoint + Evidence + next safe action and continuation. Record genuine result and first-use guidance, not just a daemon health response or project marker.
6. Unsupported platform, no complete release, rejected entitlement, expired registration, network/authority outage, sold-out/unknown stock, interrupted download, missing dependency and unsafe host all fail with understandable recovery options and no invented success.
7. Repair, update/rollback, uninstall and data-preserving exit through canonical lifecycle contracts. Destructive purge requires separate explicit authority. Prove prior customer data/keys/licenses, existing services and unaffected tools are preserved.

## 4. Design, content and accessibility
Use the original Focusa blue and neutral identity across install, activation, purchase, account and recovery views. Sky blue, deep blue, navy, grayscale; no green/teal site design palette. Preserve real logo and source-owned tokens, light/dark behavior, current working forms and navigation. Use a consistent premium layout, fluid clamp/grid, clear hierarchy, readable terminal instructions, copy controls and OS-specific selection. Match focusa.dev's upgrade without treating installer script endpoints as HTML pages or replacing transactional forms with cosmetic prototypes. Preserve useful old content, links, support/recovery and deep links through a source-to-target mapping. Do not bury current limitations or repeat engineering jargon in buyer-facing screens.

Required responsive screenshots and interaction checks: 365, 767, 1024, 1440 CSS px; fluid interpolation, 320 reflow, intermediate widths, keyboard/focus, accessible form labels, errors, contrast, touch, reduced motion, both themes. Only advertise features, support and terms supported by the relevant authority. No placeholder successes, fake stock or invented countdown; suppress exact counts on unknown/stale inventory. No exposing private transactional or account content in public diagrams or screenshots.

## 5. Implementation and acceptance
Complete actual source changes in their owning repos, not another plan. Follow existing AGENTS.md, production consistency and release policy, use approved staged environments and provider contracts. Coordinate shared website, licensing, engine and installer work; avoid duplicate PRs and concurrent destructive changes. Split only by actual source ownership. Independent UI/docs/route fixes continue while unresolved eligibility, receipt or release proof is addressed. No external-user research prerequisite, no repeated confirmations for ordinary authorized development.

| Gate | Evidence |
|---|---|
| Source/route ownership | Verified actual deployment/source revision, complete content/route/action crosswalk, restricted backup/restore |
| Artifact parity | Both sync and verify check actual same root, all aliases; remote response bytes/content type/headers and manifest/signature match; fixture stale/missing alias fails |
| Release readiness | Supported platform/channel matrix, signed artifacts, no manual tag/manifest changes, correct live publication and current docs |
| Licensing | Canonical authority-issued evaluation, paid and existing-license flows; exact facade origin and permitted inputs, privacy and no local issuance; approved aggregate inventory and checkout admission |
| First value | Clean supported install and real scoped work/evidence/continuation proof, existing install compatibility and no duplicate effects |
| Lifecycle | Repair/update/rollback/uninstall preserves licenses, configuration, user state and unrelated tools |
| UX | Actual before/after captures at four widths, both themes and key transaction/error states; accessibility and performance checks |
| Cutover | Staged route/action parity and recovery, authorized release/deploy, live readback and documented remaining issues |

Use existing tests such as `python3 scripts/generate-spec152e-installer-route-manifest.py --check`, facade registry/protocol/security tests, install facade PHP tests, platform installer/lifecycle suites and existing bootstrapper parity check in its authorized environment. Inspect their actual current definitions. Source tests alone do not prove deployed customer journeys. Do not run production purchases, bookings, customer activations, revoke licenses or switch production store to test mode. If an actual source/authority discrepancy is unresolved, name its owner and evidence, continue independent work and do not mark related acceptance passed.

This handoff records source observations, not an observed live installer digest, real evaluation/purchase, a new release, deployment or website change.

// Pairing store — Mac menubar OAuth-like device pairing (focusa-ui0y).
//
// State machine for the local pairing flow:
//   idle → starting → waiting_vps → completed
//   idle → starting → expired
//   completed → revoking → idle
//
// Secret tokens are stored in macOS Keychain via Tauri commands. localStorage
// contains only non-secret device metadata and the matching daemon URL.

import { invoke } from '@tauri-apps/api/core';
import { getApiUrl, normalizeApiUrl } from '$lib/api';
import { diagnosticsStore, type DiagnosticEntry } from '$lib/stores/diagnostics.svelte';

export type PairingState =
  | { kind: 'idle' }
  | { kind: 'starting' }
  | { kind: 'waiting_vps'; code: string; deviceId: string; deviceName: string; platform: string; daemonBaseUrl: string; pairUrl: string; pairUrlQrPayload: string; scopes: string[]; onYourVpsRun: string; startedAt: number; expiresAt: number; attempt: number }
  | { kind: 'completed'; deviceId: string; deviceName: string; tokenExpiresAt: string; host: string; completedAt: number }
  | { kind: 'expired'; code: string; deviceId: string; deviceName: string; reason: string }
  | { kind: 'error'; message: string; recoverable: boolean; failureClass?: string; diagnostic?: DiagnosticEntry; diagnosticText?: string };

export interface PairedDevice {
  device_id: string;
  name: string;
  platform: string;
  host: string;
  scopes: string[];
  paired_at: string;
  last_seen_at: string;
  revoked: boolean;
  revoked_at?: string | null;
}

interface StoredDeviceMeta {
  daemonUrl: string;
  deviceId: string;
  deviceName: string;
  tokenExpiresAt: string;
  host: string;
}

// Only committed metadata points to a Keychain slot. An interrupted save must
// never replace the credential referenced by the previous device record.
type CommittedDevice = StoredDeviceMeta & { credentialId: string };
const STORAGE_KEY = 'focusa_paired_device_meta';
let currentAuthToken: string | null = null;
let issuer = '';
let expiresAt = 0;
let generation = 0;
export function pairingGeneration(): number { return generation; }
export function getCurrentAuthToken(base = daemonRoot()): string | null {
  return expiresAt > Date.now() && issuer === normalizeApiUrl(base) && issuer === daemonRoot() ? currentAuthToken : null;
}

export function clearCurrentAuthToken(): void {
  generation++;
  currentAuthToken = null;
  issuer = '';
  expiresAt = 0;
  pairingStore.resetConnection();
}

export function invalidatePairing(base: string, requestGeneration: number): boolean {
  if (generation !== requestGeneration || !getCurrentAuthToken(base)) return false;
  const stored = loadStoredDevice();
  clearCurrentAuthToken();
  if (stored?.daemonUrl === normalizeApiUrl(base)) {
    clearStoredDeviceMeta();
    void clearPairingToken(stored);
  }
  return true;
}

function daemonRoot(): string {
  return normalizeApiUrl(getApiUrl());
}

function apiBase(): string {
  return `${daemonRoot()}/v1`;
}

async function fetchJson<T>(path: string, init?: RequestInit): Promise<T> {
  const base = daemonRoot();
  const started = generation;
  const url = `${apiBase()}${path}`;
  const method = init?.method || 'GET';
  const headers: Record<string, string> = {
    'Content-Type': 'application/json',
    ...((init?.headers as Record<string, string> | undefined) || {}),
  };
  const token = getCurrentAuthToken(base);
  if (token && !headers.Authorization) headers.Authorization = `Bearer ${token}`;
  try {
    const resp = await fetch(url, {
      ...init,
      redirect: 'error',
      signal: AbortSignal.timeout(8_000),
      headers,
    });
    const text = await resp.text();
    if (started !== generation || base !== daemonRoot()) throw new Error('Pairing connection changed');
    let json: any = null;
    if (text) {
      try { json = JSON.parse(text); } catch (error) {
        const err = new Error('Invalid pairing response');
        (err as any).failure_class = 'json_parse';
        (err as any).status = resp.status;
        throw err;
      }
    }
    if (!resp.ok) {
      const fc = json?.failure_class || `http_${resp.status}`;
      if (resp.status === 401 && ['pairing_revoked', 'token_expired'].includes(fc)) invalidatePairing(base, started);
      const err = new Error(`Pairing request failed: HTTP ${resp.status}`);
      (err as any).failure_class = fc;
      (err as any).status = resp.status;
      throw err;
    }
    return json as T;
  } catch (error) {
    (error as any).url = url.split('?')[0];
    (error as any).method = (error as any).method || method;
    throw error;
  }
}

function loadStoredDevice(): CommittedDevice | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object') return null;
    if (typeof parsed.device_id !== 'string' || !parsed.device_id.trim() ||
        typeof parsed.daemon_url !== 'string' || !parsed.daemon_url.trim() ||
        typeof parsed.credential_id !== 'string' || !/^[0-9a-f]{32}$/.test(parsed.credential_id)) return null;
    return {
      credentialId: parsed.credential_id,
      daemonUrl: parsed.daemon_url,
      deviceId: parsed.device_id,
      deviceName: String(parsed.device_name || 'paired-device'),
      tokenExpiresAt: String(parsed.token_expires_at || ''),
      host: String(parsed.host || 'operator-host'),
    };
  } catch {
    return null;
  }
}

function persistDeviceMeta(d: CommittedDevice): void {
  localStorage.removeItem('focusa_device_token');
  localStorage.removeItem('focusa_pairing_token_preview');
  localStorage.setItem(STORAGE_KEY, JSON.stringify({
    daemon_url: d.daemonUrl, device_id: d.deviceId, device_name: d.deviceName,
    token_expires_at: d.tokenExpiresAt, host: d.host, credential_id: d.credentialId,
  }));
}

function clearStoredDeviceMeta(): void {
  try { localStorage.removeItem(STORAGE_KEY); } catch {}
  // V2: scrub any pre-existing token mirror from older builds.
  try { localStorage.removeItem('focusa_device_token'); } catch {}
}

function deviceTime(device: PairedDevice): number {
  const raw = device.last_seen_at || device.paired_at || device.revoked_at || '';
  const time = raw ? Date.parse(raw) : Number.NaN;
  return Number.isFinite(time) ? time : 0;
}

function dedupeDevices(devices: PairedDevice[]): PairedDevice[] {
  const activeByIdentity = new Map<string, PairedDevice>();
  const revokedById = new Map<string, PairedDevice>();
  for (const device of devices) {
    if (device.revoked) {
      revokedById.set(device.device_id, device);
      continue;
    }
    const key = JSON.stringify([device.host, device.device_id]);
    const existing = activeByIdentity.get(key);
    if (!existing || deviceTime(device) >= deviceTime(existing)) {
      activeByIdentity.set(key, device);
    }
  }
  const active = [...activeByIdentity.values()].sort((a, b) => deviceTime(b) - deviceTime(a));
  const revoked = [...revokedById.values()].sort((a, b) => deviceTime(b) - deviceTime(a));
  return [...active, ...revoked];
}

async function clearPairingToken({ daemonUrl, deviceId, credentialId }: CommittedDevice): Promise<void> {
  try {
    await invoke('focusa_clear_pairing_token', { daemonUrl, deviceId, credentialId });
  } catch {
    diagnosticsStore.record({ area: 'pairing', phase: 'keychain_clear', error: new Error('Keychain deletion failed') });
  }
}

function pairingErrorState(phase: string, error: unknown, context?: Record<string, unknown>): PairingState {
  const diagnostic = diagnosticsStore.record({
    area: 'pairing',
    phase,
    error,
    context: { daemon_root: daemonRoot(), api_base: apiBase(), ...context },
  });
  const message = diagnostic.error_class === 'network'
    ? `Cannot reach Focusa daemon at ${daemonRoot()}. Check Settings URL, SSH tunnel, VPN, or CORS/proxy. Original error: ${diagnostic.message}`
    : diagnostic.message;
  return {
    kind: 'error',
    message,
    recoverable: true,
    failureClass: diagnostic.failure_class || diagnostic.error_class,
    diagnostic,
    diagnosticText: diagnosticsStore.render({ area: 'pairing', limit: 30 }),
  };
}

function createPairingStore() {
  let state = $state<PairingState>({ kind: 'idle' });
  let paired = $state<PairedDevice[]>([]);
  let polling = false;
  let pollHandle: ReturnType<typeof setInterval> | null = null;

  function publish(meta: StoredDeviceMeta, token: string, completedAt: number) {
    generation++;
    issuer = meta.daemonUrl;
    expiresAt = Date.parse(meta.tokenExpiresAt);
    currentAuthToken = token;
    paired = [];
    state = { kind: 'completed', ...meta, completedAt };
  }

  let saving: Promise<void> | undefined;
  async function complete(meta: StoredDeviceMeta, token: string, stillValid: () => boolean = () => true): Promise<void> {
    const { daemonUrl, deviceId } = meta;
    if (saving || !stillValid() || !deviceId?.trim() || !token?.trim() || daemonUrl !== daemonRoot() ||
        !(Date.parse(meta.tokenExpiresAt) > Date.now())) throw new Error('Invalid pairing scope');
    stopPolling();
    const started = ++generation;
    const previous = loadStoredDevice();
    const credentialId = crypto.randomUUID().replaceAll('-', '');
    const pending = { ...meta, credentialId };
    const operation = (async () => {
      await invoke('focusa_save_pairing_token', { daemonUrl, deviceId, credentialId, token });
      try {
        if (!stillValid() || generation !== started || daemonRoot() !== daemonUrl ||
            !(Date.parse(meta.tokenExpiresAt) > Date.now())) throw new Error('Pairing connection changed');
        persistDeviceMeta(pending);
      } catch (error) {
        await clearPairingToken(pending);
        throw error;
      }
      publish(meta, token, Date.now());
      if (previous?.daemonUrl === daemonUrl && previous.deviceId === deviceId && previous.credentialId !== credentialId) {
        void clearPairingToken(previous);
      }
    })();
    saving = operation;
    try { await operation; } finally { saving = undefined; }
  }

  function startPolling(code: string, deviceId: string) {
    stopPolling();
    const daemonUrl = daemonRoot();
    const started = generation;
    let pending = false;
    polling = true;
    pollHandle = setInterval(async () => {
      if (!polling || pending || generation !== started || daemonRoot() !== daemonUrl) return;
      pending = true;
      if (state.kind === 'waiting_vps' && state.code === code) {
        state = { ...state, attempt: state.attempt + 1 };
      }
      try {
        const result = await fetchJson<any>(`/device/pair/status?code=${encodeURIComponent(code)}`);
        if (!polling || generation !== started || result.device_id !== deviceId) return;
        const status = String(result.status || '').toLowerCase();
        if (status === 'completed' && result.token) {
          try {
            await complete({ daemonUrl, deviceId,
              deviceName: String(result.device_name || 'operator-mac'),
              tokenExpiresAt: String(result.token_expires_at || ''),
              host: String(result.host || 'operator-host'),
            }, String(result.token));
            void list('operator-host');
          } catch {
            if (generation === started + 1 && daemonUrl === daemonRoot()) {
              state = pairingErrorState('save_pairing_token', new Error('Pairing could not be saved. Check Keychain and retry.'));
            }
          }
        } else if (status === 'expired') {
          state = { kind: 'expired', code, deviceId, deviceName: String(result.device_name || 'operator-mac'), reason: 'Code expired' };
          stopPolling();
        }
      } catch (err) {
        // Keep polling on transient network errors until expiry timer flips UI, but keep the log.
        diagnosticsStore.record({ area: 'pairing', phase: 'poll_status', error: new Error('Pairing status unavailable') });
      } finally {
        pending = false;
      }
    }, 2_000);
  }

  function stopPolling() {
    polling = false;
    if (pollHandle) {
      clearInterval(pollHandle);
      pollHandle = null;
    }
  }

  async function start(args: { deviceName: string; platform?: string; daemonBaseUrl?: string; scopes?: string[] }): Promise<void> {
    stopPolling();
    const started = ++generation;
    state = { kind: 'starting' };
    try {
      const result = await fetchJson<any>('/device/pair/start', {
        method: 'POST',
        body: JSON.stringify({
          device_name: args.deviceName,
          platform: args.platform ?? 'macos',
          daemon_base_url: args.daemonBaseUrl ?? daemonRoot(),
          scopes: args.scopes ?? ['read', 'write'],
        }),
      });
      if (generation !== started) return;
      const code = String(result.code || '');
      const deviceId = String(result.device_id || '');
      const deviceName = String(result.device_name || args.deviceName);
      const platform = String(result.platform || args.platform || 'macos');
      const daemonBaseUrl = String(result.daemon_base_url || args.daemonBaseUrl || daemonRoot());
      const scopes = Array.isArray(result.scopes) ? result.scopes : (args.scopes ?? ['read', 'write']);
      const onYourVpsRun = String(result.on_your_vps_run || result.operator_handoff?.on_your_vps_run || `focusa device pair-complete ${code}`);
      const pairUrl = String(result.pair_url || result.operator_handoff?.pair_url || daemonBaseUrl);
      const pairUrlQrPayload = String(result.pair_url_qr_payload || result.operator_handoff?.pair_url_qr_payload || pairUrl);
      const expiresAt = Date.parse(String(result.expires_at || '')) || (Date.now() + 5 * 60_000);
      state = {
        kind: 'waiting_vps',
        code,
        deviceId,
        deviceName,
        platform,
        daemonBaseUrl,
        pairUrl,
        pairUrlQrPayload,
        scopes,
        onYourVpsRun,
        startedAt: Date.now(),
        expiresAt,
        attempt: 0,
      };
      startPolling(code, deviceId);
    } catch (err) {
      if (generation === started) state = pairingErrorState('start_pairing', err, { deviceName: args.deviceName });
    }
  }

  async function list(host: string = 'operator-host'): Promise<void> {
    await bootstrapFromStorage();
    if (!getCurrentAuthToken()) { paired = []; return; }
    const started = generation;
    try {
      const result = await fetchJson<any>(`/device/pair/list?host=${encodeURIComponent(host)}&limit=50`);
      if (generation !== started) return;
      const devices = Array.isArray(result.devices) ? result.devices : [];
      paired = dedupeDevices(devices.map((d: any) => ({
        device_id: String(d.device_id || ''),
        name: String(d.name || d.device_name || 'device'),
        platform: String(d.platform || 'unknown'),
        host: String(d.host || host),
        scopes: Array.isArray(d.scopes) ? d.scopes : [],
        paired_at: String(d.paired_at || ''),
        last_seen_at: String(d.last_seen_at || ''),
        revoked: d.revoked === true,
        revoked_at: d.revoked_at ?? null,
      })).filter((d: PairedDevice) => d.device_id));
    } catch (err) {
      if (generation !== started) return;
      diagnosticsStore.record({ area: 'pairing', phase: 'list_devices', error: err, context: { host, api_base: apiBase() } });
      paired = [];
    }
  }

  async function revoke(deviceId: string, host: string = 'operator-host', reason?: string): Promise<void> {
    const started = generation;
    try {
      await fetchJson<any>('/device/pair/revoke', {
        method: 'POST',
        body: JSON.stringify({ device_id: deviceId, host, reason: reason ?? 'menubar-revoke' }),
      });
      const stored = loadStoredDevice();
      if (stored?.deviceId === deviceId && stored.daemonUrl === daemonRoot()) invalidatePairing(daemonRoot(), started);
      await list(host);
    } catch (err) {
      if (generation === started) state = pairingErrorState('revoke_device', err, { deviceId, host });
    }
  }

  function reset(): void {
    generation++;
    stopPolling();
    state = { kind: 'idle' };
  }

  let restoring: { generation: number; promise: Promise<void> } | undefined;
  async function bootstrapFromStorage(): Promise<void> {
    if (saving) return saving;
    if (getCurrentAuthToken()) return;
    if (restoring?.generation === generation) return restoring.promise;
    const started = generation;
    const stored = loadStoredDevice();
    try {
      localStorage.removeItem('focusa_device_token');
      localStorage.removeItem('focusa_pairing_token_preview');
    } catch { /* storage unavailable */ }
    if (!stored || stored.daemonUrl !== daemonRoot()) return;
    if (!(Date.parse(stored.tokenExpiresAt) > Date.now())) {
      state = pairingErrorState('bootstrap_expired', new Error('Device pairing expired. Pair this Mac again.'));
      throw new Error('Pairing expired');
    }
    const { daemonUrl, deviceId, credentialId } = stored;
    const promise = invoke<string>('focusa_load_pairing_token', { daemonUrl, deviceId, credentialId }).then(token => {
      const current = loadStoredDevice();
      if (started !== generation || daemonUrl !== daemonRoot() || current?.credentialId !== credentialId ||
          current.daemonUrl !== daemonUrl || current.deviceId !== deviceId || current.tokenExpiresAt !== stored.tokenExpiresAt) {
        throw new Error('Pairing connection changed');
      }
      if (!token?.trim() || !(Date.parse(stored.tokenExpiresAt) > Date.now())) throw new Error('Invalid Keychain entry');
      publish(stored, token, 0);
    }).catch(() => {
      if (started === generation && daemonUrl === daemonRoot()) {
        state = pairingErrorState('bootstrap_keychain_load', new Error('Unlock Keychain or pair this Mac again.'));
      }
      throw new Error('Pairing unavailable');
    }).finally(() => {
      if (restoring?.generation === started) restoring = undefined;
    });
    restoring = { generation: started, promise };
    return promise;
  }

  return {
    get state() { return state; },
    get paired() { return paired; },
    get isPolling() { return polling; },
    complete,
    resetConnection() { reset(); paired = []; },
    start,
    list,
    revoke,
    reset,
    bootstrapFromStorage,
  };
}

export const pairingStore = createPairingStore();

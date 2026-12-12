import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { execFile } from "node:child_process";

export type LifecycleAdvisoryStatus = "queued" | "skipped_headless" | "superseded" | "failed";

export type LifecycleAdvisoryInput = {
  advisoryKey: string;
  advisoryKind:
    | "unbound_project"
    | "project_identity_bootstrap"
    | "project_scope_recovery"
    | "startup_receptionist";
  title: string;
  content: string;
  reason: string;
  projectRoot: string;
  sessionId?: string;
};

type LifecycleAdvisoryPi = Pick<ExtensionAPI, "sendMessage" | "appendEntry">;
const scheduledReceptionistTurns = new Set<string>();

type ReceptionOperatorContext = {
  preferredAddress: string;
  timezone: string;
  localTime: string;
};

function resolveReceptionOperatorContext(): Promise<ReceptionOperatorContext> {
  const fallback = {
    preferredAddress: String(
      process.env.FOCUSA_PREFERRED_ADDRESS || process.env.OPERATOR_PREFERRED_ADDRESS || ""
    ).trim(),
    timezone: String(process.env.TZ || "").trim(),
    localTime: "",
  };
  if (fallback.preferredAddress && fallback.timezone) return Promise.resolve(fallback);
  return new Promise((resolve) => {
    execFile(
      "zsh",
      ["-lic", "akb_operator"],
      { timeout: 1_500, maxBuffer: 64 * 1024 },
      (_error, stdout) => {
        try {
          const jsonLine = String(stdout || "").split(/\r?\n/).find((line) => line.trim().startsWith("{"));
          const parsed = jsonLine ? JSON.parse(jsonLine) : null;
          const operator = parsed?.operator || {};
          resolve({
            preferredAddress: String(operator.preferred_address || operator.nickname || fallback.preferredAddress),
            timezone: String(operator.timezone || fallback.timezone),
            localTime: String(operator.local_time || ""),
          });
        } catch {
          resolve(fallback);
        }
      }
    );
  });
}

function receptionistGreeting(operator?: ReceptionOperatorContext): string {
  const timeZone = operator?.timezone || String(process.env.TZ || "").trim() || undefined;
  let hour = new Date().getHours();
  try {
    const formatted = new Intl.DateTimeFormat("en-US", {
      hour: "numeric",
      hourCycle: "h23",
      timeZone,
    }).format(new Date());
    const parsed = Number.parseInt(formatted, 10);
    if (Number.isFinite(parsed)) hour = parsed;
  } catch {
    // Local system time remains a truthful fallback.
  }
  const period = hour < 12 ? "Good morning" : hour < 17 ? "Good afternoon" : "Good evening";
  const preferred =
    operator?.preferredAddress ||
    String(process.env.FOCUSA_PREFERRED_ADDRESS || process.env.OPERATOR_PREFERRED_ADDRESS || "").trim();
  return preferred ? `${period}, ${preferred}` : period;
}

function appendOutcome(
  pi: LifecycleAdvisoryPi,
  input: LifecycleAdvisoryInput,
  status: LifecycleAdvisoryStatus,
  failureClass?: string
): void {
  try {
    pi.appendEntry("focusa-lifecycle-advisory-outcome", {
      schema: "focusa.pi_lifecycle_advisory_outcome.v1",
      advisory_key: input.advisoryKey,
      advisory_kind: input.advisoryKind,
      status,
      reason: input.reason,
      project_root: input.projectRoot,
      session_id: input.sessionId,
      failure_class: failureClass,
      recorded_at: new Date().toISOString(),
    });
  } catch {
    // The advisory itself remains non-triggering even when persistence is unavailable.
  }
}

/**
 * Queue lifecycle guidance without starting an agent turn.
 *
 * `sendUserMessage()` always calls `AgentSession.prompt()` and can race another
 * startup prompt. A custom message with `triggerTurn:false` is visible now and
 * becomes context for the next operator-triggered turn without entering Pi's
 * prompt-processing state.
 */
export function queueLifecycleAdvisory(
  pi: LifecycleAdvisoryPi,
  ctx: any,
  input: LifecycleAdvisoryInput
): LifecycleAdvisoryStatus {
  if (!ctx?.hasUI) {
    appendOutcome(pi, input, "skipped_headless");
    return "skipped_headless";
  }

  try {
    pi.sendMessage(
      {
        customType: "focusa-lifecycle-advisory",
        content: input.content,
        display: true,
        details: {
          schema: "focusa.pi_lifecycle_advisory.v1",
          advisory_key: input.advisoryKey,
          advisory_kind: input.advisoryKind,
          reason: input.reason,
          project_root: input.projectRoot,
          session_id: input.sessionId,
        },
      },
      { triggerTurn: false }
    );
    ctx?.ui?.notify?.(input.title, "warning");
    appendOutcome(pi, input, "queued");
    return "queued";
  } catch (error) {
    const failureClass = error instanceof Error ? error.name || "Error" : "unknown";
    appendOutcome(pi, input, "failed", failureClass);
    ctx?.ui?.notify?.(
      `${input.title} Focusa could not persist the advisory; no automatic agent turn was started.`,
      "warning"
    );
    return "failed";
  }
}

/** Start one friendly, agent-driven project reception turn after startup is idle. */
export function queueStartupReceptionistTurn(
  pi: LifecycleAdvisoryPi,
  ctx: any,
  input: LifecycleAdvisoryInput,
  controls?: { isCurrent: () => boolean; beforeDispatch: () => void }
): LifecycleAdvisoryStatus {
  if (!ctx?.hasUI) {
    appendOutcome(pi, input, "skipped_headless");
    return "skipped_headless";
  }
  if (controls && !controls.isCurrent()) return "superseded";
  if (scheduledReceptionistTurns.has(input.advisoryKey)) return "queued";
  scheduledReceptionistTurns.add(input.advisoryKey);

  const operatorContextPromise = resolveReceptionOperatorContext();
  const greeting = receptionistGreeting();
  const waitingMessage = `${greeting} — I’m checking your recent projects and session context now. You can keep typing; I won’t make project changes until we confirm what you want.`;
  ctx?.ui?.setWidget?.("focusa-vital", [waitingMessage], { placement: "belowEditor" });
  ctx?.ui?.notify?.(waitingMessage, "info");

  let attempts = 0;
  const startWhenIdle = async () => {
    try {
      if (controls && !controls.isCurrent()) {
        appendOutcome(pi, input, "superseded");
        return;
      }
      attempts += 1;
      if (typeof ctx.isIdle === "function" && !ctx.isIdle()) {
        if (attempts < 40) {
          setTimeout(() => void startWhenIdle(), 250);
        } else {
          appendOutcome(pi, input, "failed", "startup_idle_timeout");
        }
        return;
      }
      const operator = await operatorContextPromise;
      // The operator can submit a task during the async context lookup.
      if (controls && !controls.isCurrent()) {
        appendOutcome(pi, input, "superseded");
        return;
      }
      if (typeof ctx.isIdle === "function" && !ctx.isIdle()) {
        if (attempts < 40) setTimeout(() => void startWhenIdle(), 250);
        else appendOutcome(pi, input, "failed", "startup_idle_timeout");
        return;
      }
      controls?.beforeDispatch();
      const resolvedGreeting = receptionistGreeting(operator);
      ctx?.ui?.setWidget?.(
        "focusa-vital",
        [`${resolvedGreeting} — I’m checking recent projects and preparing a few clear options…`],
        { placement: "belowEditor" }
      );
      pi.sendMessage(
        {
          customType: "focusa-startup-receptionist",
          content: [
            input.content,
            `Canonical operator awareness for this turn: preferred_address=${operator.preferredAddress || "resolve before final reply"}; timezone=${operator.timezone || "resolve"}; local_time=${operator.localTime || "resolve"}. Use privately and do not quote this metadata.`,
          ].join("\n"),
          display: false,
          details: {
            schema: "focusa.pi_startup_receptionist.v1",
            advisory_key: input.advisoryKey,
            advisory_kind: input.advisoryKind,
            reason: input.reason,
            project_root: input.projectRoot,
            session_id: input.sessionId,
          },
        },
        { triggerTurn: true }
      );
      appendOutcome(pi, input, "queued");
    } catch (error) {
      appendOutcome(
        pi,
        input,
        "failed",
        error instanceof Error ? error.name || "Error" : "unknown"
      );
    }
  };
  setTimeout(() => void startWhenIdle(), 0);
  return "queued";
}

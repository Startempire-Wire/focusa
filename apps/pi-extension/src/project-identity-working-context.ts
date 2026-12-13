import { existsSync, readFileSync } from "node:fs";
import { dirname, isAbsolute, join, resolve } from "node:path";

function normalizeRoot(value: unknown): string {
  const raw = String(value || "").trim();
  if (!raw) return "";
  return raw.length > 1 ? raw.replace(/\/+$/, "") : raw;
}

export function resolveCanonicalMarkerProjectRoot(start: string, maxDepth = 12): string {
  let current = resolve(String(start || ""));
  for (let depth = 0; depth <= maxDepth; depth += 1) {
    const markerPath = join(current, ".focusa-project.json");
    if (existsSync(markerPath)) {
      try {
        const marker = JSON.parse(readFileSync(markerPath, "utf8"));
        const declared = normalizeRoot(marker?.project_root);
        if (declared && isAbsolute(declared) && declared !== "/" && declared !== "/root" && declared !== "/tmp") {
          return declared;
        }
      } catch {
        return "";
      }
    }
    const parent = dirname(current);
    if (parent === current) break;
    current = parent;
  }
  return "";
}

// Diagnostic only. Never parse shell commands to guess a target or expose
// their arguments, credentials, or the operator's request in a receipt.
export function operationRecovery(
  operation: string,
  currentProject: string | undefined,
  requestedProject: string | undefined,
  cause: "tool_admission" | "identity_unverified" | "authentication_required" | "access_denied" | "scope_mismatch",
) {
  const current = normalizeRoot(currentProject) || null;
  const requested = normalizeRoot(requestedProject) || null;
  const why = {
    tool_admission: "Tool admission refused this call before execution. OS write access and authentication were not tested.",
    identity_unverified: "Project evidence is incomplete or mismatched. A missed marker does not prove a new project, a read-only filesystem or a verifier defect.",
    scope_mismatch: "The lookup does not establish a matching session attachment.",
    authentication_required: "The service requires authentication. Use the approved renewable access route for this operation.",
    access_denied: "The service refused this operation. Check its scoped grant; this is not a filesystem permission test.",
  }[cause];
  return {
    operation, cause, current_project: current, requested_project: requested,
    operation_scope: "this_call_only", retry_safe: false,
    next_tools: ["read", "focusa_project_identity", "focusa_project_verify", "focusa_workpoint_resume"],
    guidance: `${operation}: ${why} Current project: ${current || "unbound"}; requested: ${requested || "not explicitly supplied"}. ` +
      "Keep the original request and restrictions. Use permitted read tools to inspect .focusa-project.json, Git and project-local task history before setup. " +
      "Check each named root separately with focusa_project_identity and focusa_project_verify in this session. Resume only the matching Workstream; never reinitialize or take over another. " +
      "Continue independent authorized work now, then reconcile receipts and resume the affected operation after recovery. Ask only for a genuine unresolved choice or grant.",
  };
}

function identityBody(identity: any): any {
  return identity?.project_identity && typeof identity.project_identity === "object"
    ? identity.project_identity
    : identity || {};
}

export function resolveProjectIdentityLookupCwd(input: {
  projectRoot: string;
  ambientCwd: string;
  persistedIdentity?: any;
}): string {
  const projectRoot = normalizeRoot(input.projectRoot);
  const ambientCwd = normalizeRoot(input.ambientCwd);
  if (ambientCwd === projectRoot || ambientCwd.startsWith(`${projectRoot}/`)) return ambientCwd;

  const persisted = identityBody(input.persistedIdentity);
  const persistedParent = normalizeRoot(
    persisted.canonical_parent_root || persisted.project_root
  );
  const persistedWorktree = normalizeRoot(
    persisted.active_worktree_root || persisted.working_context?.active_worktree_root
  );
  const persistedSubpathId = String(
    persisted.working_context?.working_subpath?.working_subpath_id || ""
  ).trim();
  const verified = persisted.status === "verified" || persisted.verified === true;

  if (
    verified &&
    persistedParent === projectRoot &&
    persistedWorktree &&
    persistedWorktree !== "/" &&
    persistedWorktree !== "/root" &&
    persistedWorktree !== "/tmp" &&
    persistedSubpathId &&
    persistedSubpathId !== "primary"
  ) {
    return persistedWorktree;
  }
  return projectRoot;
}

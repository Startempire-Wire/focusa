//! Project-scoped Credential Authority — #299 slice 1 (docs/156).
//!
//! Typed, secret-free contracts: provider descriptors, credential roles,
//! requirements, autonomy policies, use grants, and secret bindings.
//! Invariant from the spec: model/public projections carry NO account
//! identifier and NO secret value — agents request ROLES, never vault
//! item names or raw values unless the operator deliberately permits it.

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

pub const CREDENTIAL_PROVIDER_DESCRIPTOR_SCHEMA: &str = "focusa.credential_provider_descriptor.v1";
pub const CREDENTIAL_ROLE_SCHEMA: &str = "focusa.credential_role.v1";
pub const CREDENTIAL_REQUIREMENT_SCHEMA: &str = "focusa.credential_requirement.v1";
pub const CREDENTIAL_USE_GRANT_SCHEMA: &str = "focusa.credential_use_grant.v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialProviderDescriptor {
    pub schema: String,
    pub provider_id: String,
    pub provider_kind: String,
    pub adapter_version: String,
    pub custody_location_ref: String,
    pub supported_secret_classes: Vec<String>,
    pub supported_operations: Vec<String>,
    pub supported_auth_methods: Vec<String>,
    pub supports_machine_identity: bool,
    pub supports_dynamic_secrets: bool,
    pub supports_leases: bool,
    pub supports_rotation: bool,
    pub supports_revocation: bool,
    pub supports_audit: bool,
    pub supports_blind_use: bool,
    pub supports_process_injection: bool,
    pub supports_browser_injection: bool,
    pub availability: String,
    pub freshness: String,
    #[serde(default)]
    pub health_evidence_refs: Vec<String>,
    #[serde(default)]
    pub private_configuration_ref: Option<String>,
    pub content_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialRole {
    pub schema: String,
    pub credential_role_id: String,
    pub human_label: String,
    pub project_scope_ref: String,
    pub purpose: String,
    pub secret_class: String,
    pub provider_binding_ref: String,
    #[serde(default)]
    pub allowed_target_refs: Vec<String>,
    #[serde(default)]
    pub allowed_origin_refs: Vec<String>,
    #[serde(default)]
    pub allowed_host_process_route_refs: Vec<String>,
    pub default_exposure_mode: String,
    #[serde(default)]
    pub rotation_policy_ref: Option<String>,
    pub owner_ref: String,
    pub status: String,
    pub metadata_digest: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialOperation {
    Use,
    Reveal,
    Manage,
    Rotate,
    Revoke,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialRequirement {
    pub schema: String,
    pub requirement_id: String,
    pub project_scope_ref: String,
    pub workstream_ref: String,
    pub callgraph_frame_ref: String,
    pub attempt_generation: u32,
    pub credential_role_ref: String,
    pub required_operation: CredentialOperation,
    pub required_exposure_mode: String,
    #[serde(default)]
    pub exact_target_refs: Vec<String>,
    pub exact_consumer_ref: String,
    #[serde(default)]
    pub required_auth_challenge_support: Vec<String>,
    #[serde(default)]
    pub precondition_refs: Vec<String>,
    pub validity_minimum_seconds: u64,
    pub use_count_required: u32,
    #[serde(default)]
    pub evidence_requirement_refs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialUseGrant {
    pub schema: String,
    pub grant_id: String,
    pub credential_role_ref: String,
    pub operation: CredentialOperation,
    pub exposure_mode: String,
    #[serde(default)]
    pub exact_target_refs: Vec<String>,
    pub consumer_ref: String,
    pub granted_at: String,
    pub expires_at: String,
    pub use_count_allowed: u32,
    pub use_count_used: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantVerdict {
    pub satisfied: bool,
    pub reasons: Vec<String>,
}

fn exact_ref(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && value != "*"
}

fn targets(refs: &[String]) -> Option<HashSet<&str>> {
    let unique = refs.iter().map(String::as_str).collect::<HashSet<_>>();
    (!refs.is_empty() && unique.len() == refs.len() && unique.iter().all(|v| exact_ref(v)))
        .then_some(unique)
}

/// Caller-supplied models are advisory, never permission to use a credential.
/// The legacy grant cannot attest project/workstream, generation or revocation.
/// Do not silently accept additional constraints that this model cannot verify.
pub fn verify_requirement(
    requirement: &CredentialRequirement,
    grants: &[CredentialUseGrant],
    now: &str,
) -> GrantVerdict {
    let deny = |reason: &str| GrantVerdict {
        satisfied: false,
        reasons: vec![reason.to_string()],
    };
    let Ok(now) = DateTime::parse_from_rfc3339(now) else {
        return deny("invalid evaluation time");
    };
    if requirement.schema != CREDENTIAL_REQUIREMENT_SCHEMA
        || ![
            &requirement.requirement_id,
            &requirement.project_scope_ref,
            &requirement.workstream_ref,
            &requirement.callgraph_frame_ref,
            &requirement.credential_role_ref,
            &requirement.required_exposure_mode,
            &requirement.exact_consumer_ref,
        ]
        .iter()
        .all(|v| exact_ref(v))
    {
        return deny("invalid requirement schema or scope");
    }
    if !requirement.required_auth_challenge_support.is_empty()
        || !requirement.precondition_refs.is_empty()
        || !requirement.evidence_requirement_refs.is_empty()
    {
        return deny("additional requirements cannot be verified by the advisory grant model");
    }
    let Some(required_targets) = targets(&requirement.exact_target_refs) else {
        return deny("invalid requirement targets");
    };

    let mut ids = HashSet::new();
    let mut usable = 0usize;
    let mut reasons = BTreeSet::new();
    for grant in grants {
        // Conflicting snapshots of a single ID must not be resolved by order.
        if !ids.insert(&grant.grant_id) {
            return deny("duplicate grant identifier");
        }
        if grant.credential_role_ref != requirement.credential_role_ref
            || grant.operation != requirement.required_operation
            || grant.exposure_mode != requirement.required_exposure_mode
            || grant.consumer_ref != requirement.exact_consumer_ref
            || grant.exact_target_refs.len() != required_targets.len()
            || !grant
                .exact_target_refs
                .iter()
                .all(|v| required_targets.contains(v.as_str()))
        {
            continue;
        }
        let reason = match remaining_validity(grant, now) {
            Ok(seconds) if seconds >= requirement.validity_minimum_seconds => {
                usable += 1;
                continue;
            }
            Ok(_) => "matching grant has insufficient remaining validity",
            Err(GrantState::Issued) => "matching grant is not yet active",
            Err(GrantState::Expired) => "matching grant is expired",
            Err(GrantState::Exhausted) => "matching grant has no remaining use count",
            Err(_) => "matching grant has invalid or unsupported metadata",
        };
        reasons.insert(reason.to_string());
    }
    if usable == 0 && reasons.is_empty() {
        return deny("no grant matches the requirement");
    }
    // Preserve the legacy lower bound of one distinct usable grant per
    // required use. Repeated entries and exhausted grants are not capacity.
    if usable < requirement.use_count_required.max(1) as usize {
        if requirement.use_count_required > 1 {
            reasons.insert(format!(
                "requirement needs {} grants, {} usable",
                requirement.use_count_required, usable
            ));
        }
        return GrantVerdict {
            satisfied: false,
            reasons: reasons.into_iter().collect(),
        };
    }
    GrantVerdict {
        satisfied: true,
        reasons: Vec::new(),
    }
}

/// Redaction guard: a descriptor must not carry account identifiers or
/// secret values in model projections.
pub fn descriptor_is_redacted(descriptor: &CredentialProviderDescriptor) -> bool {
    let lower = format!(
        "{} {} {}",
        descriptor.provider_id, descriptor.adapter_version, descriptor.custody_location_ref
    )
    .to_lowercase();
    !(lower.contains("password")
        || lower.contains("secret=")
        || lower.contains("token=")
        || lower.contains("api_key")
        || lower.contains("@") && lower.contains(".com"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn requirement(op: CredentialOperation, targets: &[&str]) -> CredentialRequirement {
        CredentialRequirement {
            schema: CREDENTIAL_REQUIREMENT_SCHEMA.to_string(),
            requirement_id: "req-1".to_string(),
            project_scope_ref: "/root/proj".to_string(),
            workstream_ref: "ws-1".to_string(),
            callgraph_frame_ref: "frame-1".to_string(),
            attempt_generation: 1,
            credential_role_ref: "role-dns".to_string(),
            required_operation: op,
            required_exposure_mode: "blind".to_string(),
            exact_target_refs: targets.iter().map(|t| t.to_string()).collect(),
            exact_consumer_ref: "consumer-1".to_string(),
            required_auth_challenge_support: vec![],
            precondition_refs: vec![],
            validity_minimum_seconds: 60,
            use_count_required: 1,
            evidence_requirement_refs: vec![],
        }
    }

    fn grant(expires: &str, used: u32, allowed: u32) -> CredentialUseGrant {
        CredentialUseGrant {
            schema: CREDENTIAL_USE_GRANT_SCHEMA.to_string(),
            grant_id: "grant-1".to_string(),
            credential_role_ref: "role-dns".to_string(),
            operation: CredentialOperation::Use,
            exposure_mode: "blind".to_string(),
            exact_target_refs: vec!["dns.example.com".to_string()],
            consumer_ref: "consumer-1".to_string(),
            granted_at: "2026-08-16T00:00:00Z".to_string(),
            expires_at: expires.to_string(),
            use_count_allowed: allowed,
            use_count_used: used,
        }
    }

    #[test]
    fn matching_unexpired_grant_satisfies() {
        let verdict = verify_requirement(
            &requirement(CredentialOperation::Use, &["dns.example.com"]),
            &[grant("2026-08-17T00:00:00Z", 0, 3)],
            "2026-08-16T12:00:00Z",
        );
        assert!(verdict.satisfied, "reasons: {:?}", verdict.reasons);
    }

    #[test]
    fn expired_or_exhausted_grants_fail_with_reasons() {
        let verdict = verify_requirement(
            &requirement(CredentialOperation::Use, &["dns.example.com"]),
            &[grant("2026-08-16T11:00:00Z", 0, 3)],
            "2026-08-16T12:00:00Z",
        );
        assert!(!verdict.satisfied);
        assert!(verdict.reasons.iter().any(|r| r.contains("expired")));
        let verdict = verify_requirement(
            &requirement(CredentialOperation::Use, &["dns.example.com"]),
            &[grant("2026-08-17T00:00:00Z", 3, 3)],
            "2026-08-16T12:00:00Z",
        );
        assert!(!verdict.satisfied);
        assert!(verdict.reasons.iter().any(|r| r.contains("use count")));
    }

    #[test]
    fn wrong_operation_or_target_fails() {
        let verdict = verify_requirement(
            &requirement(CredentialOperation::Reveal, &["dns.example.com"]),
            &[grant("2026-08-17T00:00:00Z", 0, 3)],
            "2026-08-16T12:00:00Z",
        );
        assert!(!verdict.satisfied);
        let verdict = verify_requirement(
            &requirement(CredentialOperation::Use, &["other.example.com"]),
            &[grant("2026-08-17T00:00:00Z", 0, 3)],
            "2026-08-16T12:00:00Z",
        );
        assert!(!verdict.satisfied);
    }

    const NOW: &str = "2026-08-16T12:00:00Z";
    const EXPIRES: &str = "2026-08-16T12:01:00Z";

    #[test]
    fn lifecycle_and_verdict_use_real_instants_not_text_order() {
        let req = requirement(CredentialOperation::Use, &["dns.example.com"]);
        for (issued, expires, now, expected) in [
            (NOW, EXPIRES, NOW, GrantState::Active),
            (
                NOW,
                EXPIRES,
                "2026-08-16T14:00:00+02:00",
                GrantState::Active,
            ),
            (NOW, EXPIRES, EXPIRES, GrantState::Expired),
            (
                "2026-08-16T10:00:00Z",
                "2026-08-16T13:00:00+02:00",
                NOW,
                GrantState::Expired,
            ),
            ("2026-08-16T12:00:00.001Z", EXPIRES, NOW, GrantState::Issued),
            (EXPIRES, NOW, NOW, GrantState::Invalid),
            (NOW, NOW, NOW, GrantState::Invalid),
            ("bad", EXPIRES, NOW, GrantState::Invalid),
            (NOW, "tomorrow", NOW, GrantState::Invalid),
            (NOW, EXPIRES, "", GrantState::Invalid),
        ] {
            let mut g = grant(expires, 0, 1);
            g.granted_at = issued.into();
            assert_eq!(grant_state(&g, now), expected);
            assert_eq!(
                verify_requirement(&req, &[g], now).satisfied,
                expected == GrantState::Active
            );
        }
    }

    #[test]
    fn remaining_validity_is_rounded_down_and_never_wraps() {
        let mut req = requirement(CredentialOperation::Use, &["dns.example.com"]);
        let grants = [grant(EXPIRES, 0, 1)];
        assert!(verify_requirement(&req, &grants, NOW).satisfied);
        assert!(!verify_requirement(&req, &grants, "2026-08-16T12:00:00.001Z").satisfied);
        req.validity_minimum_seconds = u64::MAX;
        assert!(!verify_requirement(&req, &grants, NOW).satisfied);
    }

    #[test]
    fn count_only_distinct_usable_grants() {
        let mut req = requirement(CredentialOperation::Use, &["dns.example.com"]);
        req.use_count_required = 2;
        let a = grant(EXPIRES, 0, 3);
        let mut b = a.clone();
        let check = |b: &CredentialUseGrant| {
            verify_requirement(&req, &[a.clone(), b.clone()], NOW).satisfied
        };
        assert!(!check(&b));
        b.grant_id = "grant-2".into();
        assert!(check(&b));
        b.use_count_used = 3;
        assert!(!check(&b));
        b.use_count_used = 4;
        assert_eq!(grant_state(&b, NOW), GrantState::Invalid);
        assert!(!check(&b));
        b.grant_id = a.grant_id.clone();
        req.use_count_required = 1;
        // Do not select the usable snapshot of a conflicting identifier.
        assert!(!verify_requirement(&req, &[b.clone(), a.clone()], NOW).satisfied);
        assert!(!verify_requirement(&req, &[a, b], NOW).satisfied);
    }

    #[test]
    fn exact_target_set_and_requirement_constraints_are_not_optional() {
        let mut req = requirement(CredentialOperation::Use, &["dns.example.com"]);
        let mut g = grant(EXPIRES, 0, 1);
        g.exact_target_refs.push("extra".into());
        assert!(!verify_requirement(&req, &[g.clone()], NOW).satisfied);
        req.exact_target_refs.insert(0, "extra".into());
        assert!(verify_requirement(&req, &[g.clone()], NOW).satisfied);
        g.exact_target_refs[1] = "dns.example.com".into();
        assert!(!verify_requirement(&req, &[g], NOW).satisfied);
        for unknown in [vec![], vec![""], vec![" "], vec!["*"], vec!["dup", "dup"]] {
            let req = requirement(CredentialOperation::Use, &unknown);
            let mut invalid = grant(EXPIRES, 0, 1);
            invalid.exact_target_refs = req.exact_target_refs.clone();
            assert!(!verify_requirement(&req, &[invalid], NOW).satisfied);
        }
        let req = requirement(CredentialOperation::Use, &["dns.example.com"]);
        let grants = [grant(EXPIRES, 0, 1)];
        for unsupported in [
            CredentialRequirement {
                project_scope_ref: " ".into(),
                ..req.clone()
            },
            CredentialRequirement {
                workstream_ref: "".into(),
                ..req.clone()
            },
            CredentialRequirement {
                schema: "v2".into(),
                ..req.clone()
            },
            CredentialRequirement {
                precondition_refs: vec!["pre".into()],
                ..req.clone()
            },
            CredentialRequirement {
                evidence_requirement_refs: vec!["proof".into()],
                ..req.clone()
            },
            CredentialRequirement {
                required_auth_challenge_support: vec!["challenge".into()],
                ..req
            },
        ] {
            assert!(!verify_requirement(&unsupported, &grants, NOW).satisfied);
        }
    }

    #[test]
    fn reject_unknown_or_ambiguous_grant_models() {
        let req = requirement(CredentialOperation::Use, &["dns.example.com"]);
        let g = grant(EXPIRES, 0, 1);
        for bad in [
            CredentialUseGrant {
                schema: "v2".into(),
                ..g.clone()
            },
            CredentialUseGrant {
                grant_id: "".into(),
                ..g.clone()
            },
            CredentialUseGrant {
                consumer_ref: "elsewhere".into(),
                ..g.clone()
            },
            CredentialUseGrant {
                exposure_mode: "different".into(),
                ..g.clone()
            },
            CredentialUseGrant {
                credential_role_ref: "other".into(),
                ..g.clone()
            },
        ] {
            assert!(!verify_requirement(&req, &[bad], NOW).satisfied);
        }
        // Other grant shapes can carry restrictions the legacy model cannot honor.
        for key in [
            "status",
            "revocation_ref",
            "project_scope_ref",
            "generation",
        ] {
            let mut raw = serde_json::to_value(&g).unwrap();
            raw[key] = serde_json::json!("unsupported");
            assert!(serde_json::from_value::<CredentialUseGrant>(raw).is_err());
        }
    }

    #[test]
    fn redaction_guard_rejects_account_ids_and_secrets() {
        let clean = CredentialProviderDescriptor {
            schema: CREDENTIAL_PROVIDER_DESCRIPTOR_SCHEMA.to_string(),
            provider_id: "rbw-main".to_string(),
            provider_kind: "rbw".to_string(),
            adapter_version: "1.15.0".to_string(),
            custody_location_ref: "ref:opaque:1".to_string(),
            supported_secret_classes: vec![],
            supported_operations: vec![],
            supported_auth_methods: vec![],
            supports_machine_identity: false,
            supports_dynamic_secrets: false,
            supports_leases: false,
            supports_rotation: false,
            supports_revocation: false,
            supports_audit: true,
            supports_blind_use: true,
            supports_process_injection: true,
            supports_browser_injection: false,
            availability: "available".to_string(),
            freshness: "current".to_string(),
            health_evidence_refs: vec![],
            private_configuration_ref: None,
            content_digest: "sha256:abc".to_string(),
        };
        assert!(descriptor_is_redacted(&clean));
        let mut leaked = clean.clone();
        leaked.custody_location_ref = "ref:verious.smith@gmail.com".to_string();
        assert!(!descriptor_is_redacted(&leaked));
    }
}

/// Grant lifecycle (§docs/156): grants move through a bounded state
/// machine; expiry and exhaustion are deterministic transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantState {
    Invalid,
    Issued,
    Active,
    Exhausted,
    Expired,
    Revoked,
}

/// Match the lifecycle endpoint and the requirement endpoint on the same
/// half-open interval. Only active grants have a usable remaining lifetime.
fn remaining_validity(
    grant: &CredentialUseGrant,
    now: DateTime<FixedOffset>,
) -> Result<u64, GrantState> {
    if grant.schema != CREDENTIAL_USE_GRANT_SCHEMA
        || !exact_ref(&grant.grant_id)
        || !exact_ref(&grant.credential_role_ref)
        || !exact_ref(&grant.consumer_ref)
        || !exact_ref(&grant.exposure_mode)
        || targets(&grant.exact_target_refs).is_none()
        || grant.use_count_used > grant.use_count_allowed
    {
        return Err(GrantState::Invalid);
    }
    let issued =
        DateTime::parse_from_rfc3339(&grant.granted_at).map_err(|_| GrantState::Invalid)?;
    let expires =
        DateTime::parse_from_rfc3339(&grant.expires_at).map_err(|_| GrantState::Invalid)?;
    if expires <= issued {
        return Err(GrantState::Invalid);
    }
    if now < issued {
        return Err(GrantState::Issued);
    }
    if now >= expires {
        return Err(GrantState::Expired);
    }
    if grant.use_count_used == grant.use_count_allowed {
        return Err(GrantState::Exhausted);
    }
    Ok((expires - now).num_seconds() as u64)
}

pub fn grant_state(grant: &CredentialUseGrant, now: &str) -> GrantState {
    let Ok(now) = DateTime::parse_from_rfc3339(now) else {
        return GrantState::Invalid;
    };
    match remaining_validity(grant, now) {
        Ok(_) => GrantState::Active,
        Err(state) => state,
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;

    fn grant(expires: &str, used: u32, allowed: u32) -> CredentialUseGrant {
        CredentialUseGrant {
            schema: CREDENTIAL_USE_GRANT_SCHEMA.to_string(),
            grant_id: "grant-1".to_string(),
            credential_role_ref: "role-dns".to_string(),
            operation: CredentialOperation::Use,
            exposure_mode: "blind".to_string(),
            exact_target_refs: vec!["dns.example.com".to_string()],
            consumer_ref: "consumer-1".to_string(),
            granted_at: "2026-08-16T00:00:00Z".to_string(),
            expires_at: expires.to_string(),
            use_count_allowed: allowed,
            use_count_used: used,
        }
    }

    #[test]
    fn grant_state_tracks_expiry_and_exhaustion() {
        let mut grant = grant("2026-08-17T00:00:00Z", 0, 3);
        assert_eq!(
            grant_state(&grant, "2026-08-16T12:00:00Z"),
            GrantState::Active
        );
        assert_eq!(
            grant_state(&grant, "2026-08-17T00:00:01Z"),
            GrantState::Expired
        );
        grant.use_count_used = 3;
        assert_eq!(
            grant_state(&grant, "2026-08-16T12:00:00Z"),
            GrantState::Exhausted
        );
    }
}

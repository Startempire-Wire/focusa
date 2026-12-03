use super::*;
use ed25519_dalek::{Signer, SigningKey};
use focusa_core::{
    scoped_state::{AttachmentKey, ScopeRef, WorkstreamKey},
    silent_sessions::{AuthenticatedPrincipal, SilentSessionRole},
};
use uuid::Uuid;
fn actor(source: ApiPrincipalSource, id: &str) -> ApiRequestPrincipal {
    ApiRequestPrincipal {
        source,
        principal: AuthenticatedPrincipal {
            principal_id: id.into(),
            actor: id.into(),
            role: SilentSessionRole::Operator,
            os_user: "fixture".into(),
            scopes: Default::default(),
            authenticated: true,
        },
    }
}
#[test]
fn commission_challenge_requires_distinct_grant_and_current_native_key() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("receipt.sqlite");
    let mut db = Connection::open(&path).unwrap();
    let operator = actor(ApiPrincipalSource::AdminToken, "operator");
    let device = actor(ApiPrincipalSource::PairedDevice, "principal:device:fixture");
    let scope = ScopeRef::project(
        "fixture",
        std::env::temp_dir().join("attachment-fixture"),
        "fixture",
        "fixture",
    )
    .unwrap();
    let mut target = CommissionTarget {
        attachment: AttachmentKey::new(
            WorkstreamKey::new(scope, "continuity").unwrap(),
            "instance",
            "session",
            "attachment",
        )
        .unwrap(),
        workstream_id: "ws".into(),
        workpoint_id: Uuid::now_v7(),
        working_subpath_id: "primary".into(),
        actor_id: device.principal.principal_id.clone(),
        grant_id: "one".into(),
        recovery: None,
        evidence_write_target: None,
    };
    let signer = SigningKey::from_bytes(&[7; 32]);
    let key = signer.verifying_key().to_bytes();
    assert!(issue(&db, &device, &target, key, 10).is_err());
    target.evidence_write_target = Some(Uuid::now_v7());
    assert!(issue(&db, &operator, &target, key, 10).is_err());
    target.evidence_write_target = Some(target.workpoint_id);
    let nonce = issue(&db, &operator, &target, key, 10).unwrap();
    let sig = signer.sign(nonce.as_bytes()).to_bytes();
    let tx = db.transaction().unwrap();
    assert!(consume(&tx, &device, &target, &[], 11).is_err());
    assert!(consume(&tx, &device, &target, &sig, 130).is_err());
    assert!(consume(&tx, &operator, &target, &sig, 11).is_err());
    consume(&tx, &device, &target, &sig, 11).unwrap();
    assert!(consume(&tx, &device, &target, &sig, 11).is_err());
    let id = super::super::commission::persist_receipt(&tx, &target).unwrap();
    tx.commit().unwrap();
    drop(db);
    let ro =
        Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let proof = signer
        .sign(format!("focusa:interactive-readback:v1:{nonce}").as_bytes())
        .to_bytes();
    assert!(read_receipt(&ro, &device, &target, &sig).is_err());
    assert!(read_receipt(&ro, &operator, &target, &proof).is_err());
    assert_eq!(
        read_receipt(&ro, &device, &target, &proof).unwrap(),
        (id, false)
    );
    let mut db = Connection::open(&path).unwrap();
    let old = serde_json::to_string(&target).unwrap();
    target.grant_id = "rotation".into();
    target.attachment.instance_id = "fresh-process".into();
    target.recovery = Some(super::super::commission::RecoveryGeneration {
        original_receipt: id,
        prior_grant_id: "one".into(),
    });
    let replacement = SigningKey::from_bytes(&[9; 32]);
    let fresh = issue(
        &db,
        &operator,
        &target,
        replacement.verifying_key().to_bytes(),
        12,
    )
    .unwrap();
    let tx = db.transaction().unwrap();
    assert!(
        consume(
            &tx,
            &device,
            &target,
            &signer.sign(fresh.as_bytes()).to_bytes(),
            13
        )
        .is_err()
    );
    consume(
        &tx,
        &device,
        &target,
        &replacement.sign(fresh.as_bytes()).to_bytes(),
        13,
    )
    .unwrap();
    assert_eq!(
        super::super::commission::persist_receipt(&tx, &target).unwrap(),
        id
    );
    tx.commit().unwrap();
    // A second fresh process racing from the same prior generation cannot
    // displace the winner, even with a separately issued valid challenge.
    let mut stale: CommissionTarget =
        serde_json::from_str(&serde_json::to_string(&target).unwrap()).unwrap();
    stale.grant_id = "racing-recovery".into();
    let challenge = issue(&db, &operator, &stale, key, 14).unwrap();
    let tx = db.transaction().unwrap();
    consume(
        &tx,
        &device,
        &stale,
        &signer.sign(challenge.as_bytes()).to_bytes(),
        15,
    )
    .unwrap();
    assert!(super::super::commission::persist_receipt(&tx, &stale).is_err());
    tx.rollback().unwrap();
    let prior: CommissionTarget = serde_json::from_str(&old).unwrap();
    assert!(read_receipt(&ro, &device, &prior, &proof).is_err());
    let proof = replacement
        .sign(format!("focusa:interactive-readback:v1:{fresh}").as_bytes())
        .to_bytes();
    assert_eq!(
        read_receipt(&ro, &device, &target, &proof).unwrap(),
        (id, false)
    );
    assert_eq!(
        ro.query_row("SELECT count(*) FROM attachment_commission_v1", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap(),
        1
    );
    revoke(&db, &operator, &target.grant_id).unwrap();
    assert_eq!(
        read_receipt(&ro, &device, &target, &proof).unwrap(),
        (id, true)
    );
    target.grant_id = "two".into();
    let nonce = issue(&db, &operator, &target, key, 10).unwrap();
    revoke(&db, &operator, "two").unwrap();
    let tx = db.transaction().unwrap();
    assert!(
        consume(
            &tx,
            &device,
            &target,
            &signer.sign(nonce.as_bytes()).to_bytes(),
            11
        )
        .is_err()
    );
}

//! Transaction, contention and interrupted-publication regression cases.
use super::*;

#[test]
fn foreign_staged_transaction_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut req = complete_request(root);
    write_json_atomic(&root.join(".focusa-project.json"), &json!({})).unwrap();
    let mut packet = build_staged_packet(root, &req, None);
    packet["operation_input_digest"] = json!(request_digest(root, &req));
    write_json_atomic(&packet_path(root), &packet).unwrap();
    assert!(existing_readiness_gate(root, &req).unwrap().is_none());
    req.continuity_id.push_str("-sibling");
    let (status, Json(body)) = existing_readiness_gate(root, &req).unwrap_err();
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "genesis_transaction_conflict");
    assert_eq!(read_json(&packet_path(root)).unwrap(), Some(packet));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn racing_start_handlers_preserve_one_intent_and_leave_marker_unpublished() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let marker = root.join(".focusa-project.json");
    write_json_atomic(
        &marker,
        &json!({"schema":"focusa.project.v1", "project_root":root}),
    )
    .unwrap();
    let initial = fs::read(&marker).unwrap();
    let (state, _) = crate::routes::turn::tests::setup_state(None).await;
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let dispatch = |name: &'static str| {
        let mut req = complete_request(&root);
        req.continuity_id = name.into();
        let app = router().with_state(state.clone());
        let barrier = barrier.clone();
        tokio::spawn(async move {
            let request = axum::http::Request::post("/v1/project/genesis/start")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(serde_json::to_vec(&req).unwrap()))
                .unwrap();
            barrier.wait().await;
            (name, app.oneshot(request).await.unwrap().status())
        })
    };
    let (a, b) = tokio::join!(dispatch("assignment-a"), dispatch("assignment-b"));
    let outcomes = [a.unwrap(), b.unwrap()];
    let winner = outcomes
        .iter()
        .find(|(_, code)| *code == StatusCode::OK)
        .unwrap();
    assert_eq!(
        outcomes
            .iter()
            .filter(|(_, code)| *code == StatusCode::CONFLICT)
            .count(),
        1
    );
    assert_eq!(
        read_json(&packet_path(&root)).unwrap().unwrap()["authority"]["continuity_id"],
        winner.0
    );
    assert_eq!(fs::read(marker).unwrap(), initial);
}

#[tokio::test]
async fn contended_commit_cannot_publish_or_replace_a_legacy_marker() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    write_genesis_status_fixture(&root);
    let marker = root.join(".focusa-project.json");
    let marker_before = fs::read(&marker).unwrap();
    let packet_before = fs::read(packet_path(&root)).unwrap();
    let (state, _) = crate::routes::turn::tests::setup_state(None).await;
    let _publication = lock_transaction(&root).unwrap();
    let mut req = complete_request(&root);
    req.confirm = Some(true);
    let request = axum::http::Request::post("/v1/project/genesis/commit")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(serde_json::to_vec(&req).unwrap()))
        .unwrap();
    let response = router().with_state(state).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["failure_class"],
        "bootstrap_in_progress"
    );
    assert_eq!(fs::read(marker).unwrap(), marker_before);
    assert_eq!(fs::read(packet_path(&root)).unwrap(), packet_before);
}

#[test]
fn interrupted_publication_cannot_replay_a_foreign_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (marker, mut packet) = write_genesis_status_fixture(root);
    let mut req = complete_request(root);
    req.continuity_id = "status-b".into();
    packet["authority"]["continuity_id"] = json!("sibling-after-crash");
    write_json_atomic(&packet_path(root), &packet).unwrap();
    let (_, Json(error)) = existing_readiness_gate(root, &req).unwrap_err();
    assert_eq!(error["code"], "genesis_publication_mismatch");
    assert_eq!(
        read_json(&root.join(".focusa-project.json")).unwrap(),
        Some(marker)
    );
    assert_eq!(read_json(&packet_path(root)).unwrap(), Some(packet));
}

#[tokio::test]
async fn same_legacy_id_in_a_sibling_is_not_a_committed_replay() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let req = complete_request(root);
    let packet = build_staged_packet(root, &req, None);
    let scope = ScopeRef::project(
        "synthetic-project",
        root,
        "Fixture",
        "synthetic-fingerprint",
    )
    .unwrap();
    let (_, mut foreign) = compile_genesis_records(root, &req, &packet, scope.clone());
    foreign.continuity_id = Some("sibling".into());
    foreign.status = WorkpointStatus::Active;
    let id = foreign.workpoint_id;
    let (state, _) = crate::routes::turn::tests::setup_state(None).await;
    state.focusa.write().await.workpoint.records.push(foreign);
    let (status, Json(error)) = commit_genesis_records(&state, root, &req, &packet, scope)
        .await
        .unwrap_err();
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "genesis_record_identity_conflict");
    let stored = state.focusa.read().await;
    assert!(
        stored
            .workpoint
            .records
            .iter()
            .filter(|r| r.workpoint_id == id)
            .all(|r| r.continuity_id.as_deref() == Some("sibling"))
    );
}

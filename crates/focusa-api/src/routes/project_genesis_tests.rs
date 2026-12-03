use super::*;
use focusa_core::types::TrajectoryProjectionRecord;

fn test_root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("focusa-genesis-{label}-{}", Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    root
}

fn complete_request(root: &Path) -> ProjectGenesisRequest {
    ProjectGenesisRequest {
        project_root: root.to_string_lossy().to_string(),
        remote_binding_id: None,
        continuity_id: "genesis-test-continuity".into(),
        idempotency_key: "genesis-test-key".into(),
        hlt: Some("Ship verified product capability".into()),
        hlt_confirmed: Some(true),
        desired_end_state: Some("Acceptance is proven end to end".into()),
        current_state: Some("Capability is absent".into()),
        specification_ref: Some(
            "docs/143-focusa-master-release-cycle-trajectory-genesis-flow-implementation-spec.md"
                .into(),
        ),
        acceptance_criteria: vec!["First Workpoint is active".into()],
        task_provider: Some("alternate_test_adapter".into()),
        tasks: vec![GenesisTaskInput {
            id: Some("task-ready".into()),
            title: "Activate first Workpoint".into(),
            status: Some("open".into()),
            priority: Some(0),
            ..GenesisTaskInput::default()
        }],
        ..ProjectGenesisRequest::default()
    }
}

#[test]
fn missing_hlt_enters_one_bounded_impasse() {
    let root = test_root("hlt-impasse");
    let mut request = complete_request(&root);
    request.hlt = None;
    request.hlt_confirmed = Some(false);
    let packet = build_staged_packet(&root, &request, None);
    assert_eq!(packet["status"], "hlt_impasse");
    assert_eq!(packet["hlt_status"], "missing_required");
    assert_eq!(
        packet["next_action"],
        "answer one concise HLT intent question"
    );
    assert!(
        packet["missing_links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "hlt")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn complete_alternate_provider_chain_stages_first_workpoint() {
    let root = test_root("alternate-provider");
    let request = complete_request(&root);
    let packet = build_staged_packet(&root, &request, None);
    assert_eq!(packet["status"], "staged");
    assert_eq!(
        packet["task_provider_and_task_graph"]["provider"],
        "alternate_test_adapter"
    );
    assert_eq!(packet["first_workpoint_candidate"]["id"], "task-ready");
    assert!(packet["missing_links"].as_array().unwrap().is_empty());
    assert_eq!(packet["authority"]["operator_steering_precedence"], true);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn brownfield_beads_inventory_is_adopted_without_duplication() {
    let root = test_root("beads");
    fs::create_dir_all(root.join(".beads")).unwrap();
    fs::write(
        root.join(".beads/issues.jsonl"),
        concat!(
            "{\"id\":\"done\",\"title\":\"Done\",\"status\":\"closed\",\"priority\":0}\n",
            "{\"id\":\"ready\",\"title\":\"Ready task\",\"status\":\"open\",\"priority\":1}\n"
        ),
    )
    .unwrap();
    let mut request = complete_request(&root);
    request.task_provider = None;
    request.tasks.clear();
    let packet = build_staged_packet(&root, &request, None);
    assert_eq!(packet["task_provider_and_task_graph"]["provider"], "beads");
    assert_eq!(
        packet["task_provider_and_task_graph"]["tasks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(packet["first_workpoint_candidate"]["id"], "ready");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn numbered_spec_and_acceptance_are_discovered_for_ambient_bootstrap() {
    let root = test_root("spec-discovery");
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(
        root.join("docs/01-product-genesis-spec.md"),
        "# Product spec\n\n## Acceptance\n\n1. First Workpoint is active.\n2. Readiness receipt is durable.\n",
    )
    .unwrap();
    let mut request = complete_request(&root);
    request.specification_ref = None;
    request.acceptance_criteria.clear();
    let packet = build_staged_packet(&root, &request, None);
    assert_eq!(packet["status"], "staged");
    assert_eq!(
        packet["specification_and_acceptance"]["specification_ref"],
        "docs/01-product-genesis-spec.md"
    );
    assert_eq!(
        packet["specification_and_acceptance"]["acceptance_criteria"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ids_are_stable_for_idempotent_resume() {
    let root = test_root("idempotency");
    let first = stable_id("genesis", &root, "same-key");
    let second = stable_id("genesis", &root, "same-key");
    assert_eq!(first, second);
    assert_eq!(
        stable_uuid(&root, "same-key"),
        stable_uuid(&root, "same-key")
    );
    assert_ne!(
        stable_uuid(&root, "same-key"),
        stable_uuid(&root, "other-key")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn coordination_conflict_uses_plain_language_and_confirmed_takeover() {
    let root = test_root("coordination-conflict");
    fs::write(
        root.join(".focusa-project.json"),
        serde_json::to_vec(&json!({
            "genesis_binding": {"status": "ready", "continuity_id": "other-continuity"}
        }))
        .unwrap(),
    )
    .unwrap();
    let request = complete_request(&root);
    let (status, Json(body)) = existing_readiness_gate(&root, &request).unwrap_err();
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["status"], "coordination_conflict");
    assert_eq!(body["choices"].as_array().unwrap().len(), 4);
    assert!(!body.to_string().contains("writer lease"));

    let mut takeover = request;
    takeover.takeover = Some(true);
    takeover.confirm = Some(true);
    assert!(existing_readiness_gate(&root, &takeover).unwrap().is_none());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn confirmed_same_continuity_reconciliation_does_not_reuse_stale_ready_packet() {
    let root = test_root("same-continuity-recovery");
    let mut request = complete_request(&root);
    let (mut marker, mut packet) = write_genesis_status_fixture(&root);
    marker["genesis_binding"]["continuity_id"] = json!(request.continuity_id);
    packet["authority"]["continuity_id"] = json!(request.continuity_id);
    let mut original = request.clone();
    original.idempotency_key = "old-transaction".into();
    let digest = request_digest(&root, &original);
    marker["genesis_binding"]["operation_input_digest"] = json!(digest);
    packet["operation_input_digest"] = json!(digest);
    packet["idempotency_key"] = json!(original.idempotency_key);
    write_json_atomic(&root.join(".focusa-project.json"), &marker).unwrap();
    write_json_atomic(&packet_path(&root), &packet).unwrap();
    assert!(existing_readiness_gate(&root, &request).is_err());
    request.takeover = Some(true);
    assert!(existing_readiness_gate(&root, &request).is_err());
    request.confirm = Some(true);
    assert!(existing_readiness_gate(&root, &request).unwrap().is_none());
    request.idempotency_key = original.idempotency_key;
    assert_eq!(
        existing_readiness_gate(&root, &request).unwrap(),
        Some(packet.clone())
    );
    request.hlt = Some("changed semantic input".into());
    assert!(existing_readiness_gate(&root, &request).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn genesis_ladder_preserves_actual_producer_and_scoped_goals() {
    let trajectory = TrajectoryProjectionRecord {
        trajectory_id: "genesis-ledger-test".into(),
        project_root: Some("/test/genesis".into()),
        continuity_id: Some("genesis-ledger-continuity".into()),
        long_term_goal: "Release verified software".into(),
        mid_level_goal: Some("Restore canonical continuation".into()),
        short_term_goal: Some("Bind the first Workpoint".into()),
        canonical: true,
        ..TrajectoryProjectionRecord::default()
    };
    let entry = HltLedgerEntry::new(
        "/test/genesis".into(),
        trajectory.long_term_goal.clone(),
        "project_genesis_commit",
        42,
    )
    .with_scope(trajectory.continuity_id.clone(), None);
    let events = crate::routes::trajectory::trajectory_commit_events(
        &trajectory,
        None,
        &entry,
        &[],
        Some("genesis-ledger-replay"),
    );
    assert_eq!(events.len(), 3);
    for event in &events {
        assert_eq!(event.trajectory_id, trajectory.trajectory_id);
        assert_eq!(event.project_root, "/test/genesis");
        assert_eq!(event.continuity_id, trajectory.continuity_id);
        assert_eq!(event.source, "project_genesis_commit");
        assert_eq!(event.hlt_version, 42);
    }
    assert_eq!(events[0].new_value, json!(trajectory.long_term_goal));
    assert_eq!(events[1].new_value, json!(trajectory.mid_level_goal));
    assert_eq!(events[2].new_value, json!(trajectory.short_term_goal));
    assert_eq!(
        events[1].causal_parent_event_id.as_deref(),
        Some(events[0].event_id.as_str())
    );
    assert_eq!(
        events[2].causal_parent_event_id.as_deref(),
        Some(events[1].event_id.as_str())
    );
}

#[test]
fn genesis_uses_shared_ladder_compiler_and_commits_history_before_readiness() {
    let source = include_str!("project_genesis.rs");
    let compile = source
        .find("super::trajectory::trajectory_commit_events(")
        .unwrap();
    let ladder = source
        .find("append_trajectory_ladder_events(&ladder_events)")
        .unwrap();
    let hlt = source.find("append_hlt_ledger_entry(&hlt_entry)").unwrap();
    let ready = source
        .find("packet[\"status\"] = json!(\"ready\")")
        .unwrap();
    let commit_records = source
        .find("commit_genesis_records(&state, &root, &req, &packet, scope_ref).await?")
        .unwrap();
    // The function is defined after its caller. Compare execution order at
    // the call site separately from the append order inside the function.
    assert!(commit_records < ready);
    assert!(compile < ladder && ladder < hlt);
    assert!(source.contains("genesis_ladder_commit_failed"));
    assert!(source.contains("genesis_hlt_commit_failed"));
}

#[test]
fn marker_is_committed_only_after_ready_packet_in_source_contract() {
    let source = include_str!("project_genesis.rs");
    let ready = source
        .find("packet[\"status\"] = json!(\"ready\")")
        .unwrap();
    let packet_write = source[ready..]
        .find("write_json_atomic(&packet_path(&root), &packet)")
        .unwrap()
        + ready;
    let marker_write = source[packet_write..]
        .find("write_json_atomic(&marker_path, &marker)")
        .unwrap()
        + packet_write;
    assert!(ready < packet_write && packet_write < marker_write);
    let records = include_str!("project_genesis_records.rs");
    assert!(records.contains("FocusaEvent::TrajectoryGoalDefined"));
    assert!(records.contains("FocusaEvent::WorkpointCheckpointPromoted"));
}

#[tokio::test]
async fn resume_checks_marker_commit_point_before_reusing_ready_packet() {
    let root = test_root("resume-marker-commit");
    let marker_path = root.join(".focusa-project.json");
    let mut marker = json!({
        "schema":"focusa.project.v1", "project_id":"synthetic-genesis-resume",
        "project_root":root.to_string_lossy()
    });
    write_json_atomic(&marker_path, &marker).unwrap();
    let req = complete_request(&root);
    let mut ready = build_staged_packet(&root, &req, None);
    ready["status"] = json!("ready");
    ready["first_workpoint"] = json!({"workpoint_id":"synthetic-workpoint", "canonical":true});
    write_json_atomic(&packet_path(&root), &ready).unwrap();
    let (state, _) = crate::routes::turn::tests::setup_state(None).await;
    let (status, _) = resume(
        State(state.clone()),
        axum::http::HeaderMap::new(),
        Json(complete_request(&root)),
    )
    .await
    .unwrap_err();
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(read_json(&packet_path(&root)).unwrap(), Some(ready.clone()));
    ready["readiness_receipt"] =
        json!({"receipt_id":"synthetic-receipt","trajectory_id":"synthetic-trajectory"});
    marker["genesis_binding"] = json!({
        "status":"ready", "continuity_id":req.continuity_id,
        "workpoint_id":"synthetic-workpoint", "receipt_id":"synthetic-receipt", "trajectory_id":"synthetic-trajectory"
    });
    let digest = request_digest(&root, &req);
    marker["genesis_binding"]["operation_input_digest"] = json!(digest);
    ready["operation_input_digest"] = json!(digest);
    write_json_atomic(&marker_path, &marker).unwrap();
    write_json_atomic(&packet_path(&root), &ready).unwrap();
    let before = std::fs::read(packet_path(&root)).unwrap();
    let Json(replayed) = resume(
        State(state.clone()),
        axum::http::HeaderMap::new(),
        Json(complete_request(&root)),
    )
    .await
    .expect("matching committed marker remains replayable");
    assert_eq!(replayed, ready);
    assert_eq!(std::fs::read(packet_path(&root)).unwrap(), before);
    marker["genesis_binding"]["continuity_id"] = json!("foreign-continuity");
    write_json_atomic(&marker_path, &marker).unwrap();
    assert!(
        resume(
            State(state),
            axum::http::HeaderMap::new(),
            Json(complete_request(&root))
        )
        .await
        .is_err(),
        "resume ignored the committed foreign workstream"
    );
    assert_eq!(std::fs::read(packet_path(&root)).unwrap(), before);
}

#[tokio::test]
async fn remote_genesis_never_falls_back_to_same_named_local_marker() {
    let root = test_root("remote-no-local-fallback");
    let (state, _) = crate::routes::turn::tests::setup_state(None).await;
    let mut req = complete_request(&root);
    req.remote_binding_id = Some("unattested-remote".into());
    req.confirm = Some(true);
    let marker = root.join(".focusa-project.json");
    let bytes = b"{\"preserve\":true}";
    std::fs::write(&marker, bytes).unwrap();
    let (code, _) = remote::start_or_preview(
        State(state.clone()),
        axum::http::HeaderMap::new(),
        Json(req.clone()),
    )
    .await
    .unwrap_err();
    assert_eq!(code, StatusCode::FORBIDDEN);
    let (code, _) = commit(State(state), axum::http::HeaderMap::new(), Json(req))
        .await
        .unwrap_err();
    assert_eq!(code, StatusCode::FORBIDDEN);
    assert_eq!(std::fs::read(&marker).unwrap().as_slice(), bytes);
    assert!(!packet_path(&root).exists());
}

include!("project_genesis_status_tests.rs");

#[test]
fn remote_inventory_planner_uses_owned_export_not_request_tasks() {
    use super::remote::build_remote_staged_packet;
    let mut req = complete_request(Path::new("/ssh-only/project"));
    req.allow_task_decomposition = Some(true);
    let packet = build_remote_staged_packet(&req, None, "").unwrap();
    assert_eq!(packet["status"], "incomplete");
    assert_eq!(
        packet["task_provider_and_task_graph"]["tasks"],
        serde_json::json!([])
    );
    let export =
        r#"{"id":"owned-task","title":"Adopt existing queue","status":"open","issue_type":"task"}"#;
    let packet = build_remote_staged_packet(&req, None, export).unwrap();
    assert_eq!(packet["status"], "staged");
    assert_eq!(packet["first_workpoint_candidate"]["id"], "owned-task");
    assert!(packet["readiness_receipt"].is_null());
    assert!(build_remote_staged_packet(&req, None, "invalid export").is_err());
    assert!(build_remote_staged_packet(&req, None, &format!("{export}\n{export}")).is_err());
    let graph = r#"{"id":"parent","title":"Parent","status":"open","issue_type":"epic","priority":0}
{"id":"done","title":"Prerequisite","status":"closed","issue_type":"task"}
{"id":"b","title":"Blocked","status":"open","issue_type":"task","priority":0,"dependencies":[{"type":"blocks","depends_on_id":"missing"}]}
{"id":"a","title":"Do the work","status":"open","issue_type":"task","dependencies":[{"type":"parent-child","depends_on_id":"parent"},{"type":"blocks","depends_on_id":"done"}]}"#;
    let packet = build_remote_staged_packet(&req, None, graph).unwrap();
    assert_eq!(packet["first_workpoint_candidate"]["id"], "a");
}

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

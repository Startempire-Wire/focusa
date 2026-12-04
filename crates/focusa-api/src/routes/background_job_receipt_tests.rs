#[tokio::test]
async fn receipt_shape_handlers_preserve_running_job_until_real_durable_completion() {
    let (state, _) = crate::routes::turn::tests::setup_state(None).await;
    let path = crate::routes::events_sqlite::focusa_db_path(&state.config.data_dir);
    let conn = rusqlite::Connection::open(&path).unwrap();
    focusa_core::background_job_store::ensure_schema(&conn).unwrap();
    let running = BackgroundJobRecord {
        schema: BACKGROUND_JOB_SCHEMA.into(),
        job_id: "receipt-shape-api".into(),
        name: "synthetic receipt shape".into(),
        command: "synthetic-only-not-executed".into(),
        cwd: state.config.data_dir.clone(),
        attachment: None,
        status: BackgroundJobStatus::Running,
        failure_class: None,
        exit_code: None,
        pid: None,
        process_start_token: None,
        log_path: std::path::Path::new(&state.config.data_dir)
            .join("synthetic.log")
            .to_string_lossy()
            .to_string(),
        started_at: now_iso(),
        completed_at: None,
        output_tail: String::new(),
    };
    focusa_core::background_job_store::upsert_job(&conn, &running).unwrap();
    let mut events = state.events_tx.subscribe();
    for (status, expected_cause) in [
        ("completed", "requires completed_at and exit_code"),
        ("failed", "requires completed_at and exit_code"),
        ("queued", "newer lifecycle state"),
        ("unknown-status", "newer lifecycle state"),
    ] {
        let Json(reply) = update_job(
            State(state.clone()),
            axum::extract::Path(running.job_id.clone()),
            Json(UpdateJobBody {
                status: Some(status.into()),
                pid: None,
                process_start_token: None,
            }),
        )
        .await;
        assert!(reply.get("job").is_none(), "false update success: {reply}");
        assert!(reply.to_string().contains(expected_cause), "{reply}");
        assert_eq!(
            focusa_core::background_job_store::load_job(&conn, &running.job_id).unwrap(),
            Some(running.clone())
        );
    }
    for status in ["queued", "running", "unknown-status"] {
        let Json(reply) = complete_job(
            State(state.clone()),
            axum::extract::Path(running.job_id.clone()),
            Json(CompleteJobBody {
                exit_code: 0,
                status: Some(status.into()),
                failure_class: None,
                output_tail: "not a terminal receipt".into(),
            }),
        )
        .await;
        assert!(
            reply.get("job").is_none(),
            "false completion success: {reply}"
        );
        assert!(
            reply
                .to_string()
                .contains("nonterminal background job cannot carry completion fields")
        );
        assert_eq!(
            focusa_core::background_job_store::load_job(&conn, &running.job_id).unwrap(),
            Some(running.clone())
        );
    }
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    let Json(reply) = complete_job(
        State(state.clone()),
        axum::extract::Path(running.job_id.clone()),
        Json(CompleteJobBody {
            exit_code: 0,
            status: None,
            failure_class: None,
            output_tail: "durable terminal result".into(),
        }),
    )
    .await;
    assert_eq!(reply["status"], "completed");
    let fresh = rusqlite::Connection::open(path).unwrap();
    let saved = focusa_core::background_job_store::load_job(&fresh, &running.job_id)
        .unwrap()
        .unwrap();
    assert_eq!(saved.status, BackgroundJobStatus::Completed);
    assert_eq!(saved.exit_code, Some(0));
    assert!(saved.completed_at.is_some());
    assert_eq!(saved.output_tail, "durable terminal result");
    assert_eq!(serde_json::to_value(saved).unwrap(), reply["job"]);
    let event: Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
    assert_eq!(event, reply["completion_event"]);
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn scoped_attachment_read_matches_native_receipt_and_recovers_without_writes() {
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use focusa_core::background_job_store::{ensure_schema, load_job, upsert_job};
    use focusa_core::scoped_state::{AttachmentKey, WorkstreamKey};
    use std::fs;
    use tower::ServiceExt;

    async fn read(app: &Router, uri: &str, headers: &[(&str, &str)]) -> (StatusCode, Value) {
        let mut request = Request::builder().uri(uri);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    fn mark(root: &std::path::Path, project_id: &str) {
        fs::create_dir_all(root.join(".beads")).unwrap();
        fs::write(
            root.join(".focusa-project.json"),
            json!({
                "schema": "focusa.project.v1",
                "project_id": project_id,
                "canonical_name": "Synthetic project",
                "project_root": root,
            })
            .to_string(),
        )
        .unwrap();
    }

    fn native_scope(root: &str) -> ScopeRef {
        let identity = crate::routes::project::project_identity_payload_for_scope(
            Some(root),
            Some(root),
            None,
        );
        assert_eq!(identity["canonical"], true, "{identity}");
        serde_json::from_value(identity["project_identity"]["scope_ref"].clone()).unwrap()
    }

    let dir = tempfile::Builder::new()
        .prefix("focusa-attachment-receipt-")
        .tempdir()
        .unwrap();
    let root_path = dir.path().canonicalize().unwrap();
    let root = root_path.to_str().unwrap();
    let nested = root_path.join("independent-child");
    mark(&root_path, "synthetic-parent");
    mark(&nested, "synthetic-child");
    assert!(!root_path.join(".git").exists());
    let continuity = "synthetic-continuity";
    let attachment = AttachmentKey::new(
        WorkstreamKey::new(native_scope(root), continuity).unwrap(),
        "synthetic-instance",
        "original-worker-session",
        "synthetic-attachment",
    )
    .unwrap();
    let nested_root = nested.to_str().unwrap();
    let nested_key = WorkstreamKey::new(native_scope(nested_root), continuity)
        .unwrap()
        .storage_key();
    let key = attachment.workstream.storage_key();
    let job_path = "/v1/background-jobs/synthetic-job";
    let query = |key: &str, id: &str| format!("?workstream_key={key}&attachment_id={id}");
    let uri = format!("{job_path}{}", query(&key, &attachment.attachment_id));
    let (state, _) = crate::routes::turn::tests::setup_state(None).await;
    let db_path = crate::routes::events_sqlite::focusa_db_path(&state.config.data_dir);
    let saved = BackgroundJobRecord {
        schema: BACKGROUND_JOB_SCHEMA.into(),
        job_id: "synthetic-job".into(),
        name: "synthetic receipt".into(),
        command: "synthetic-not-executed".into(),
        cwd: root.into(),
        attachment: Some(attachment.clone()),
        status: BackgroundJobStatus::Completed,
        failure_class: None,
        exit_code: Some(0),
        pid: None,
        process_start_token: None,
        log_path: root_path.join("absent.log").display().to_string(),
        started_at: now_iso(),
        completed_at: Some(now_iso()),
        output_tail: "synthetic private job output".into(),
    };
    let db = rusqlite::Connection::open(&db_path).unwrap();
    ensure_schema(&db).unwrap();
    upsert_job(&db, &saved).unwrap();
    upsert_job(
        &db,
        &BackgroundJobRecord {
            job_id: "synthetic-unattached".into(),
            attachment: None,
            ..saved.clone()
        },
    )
    .unwrap();
    drop(db);
    let app = router().with_state(state.clone());
    let mut events = state.events_tx.subscribe();
    let headers = [
        ("x-scope-project-root", root),
        ("x-scope-continuity-id", continuity),
    ];
    let (status, expected) = read(&app, &uri, &headers).await;
    assert_eq!(status, StatusCode::OK, "{expected}");
    assert_eq!(expected["status"], "matched");
    assert_eq!(expected["attachment"], json!(attachment));
    assert_eq!(expected["workstream_key"], key);
    assert_eq!(expected["job_status"], "completed");
    assert_eq!(expected["completed_at"], json!(saved.completed_at));
    assert_eq!(expected["exit_code"], 0);
    for name in [
        "job",
        "command",
        "log_path",
        "output_tail",
        "completion_event",
    ] {
        assert!(expected.get(name).is_none(), "unexpected field {name}");
    }
    let fresh_session = [
        headers[0],
        headers[1],
        ("x-scope-session-id", "new-session"),
    ];
    assert_eq!(
        read(&app, &uri, &fresh_session).await,
        (status, expected.clone())
    );

    for (candidate, request_root, request_continuity) in [
        (uri.clone(), nested_root, continuity),
        (uri.clone(), root, "wrong-continuity"),
        (
            format!(
                "{job_path}{}",
                query(&nested_key, &attachment.attachment_id)
            ),
            root,
            continuity,
        ),
        (
            format!("{job_path}{}", query(&key, "wrong-attachment")),
            root,
            continuity,
        ),
        (
            format!(
                "/v1/background-jobs/synthetic-unattached{}",
                query(&key, &attachment.attachment_id)
            ),
            root,
            continuity,
        ),
    ] {
        assert_eq!(
            read(
                &app,
                &candidate,
                &[
                    (headers[0].0, request_root),
                    (headers[1].0, request_continuity)
                ]
            )
            .await,
            (
                StatusCode::CONFLICT,
                json!({"status":"blocked","code":"BACKGROUND_JOB_ATTACHMENT_MISMATCH"})
            )
        );
    }
    for (candidate, supplied) in [
        (uri.clone(), vec![headers[0]]),
        (uri.clone(), vec![headers[1]]),
        (uri.clone(), vec![headers[0], headers[0], headers[1]]),
        (format!("{job_path}?workstream_key={key}"), headers.to_vec()),
    ] {
        assert_eq!(
            read(&app, &candidate, &supplied).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let missing = format!(
        "/v1/background-jobs/synthetic-missing{}",
        query(&key, &attachment.attachment_id)
    );
    assert_eq!(
        read(&app, &missing, &headers).await.0,
        StatusCode::NOT_FOUND
    );

    let beads = root_path.join(".beads");
    fs::remove_dir(&beads).unwrap();
    assert_eq!(
        read(&app, &uri, &headers).await.0,
        StatusCode::PRECONDITION_FAILED
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(nested.join(".beads"), &beads).unwrap();
        assert_eq!(
            read(&app, &uri, &headers).await.0,
            StatusCode::PRECONDITION_FAILED
        );
        fs::remove_file(&beads).unwrap();
    }
    mark(&root_path, "synthetic-replacement");
    assert_eq!(
        read(&app, &uri, &headers).await.0,
        StatusCode::PRECONDITION_FAILED
    );
    mark(&root_path, "synthetic-parent");
    drop(app);
    let reopened = router().with_state(state);
    assert_eq!(read(&reopened, &uri, &headers).await, (status, expected));
    let (legacy_status, legacy) = read(&reopened, job_path, &[]).await;
    assert_eq!(legacy_status, StatusCode::OK);
    assert_eq!(legacy["status"], "ok");
    assert_eq!(legacy["job"], json!(saved));
    let db = rusqlite::Connection::open(&db_path).unwrap();
    assert_eq!(load_job(&db, &saved.job_id).unwrap(), Some(saved));
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

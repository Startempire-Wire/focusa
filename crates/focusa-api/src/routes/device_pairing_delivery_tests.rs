use super::*;
use axum::{body::Body, http::Request};
use tower::ServiceExt;

async fn call(
    app: &axum::Router,
    path: &str,
    nonce: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .uri(path)
        .method(if body.is_null() { "GET" } else { "POST" })
        .header("content-type", "application/json");
    if let Some(value) = nonce {
        request = request.header("x-focusa-mac-nonce", value);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn same_name_offers_discover_only_their_room_and_racing_status_routes_deliver_once() {
    let (state, _db) = crate::routes::turn::tests::setup_state(None).await;
    let app = router().with_state(state.clone());
    let mut rooms = Vec::new();
    for nonce in ["fixture-first", "fixture-second"] {
        let (code, created) = call(
            &app,
            "/v1/connect/room/create",
            None,
            json!({"server_url":"https://example.test", "scopes":["read"]}),
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        let id = created["room_id"].as_str().unwrap().to_owned();
        let path = format!("/v1/connect/room/{id}/mac-offer");
        let mut offer = json!({"mac_name":"Same Mac", "mac_nonce":nonce});
        assert!(!call(&app, &path, None, offer.clone()).await.0.is_success());
        offer["room_claim_secret"] = created["room_claim_secret"].clone();
        let (code, result) = call(&app, &path, None, offer).await;
        assert_eq!(code, StatusCode::OK);
        assert!(result["token"].is_null() && result["mac_nonce"].is_null());
        let (code, approved) = call(
            &app,
            &format!("/v1/connect/room/{id}/approve"),
            None,
            json!({"host":"fixture-host"}),
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        assert!(approved["token"].is_null());
        rooms.push((id, created["device_id"].clone()));
    }
    for (index, nonce) in ["fixture-first", "fixture-second"].into_iter().enumerate() {
        let (id, device) = &rooms[index];
        let (code, list) = call(&app, "/v1/connect/rooms?limit=1", Some(nonce), Value::Null).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(list["count"], 1);
        assert_eq!(list["rooms"][0]["room_id"], id.as_str());
        assert_eq!(list["rooms"][0]["device_id"], *device);
        assert_eq!(list["rooms"][0]["offer_matched"], true);
        let observation = format!(
            "/v1/device/pair/status?device_id={}",
            device.as_str().unwrap()
        );
        let (_, metadata) = call(&app, &observation, None, Value::Null).await;
        assert!(metadata["token"].is_null() && metadata["code"].is_null());
        let path = format!("/v1/connect/room/{id}/status");
        let query = format!("/v1/connect/status?connect_id={id}");
        for wrong in [None, Some("unrelated")] {
            let (code, body) = call(&app, &path, wrong, Value::Null).await;
            assert_eq!(code, StatusCode::NOT_FOUND);
            assert!(body["token"].is_null() && body["mac_nonce"].is_null());
        }
        shared_state().write().await.connect_sessions.remove(id);
        let (one, two) = tokio::join!(
            call(&app, &path, Some(nonce), Value::Null),
            call(&app, &query, Some(nonce), Value::Null)
        );
        let mut delivered = 0;
        for (code, result) in [one, two] {
            assert_eq!(code, StatusCode::OK);
            if result["token"].is_string() {
                assert_eq!(result["device_id"], *device);
                assert_eq!(result["mac_nonce"], nonce);
                assert!(result["token_expires_at"].is_string());
                delivered += 1;
            } else {
                assert_eq!(result["status"], "consumed");
            }
        }
        assert_eq!(delivered, 1);
        let (_, metadata) = call(&app, &observation, None, Value::Null).await;
        assert!(metadata["token"].is_null() && metadata["code"].is_null());
        shared_state()
            .write()
            .await
            .tokens
            .retain(|_, t| t.device_id != device.as_str().unwrap());
    }
}

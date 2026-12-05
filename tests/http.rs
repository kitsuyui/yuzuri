use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::sync::Barrier;
use tower::ServiceExt;
use yuzuri::{Store, app};

#[tokio::test]
async fn root_redirects_to_documentation() {
    let dir = TempDir::new().unwrap();
    let api = server(&dir);
    let response = api
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(response.headers()["location"], "/docs");

    let response = api
        .oneshot(Request::builder().uri("/docs").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn documentation_is_available_as_markdown_without_external_files() {
    let dir = TempDir::new().unwrap();
    let api = server(&dir);
    for path in ["/docs", "/docs/", "/docs/guide.md"] {
        let response = api
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()["content-type"],
            "text/markdown; charset=utf-8"
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let text = std::str::from_utf8(&body).unwrap();
        assert!(text.starts_with("# Yuzuri HTTP API\n"));
        assert!(text.contains("https://github.com/kitsuyui/yuzuri#readme"));
        assert!(!text.contains("## Development\n"));
        assert!(text.contains("/resources/shared-resource/leases"));
        assert!(text.contains("do not start a new\noperation"));
        assert!(text.contains("lease_inactive"));
        assert!(text.contains("Treat `lease: null` as an observation"));
        assert!(text.contains("Renew well before the confirmed expiry"));
        assert!(text.contains("Explicit release makes the resource available immediately"));
    }
}

async fn request(app: Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, json)
}
fn server(dir: &TempDir) -> Router {
    app(Store::open(dir.path().join("test.db")).unwrap())
}
async fn create(app: Router) {
    assert_eq!(
        request(app, "POST", "/resources", json!({"id":"shared"}))
            .await
            .0,
        StatusCode::CREATED
    );
}
async fn acquire(app: Router, holder: &str, ttl: u64) -> (StatusCode, Value) {
    request(
        app,
        "POST",
        "/resources/shared/leases",
        json!({"holder":holder,"ttl_seconds":ttl}),
    )
    .await
}

#[tokio::test]
async fn lifecycle_is_durable_and_secrets_are_not_listed() {
    let dir = TempDir::new().unwrap();
    let api = server(&dir);
    create(api.clone()).await;
    let (status, grant) = acquire(api.clone(), "one", 60).await;
    assert_eq!(status, StatusCode::CREATED);
    let lease = grant["lease_id"].as_str().unwrap();
    let (status, busy) = acquire(server(&dir), "two", 60).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(busy["holder"], "one");
    assert!(busy.get("lease_id").is_none());
    let (_, listed) = request(server(&dir), "GET", "/resources", Value::Null).await;
    assert_eq!(listed[0]["lease"]["holder"], "one");
    assert!(!listed.to_string().contains(lease));
    let renew = format!("/resources/shared/leases/{lease}/renew");
    let (status, renewed) = request(api.clone(), "POST", &renew, json!({"ttl_seconds":120})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(renewed["expires_at_ms"].as_i64().unwrap() > grant["expires_at_ms"].as_i64().unwrap());
    let release = format!("/resources/shared/leases/{lease}");
    assert_eq!(
        request(api.clone(), "DELETE", &release, Value::Null)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(api.clone(), "DELETE", &release, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(acquire(api, "two", 60).await.0, StatusCode::CREATED);
}

#[tokio::test]
async fn expired_lease_cannot_renew_or_release_its_successor() {
    let dir = TempDir::new().unwrap();
    let api = server(&dir);
    create(api.clone()).await;
    let (_, old) = acquire(api.clone(), "one", 1).await;
    let id = old["lease_id"].as_str().unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let renew = format!("/resources/shared/leases/{id}/renew");
    assert_eq!(
        request(api.clone(), "POST", &renew, json!({"ttl_seconds":60}))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(acquire(api.clone(), "two", 60).await.0, StatusCode::CREATED);
    let release = format!("/resources/shared/leases/{id}");
    assert_eq!(
        request(api.clone(), "DELETE", &release, Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (_, current) = request(api, "GET", "/resources/shared", Value::Null).await;
    assert_eq!(current["lease"]["holder"], "two");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_acquisitions_across_connections_have_one_winner() {
    let dir = TempDir::new().unwrap();
    let api = server(&dir);
    create(api.clone()).await;
    let other = server(&dir);
    let gate = Arc::new(Barrier::new(3));
    let g1 = gate.clone();
    let first = tokio::spawn(async move {
        g1.wait().await;
        acquire(api, "one", 60).await.0
    });
    let g2 = gate.clone();
    let second = tokio::spawn(async move {
        g2.wait().await;
        acquire(other, "two", 60).await.0
    });
    gate.wait().await;
    let statuses = [first.await.unwrap(), second.await.unwrap()];
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CREATED)
            .count(),
        1
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CONFLICT)
            .count(),
        1
    );
}

#[tokio::test]
async fn rejects_bad_inputs_and_unknown_resources() {
    let dir = TempDir::new().unwrap();
    let api = server(&dir);
    assert_eq!(
        request(api.clone(), "POST", "/resources", json!({"id":"a/b"}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        acquire(api.clone(), "one", 60).await.0,
        StatusCode::NOT_FOUND
    );
    create(api.clone()).await;
    assert_eq!(
        acquire(api.clone(), "one", 0).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        acquire(api.clone(), "one", 86401).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(acquire(api, "  ", 60).await.0, StatusCode::BAD_REQUEST);
}

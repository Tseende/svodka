use super::*;
use std::sync::atomic::AtomicUsize;

#[tokio::test]
async fn local_model_discovery_generation_and_route_changes() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let cloud_alias = Arc::new(AtomicBool::new(false));
    let remote = cloud_alias.clone();
    let mock = Router::new()
        .route("/api/tags", get(|| async { Json(json!({"models":[
            {"name":"demo:8b","capabilities":["completion"]},
            {"name":"alias","remote_host":"https://ollama.com"},
            {"name":"test:cloud"}, {"name":"embed","capabilities":["embedding"]}
        ]})) }))
        .route("/api/show", post(move |headers: axum::http::HeaderMap, Json(body):Json<Value>| async move {
            assert!(!headers.contains_key("authorization"));
            assert_eq!(body, json!({"model":"demo:8b"}));
            let mut info = json!({"model_info":{"general.architecture":"llama"},"capabilities":["completion"]});
            if remote.load(Ordering::SeqCst) {
                info["remote_model"] = json!("upstream");
            }
            Json(info)
        }))
        .route("/api/chat", post(move |headers: axum::http::HeaderMap, Json(body):Json<Value>| async move {
            assert!(!headers.contains_key("authorization"));
            assert_eq!(body["model"],"demo:8b");
            assert_eq!(body["stream"],false);
            assert_eq!(body["truncate"],false);
            assert!(body["messages"].to_string().contains("договор"));
            seen.fetch_add(1,Ordering::SeqCst);
            Json(json!({"done":true,"done_reason":"stop","message":{"content":"Иван отправит договор."}}))
        }));
    let (_, address) = serve_router(mock).await;
    let data = tempfile::tempdir().unwrap();
    let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
    let list = client
        .post(format!("{url}/api/ollama/models"))
        .json(&json!({"url":address}));
    assert_eq!(
        list.try_clone().unwrap().send().await.unwrap().status(),
        401
    );
    let response: Value = list
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response["models"], json!(["demo:8b"]));
    let save = |changes: Value| {
        client
            .put(format!("{url}/api/settings"))
            .bearer_auth("test-token")
            .json(&changes)
    };
    let snapshot: Value = save(
        json!({"text_provider":"ollama","ollama_url":address,"ollama_model":"demo:8b",
        "deepseek_api_key":"test-key","openrouter_api_key":"test-key"}),
    )
    .send()
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    let route = &snapshot["settings"]["analysis_route"];
    assert_eq!(route["endpoint"], format!("{address}/api/chat"));
    assert_eq!(route, &snapshot["settings"]["chat_route"]);
    assert_eq!(route["provider"], "ollama");
    assert_eq!(snapshot["settings"]["chat_model"], "demo:8b");
    let restored = settings::Settings::open(data.path())
        .unwrap()
        .config()
        .unwrap();
    assert_eq!(restored.provider.cleanup_model, "demo:8b");
    assert_eq!(restored.provider.ollama_url, address);
    assert!(restored.model(Some("other")).is_err());
    let report = || {
        client
            .post(format!("{url}/api/analyze_text"))
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("text", "Иван отправит договор.")
                    .text("analysis_type", "Custom--3")
                    .text("confirmed_text_route", route.to_string()),
            )
    };
    let response: Value = report().send().await.unwrap().json().await.unwrap();
    assert_eq!(response["analysis"], "Иван отправит договор.", "{response}");
    assert_eq!(response["metadata"]["text_route"], *route);
    assert_eq!(
        providers::cleanup_transcript(&restored.provider, "договор")
            .await
            .unwrap(),
        "Иван отправит договор."
    );
    assert!(
        providers::chat(&restored.provider, None, "договор", &[], "Кто?", "demo:8b")
            .await
            .is_ok()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    cloud_alias.store(true, Ordering::SeqCst);
    assert!(report().send().await.unwrap().status().is_server_error());
    assert!(!save(json!({"ollama_url":"http://example.org"}))
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    assert!(!save(json!({"ollama_model":"demo:cloud"}))
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    assert!(save(json!({"ollama_url":"http://localhost:11435"}))
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    assert_eq!(report().send().await.unwrap().status(), 409);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

use super::*;
use reqwest::{multipart, Client};
use std::future::Future;

fn runtime(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(test);
}

async fn serve(data: &Path, ffmpeg: PathBuf, ort: Option<PathBuf>) -> (Client, String) {
    let router = router(data, ffmpeg, ort, "nemo-speech".into(), "test-token", Default::default()).unwrap();
    serve_router(router).await
}

async fn serve_router(router: Router) -> (Client, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .unwrap();
    (client, url)
}

#[test]
fn audio_job_returns_the_original_error_and_can_be_polled_again() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        let endpoint = format!("{url}/api/analyze_audio/jobs");
        let start = client
            .post(&endpoint)
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("transcription_mode", "invalid-mode")
                    .part(
                        "file",
                        multipart::Part::bytes(vec![0]).file_name("sample.wav"),
                    ),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(start.status(), 202);
        let job: Value = start.json().await.unwrap();
        let status_url = format!("{endpoint}/{}", job["job_id"].as_str().unwrap());
        assert_eq!(client.get(&status_url).send().await.unwrap().status(), 401);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        for _ in 0..2 {
            loop {
                let response = client
                    .get(&status_url)
                    .bearer_auth("test-token")
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.headers()["cache-control"], "no-store");
                if response.status() == 202 {
                    assert!(std::time::Instant::now() < deadline);
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    continue;
                }
                assert_eq!(response.status(), 400);
                let body: Value = response.json().await.unwrap();
                assert_eq!(body["detail"], "Invalid transcription mode");
                assert_eq!(body["progress"]["phase"], "preparing");
                assert!(body["progress"]["speakers"].is_null());
                break;
            }
        }
    });
}

#[test]
fn report_template_preserves_markdown_whitespace() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        let endpoint = format!("{url}/api/report-templates");
        let prompt = "    Код с отступом\n\n## Итоги\n- Пункт\n";

        let saved = client
            .post(&endpoint)
            .bearer_auth("test-token")
            .json(&json!({"name":"Итоги встречи","prompt":prompt}))
            .send()
            .await
            .unwrap();
        assert_eq!(saved.status(), 201);
        let saved: Value = saved.json().await.unwrap();
        assert_eq!(saved["template"]["prompt"], prompt);

        let listed = client
            .get(&endpoint)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let listed: Value = listed.json().await.unwrap();
        let templates = listed["templates"].as_array().unwrap();
        assert!(templates.contains(&saved["template"]));
        let screening = templates.iter().find(|row| row["id"] == -12).unwrap();
        assert!(screening["prompt"].as_str().unwrap().starts_with("Ты помощник рекрутера."));
        client.post(format!("{url}/api/save_analysis")).bearer_auth("test-token")
            .multipart(multipart::Form::new()
                .text("analysis_type", "Custom--12")
                .text("length_mode", "Medium")
                .text("analysis_result", "Итоги встречи"))
            .send().await.unwrap().error_for_status().unwrap();
        let builtin = templates.iter().find(|t| t["name"] == "Произвольный").unwrap();
        let id = builtin["id"].as_i64().unwrap();
        let row = format!("{endpoint}/{id}");
        client.put(&row).bearer_auth("test-token")
            .json(&json!({"name":"Мой шаблон","prompt":prompt})).send().await.unwrap().error_for_status().unwrap();
        let types: Value = client.get(format!("{url}/api/types")).bearer_auth("test-token")
            .send().await.unwrap().json().await.unwrap();
        assert_eq!(types["types"]["Arbitrary"], "Мой шаблон");
        assert_eq!(client.delete(row).bearer_auth("test-token").send().await.unwrap().status(), 204);
        let db = Store::new(data.path().join("analysis_history.db"));
        db.init().unwrap();
        assert!(db.get_template(id).unwrap().is_none());
    });
}

#[test]
fn desktop_http_contract_and_persisted_history() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        assert_eq!(
            client
                .get(format!("{url}/api/health"))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        let preflight = client
            .request(Method::OPTIONS, format!("{url}/api/health"))
            .header("Origin", "tauri://localhost")
            .header("Access-Control-Request-Method", "GET")
            .header("Access-Control-Request-Headers", "authorization")
            .send()
            .await
            .unwrap();
        assert_eq!(
            preflight.headers()["access-control-allow-origin"],
            "tauri://localhost"
        );
        let route = |method, path: &str| {
            client
                .request(method, format!("{url}/api/{path}"))
                .bearer_auth("test-token")
        };
        assert_eq!(
            route(Method::GET, "calendar/settings")
                .send()
                .await
                .unwrap()
                .status(),
            404
        );

        let health: Value = route(Method::GET, "health")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(health["service"], "openspeek");

        let settings = route(Method::PUT, "settings")
            .json(&json!({"deepseek_api_key":"test-key","analysis_reasoning":"low"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(settings["settings"]["analysis_reasoning"], "low");
        assert_eq!(settings["settings"]["deepseek_key_masked"], "••••••••");
        assert!(!settings.to_string().contains("test-key"));
        let saved = route(Method::POST, "save_analysis")
            .multipart(
                multipart::Form::new()
                    .text("analysis_type", "OneOnOne")
                    .text("length_mode", "Medium")
                    .text("analysis_result", "Обсудили итоги встречи")
                    .text("transcription", "Русский текст")
                    .text("segments", r#"[{"start_ms":1234,"end_ms":2567,"channel":0,"text":"Русский текст"},{"start_ms":1567,"end_ms":3600,"channel":0,"text":"Тестоград-Банк"}]"#),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(saved["segments_saved"], true);
        let id = saved["id"].as_i64().unwrap();
        let db = Store::new(data.path().join("analysis_history.db"));
        assert_eq!(db.get_segments(id).unwrap()[0].start_ms, 1234);
        assert!(db.save_chat_exchange(id, "Что решили?", "Согласовали план", "deepseek-chat").unwrap());
        let path = format!("history/{id}");
        let search: Value = route(Method::GET, "history/search")
            .query(&[("q", "тестоград-бан")])
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(search["results"][0]["segment_idx"], 1);
        assert_eq!(search["results"][0]["start_ms"], 1567);
        let segments: Value = route(Method::GET, &format!("{path}/segments"))
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(segments["segments"][1][0], search["results"][0]["segment_idx"]);
        assert_eq!(segments["segments"][1][1]["text"], "Тестоград-Банк");
        let stats: Value = route(Method::GET, &format!("{path}/stats"))
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(stats["stats"]["participants"][0]["speaker"], "Микрофон");
        assert_eq!(stats["stats"]["labelled_speech_ms"], 2366);
        let glossary = json!({"entries":[{"correct":"Тестоград-Банк","wrong":["Тестоград банк"]}]});
        let saved_glossary: Value = route(Method::PUT, "glossary")
            .json(&glossary)
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(saved_glossary["entries"], glossary["entries"]);
        let conflicting = route(Method::PUT, "glossary")
            .json(&json!({"entries":[
                {"correct":"Тестоград-Банк","wrong":["Тестоград банк"]},
                {"correct":"Тестоград","wrong":["тестоград   банк"]}
            ]}))
            .send().await.unwrap();
        assert!(conflicting.status().is_client_error());
        let renamed = route(Method::PATCH, &path)
            .json(&json!({"title":"Новая встреча"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(renamed["title"], "Новая встреча");

        let (_, new_url) = serve(data.path(), "ffmpeg".into(), None).await;
        let stored_glossary: Value = client.get(format!("{new_url}/api/glossary"))
            .bearer_auth("test-token")
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(stored_glossary["entries"], glossary["entries"]);
        let history: Value = client
            .get(format!("{new_url}/api/history"))
            .query(&[("q", "НОВАЯ")])
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(history["history"][0]["id"], id);
        let detail = client.get(format!("{new_url}/api/history/{id}"))
            .bearer_auth("test-token").send().await.unwrap()
            .error_for_status().unwrap().json::<Value>().await.unwrap();
        assert_eq!(detail["analysis"]["subtitle_timing"], "exact");
        let chat = client.get(format!("{new_url}/api/analyses/{id}/chat"))
            .bearer_auth("test-token").send().await.unwrap()
            .error_for_status().unwrap().json::<Value>().await.unwrap();
        assert!(chat["messages"][0]["model_used"].is_null());
        assert_eq!(chat["messages"][1]["model_used"], "deepseek-chat");
        let reopened: Value = client
            .get(format!("{new_url}/api/settings"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reopened["settings"]["analysis_reasoning"], "low");
    });
}

#[test]
fn history_preserves_text_source_without_inferred_subtitles() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        let source = "[00:00:00] Начало встречи";
        let saved: Value = client.post(format!("{url}/api/save_analysis"))
            .bearer_auth("test-token")
            .multipart(multipart::Form::new()
                .text("analysis_type", "OneOnOne")
                .text("length_mode", "Medium")
                .text("analysis_result", "Отчёт")
                .text("source_kind", "text")
                .text("transcription", source))
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        let id = saved["id"].as_i64().unwrap();
        let detail: Value = client.get(format!("{url}/api/history/{id}"))
            .bearer_auth("test-token")
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(detail["analysis"]["source_kind"], "text");
        assert_eq!(detail["analysis"]["transcription"], source);
        assert_eq!(detail["analysis"]["subtitle_timing"], "unavailable");
    });
}

#[cfg(feature = "asr-e2e")]
mod gigaam;

#[test]
fn standalone_transcription_is_searchable_and_accepts_a_report_on_the_same_record() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        let request = |method, path: &str| {
            client.request(method, format!("{url}/api/{path}")).bearer_auth("test-token")
        };
        let saved: Value = request(Method::POST, "save_analysis")
            .multipart(multipart::Form::new()
                .text("analysis_type", "Arbitrary")
                .text("length_mode", "Medium")
                .text("analysis_result", "")
                .text("original_filename", "voice.ogg")
                .text("transcription_partial", "true")
                .text("transcription", "Согласовали релиз.")
                .text("segments", r#"[{"start_ms":1200,"end_ms":3100,"text":"Согласовали релиз."}]"#))
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        let id = saved["id"].as_i64().unwrap();
        assert_eq!(saved["segments_saved"], true);
        let path = format!("history/{id}");
        let renamed = request(Method::PATCH, &path)
            .json(&json!({"title":"Голосовое о релизе"}))
            .send().await.unwrap();
        assert!(renamed.status().is_success());

        let reopened: Value = request(Method::GET, &path).send().await.unwrap().json().await.unwrap();
        assert_eq!(reopened["analysis"]["transcription_partial"], 1);
        assert_eq!(reopened["analysis"]["analysis_result"], "");
        assert_eq!(reopened["analysis"]["subtitle_timing"], "exact");
        let matches: Value = request(Method::GET, "history/search")
            .query(&[("q", "релиз")]).send().await.unwrap().json().await.unwrap();
        assert_eq!(matches["results"][0]["analysis_id"], id);
        assert_eq!(matches["results"][0]["start_ms"], 1200);

        let completed: Value = request(Method::POST, "save_analysis")
            .multipart(multipart::Form::new()
                .text("transcript_id", id.to_string())
                .text("analysis_type", "Arbitrary")
                .text("length_mode", "Medium")
                .text("analysis_result", "Отчёт о релизе."))
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(completed["id"], id);
        let history: Value = request(Method::GET, "history").send().await.unwrap().json().await.unwrap();
        assert_eq!(history["history"].as_array().unwrap().len(), 1);
        assert_eq!(history["history"][0]["title"], "Голосовое о релизе");
        let report: Value = request(Method::GET, &path).send().await.unwrap().json().await.unwrap();
        assert_eq!(report["analysis"]["transcription_partial"], 1);
        assert_eq!(report["analysis"]["analysis_result"], "Отчёт о релизе.");
        assert_eq!(report["analysis"]["transcription"], "Согласовали релиз.");
        assert_eq!(report["analysis"]["subtitle_timing"], "exact");
    });
}

use super::{CallError, ChatMessage, Response, TextRoute};
use reqwest::{Client, Url};
use serde_json::{json, Value};
use std::time::Duration;

pub(crate) const DEFAULT_URL: &str = "http://127.0.0.1:11434";
const BAD_URL: &str = "Укажите локальный адрес Ollama, например http://127.0.0.1:11434.";
const OFFLINE: &str = "Нет связи с Ollama. Запустите её и проверьте адрес.";
const MISSING: &str = "Локальная модель недоступна. Проверьте список моделей Ollama в настройках.";

pub(crate) fn base_url(input: &str) -> Result<String, String> {
    let url = Url::parse(input.trim()).map_err(|_| BAD_URL)?;
    if url.scheme() != "http"
        || url.path() != "/"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err(BAD_URL.into());
    }
    // Never resolve a user-supplied hostname or inherit a proxy for meeting data.
    let host = match url.host_str() {
        Some("localhost" | "127.0.0.1") => "127.0.0.1",
        Some("[::1]") => "[::1]",
        _ => return Err(BAD_URL.into()),
    };
    Ok(format!(
        "http://{host}:{}",
        url.port_or_known_default().unwrap_or(80)
    ))
}

pub(crate) fn valid_model(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.len() <= 120
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/._:-".contains(&c))
        && !name.contains("..")
        && !lower.starts_with("sk-")
        && !lower.ends_with(":cloud")
        && !lower.ends_with("-cloud")
}

fn remote(info: &Value) -> bool {
    ["remote_model", "remote_host"]
        .iter()
        .any(|key| info[*key].as_str().is_some_and(|s| !s.is_empty()))
}

fn supports_text(info: &Value) -> bool {
    info["capabilities"]
        .as_array()
        .is_none_or(|items| items.iter().any(|v| v == "completion"))
}

fn client() -> Result<Client, String> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| OFFLINE.into())
}

pub(crate) async fn models(input: &str) -> Result<Vec<String>, String> {
    let url = base_url(input)?;
    let result = client()?
        .get(format!("{url}/api/tags"))
        .send()
        .await
        .map_err(|_| OFFLINE)?;
    if !result.status().is_success() {
        return Err(OFFLINE.into());
    }
    let data: Value = result.json().await.map_err(|_| OFFLINE)?;
    let mut names: Vec<_> = data["models"]
        .as_array()
        .ok_or(OFFLINE)?
        .iter()
        .filter(|item| !remote(item) && supports_text(item))
        .filter_map(|item| item["name"].as_str().or_else(|| item["model"].as_str()))
        .filter(|name| valid_model(name))
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

pub(super) async fn chat(
    route: TextRoute,
    messages: &[ChatMessage],
    temperature: f64,
    tokens: u32,
    timeout: u64,
) -> Result<Option<Response>, CallError> {
    let client = client().map_err(CallError::Unavailable)?;
    let base = route
        .endpoint
        .strip_suffix("/api/chat")
        .ok_or(CallError::Other)?;
    // Recheck the tag before each prompt. A local alias can be replaced by a cloud model.
    let check = client
        .post(format!("{base}/api/show"))
        .json(&json!({"model":route.model}))
        .send()
        .await
        .map_err(|_| CallError::Unavailable(OFFLINE.into()))?;
    if !check.status().is_success() {
        return Err(CallError::Unavailable(MISSING.into()));
    }
    let info: Value = check
        .json()
        .await
        .map_err(|_| CallError::Unavailable(MISSING.into()))?;
    if remote(&info)
        || !info["model_info"]
            .as_object()
            .is_some_and(|m| !m.is_empty())
    {
        return Err(CallError::Unavailable(MISSING.into()));
    }
    if !supports_text(&info) {
        return Err(CallError::Unavailable(
            "Выберите в Ollama модель, которая умеет генерировать текст.".into(),
        ));
    }
    let response = client
        .post(&route.endpoint)
        .timeout(Duration::from_secs(timeout))
        .json(&json!({
            "model":route.model, "messages":messages, "stream":false, "truncate":false,
            "options":{"temperature":temperature, "num_predict":tokens}
        }))
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                CallError::Timeout
            } else {
                CallError::Unavailable(OFFLINE.into())
            }
        })?;
    if !response.status().is_success() {
        return Err(CallError::Unavailable(
            match response.status().as_u16() {
                404 => MISSING,
                400 | 413 => {
                    "Ollama отклонила запрос. Проверьте размер контекста модели и длину текста."
                }
                _ => "Ollama не смогла выполнить запрос. Проверьте модель и доступную память.",
            }
            .into(),
        ));
    }
    let data: Value = response.json().await.map_err(|_| CallError::Other)?;
    if data["done"] != true || remote(&data) {
        return Err(CallError::Other);
    }
    Ok(Some(Response {
        route,
        content: data["message"]["content"]
            .as_str()
            .ok_or(CallError::Other)?
            .to_owned(),
        finish: data["done_reason"].as_str().map(str::to_owned),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{self, ProviderSettings};

    #[test]
    fn loopback_only_and_no_cloud_tags() {
        assert_eq!(base_url("http://localhost:11434/").unwrap(), DEFAULT_URL);
        assert_eq!(
            base_url("http://[::1]:11435").unwrap(),
            "http://[::1]:11435"
        );
        for bad in [
            "https://ollama.com",
            "http://192.168.1.1:11434",
            "http://localhost.example",
            "http://key@127.0.0.1",
            "http://localhost/api",
            "http://127.0.0.1?key=x",
            "http://[::ffff:192.168.1.1]",
            "file:///tmp/test",
            "http://localhost:0",
        ] {
            assert!(base_url(bad).is_err(), "{bad}");
        }
        for bad in [
            "",
            "model:cloud",
            "qwen:480b-cloud",
            "qwen@cloud",
            "../other",
            "a\nb",
            "a'",
        ] {
            assert!(!valid_model(bad), "{bad}");
        }
        assert!(valid_model("library/llama3.1:8b-instruct-q4_K_M"));
    }

    #[tokio::test]
    #[ignore = "Requires a running local Ollama server and an installed text model"]
    async fn live_ollama() {
        let url = std::env::var("SVODKA_TEST_OLLAMA_URL").unwrap();
        let model = std::env::var("SVODKA_TEST_OLLAMA_MODEL").unwrap();
        assert!(models(&url).await.unwrap().contains(&model));
        let settings = ProviderSettings {
            text_provider: "ollama".into(),
            ollama_url: url,
            ollama_model: model.clone(),
            cleanup_model: model.clone(),
            ..Default::default()
        };
        let text = "[1] Ирина: Решили отправить договор в пятницу.\n[2] Иван: Я отправлю договор.";
        let report = providers::report(
            &settings,
            text,
            "Custom-1",
            "Short",
            &model,
            Some("Напиши на русском решение, ответственного и срок в одном предложении."),
        )
        .await
        .unwrap();
        println!("Report: {}", report.content);
        let chat = providers::chat(
            &settings,
            Some(text),
            &report.content,
            &[],
            "Кто отправит договор?",
            &model,
        )
        .await
        .unwrap();
        println!("Chat: {}", chat.content);
        let cleanup = providers::cleanup_transcript(&settings, text)
            .await
            .unwrap();
        println!("Cleanup: {cleanup}");
        assert!(report.content.contains("пятниц"));
        assert!(chat.content.contains("Иван"));
        assert!(cleanup.contains("[1]") && cleanup.contains("[2]"));
    }
}

//! Неофициальный доступ к «Моей музыке» VK по токену, который пользователь получает сам.
//! Официального API для музыки у сторонних приложений нет: всё это может перестать работать
//! в любой момент, а использование токена от «чужого» клиента нарушает правила VK.

use crate::config::Vk;
use crate::hls;
use crate::source::{Track, TrackSrc};
use serde::Deserialize;
use std::time::Duration;

const API: &str = "https://api.vk.com/method/";
const VERSION: &str = "5.131";

#[derive(Deserialize)]
struct ApiErr {
    error_code: i64,
    error_msg: String,
}

#[derive(Deserialize)]
struct Item {
    id: i64,
    owner_id: i64,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    url: String,
    #[serde(default)]
    access_key: Option<String>,
}

#[derive(Deserialize)]
struct ListResp {
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Envelope<T> {
    response: Option<T>,
    error: Option<ApiErr>,
}

pub fn agent(user_agent: &str) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(user_agent)
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build()
}

fn call<T: for<'de> Deserialize<'de>>(agent: &ureq::Agent, cfg: &Vk, method: &str, params: &[(&str, &str)]) -> Result<T, String> {
    if cfg.token.trim().is_empty() {
        return Err("Нет токена VK: скопируй его, затем ПКМ - Обновить токен VK".into());
    }
    let mut req = agent.get(&format!("{API}{method}")).query("access_token", cfg.token.trim()).query("v", VERSION);
    for (k, v) in params {
        req = req.query(k, v);
    }
    let body = req.call().map_err(|e| format!("VK: {e}"))?.into_string().map_err(|e| format!("VK: {e}"))?;
    parse_envelope(&body)
}

fn parse_envelope<T: for<'de> Deserialize<'de>>(body: &str) -> Result<T, String> {
    let env: Envelope<T> = serde_json::from_str(body).map_err(|e| format!("VK: непонятный ответ ({e})"))?;
    if let Some(e) = env.error {
        if e.error_code == 5 {
            return Err("Токен VK устарел: скопируй новый, затем ПКМ - Обновить токен VK".into());
        }
        return Err(format!("VK: ошибка {} - {}", e.error_code, e.error_msg));
    }
    env.response.ok_or_else(|| "VK: пустой ответ".to_string())
}

fn track_id(i: &Item) -> String {
    match &i.access_key {
        Some(k) if !k.is_empty() => format!("{}_{}_{}", i.owner_id, i.id, k),
        _ => format!("{}_{}", i.owner_id, i.id),
    }
}

fn to_track(i: Item) -> Track {
    Track { title: i.title.clone(), artist: i.artist.clone(), dur: i.duration, src: TrackSrc::Vk(track_id(&i)) }
}

/// Список треков (только метаданные, ссылки берутся перед воспроизведением - они быстро протухают).
pub fn list(agent: &ureq::Agent, cfg: &Vk) -> Result<Vec<Track>, String> {
    let max = cfg.max_tracks.clamp(1, 2000);
    let mut out = Vec::new();
    while out.len() < max {
        let count = (max - out.len()).min(100).to_string();
        let offset = out.len().to_string();
        let mut params = vec![("count", count.as_str()), ("offset", offset.as_str())];
        if !cfg.owner_id.trim().is_empty() {
            params.push(("owner_id", cfg.owner_id.trim()));
        }
        let page: ListResp = call(agent, cfg, "audio.get", &params)?;
        let n = page.items.len();
        out.extend(page.items.into_iter().map(to_track));
        if n < 100 {
            break;
        }
    }
    Ok(out)
}

pub fn fresh_url(agent: &ureq::Agent, cfg: &Vk, id: &str) -> Result<String, String> {
    let items: Vec<Item> = call(agent, cfg, "audio.getById", &[("audios", id)])?;
    let url = items.into_iter().next().map(|i| i.url).unwrap_or_default();
    if url.is_empty() {
        return Err("VK не отдал ссылку на трек (трек недоступен или у токена нет прав на аудио)".into());
    }
    Ok(url)
}

/// Скачивает трек целиком: HLS (m3u8) или обычный mp3.
pub fn fetch_audio(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    if url.contains(".m3u8") {
        hls::download(agent, url)
    } else {
        hls::http_get(agent, url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list() {
        let j = r#"{"response":{"count":2,"items":[
            {"id":1,"owner_id":-5,"artist":"A","title":"T","duration":200,"url":"https://x/index.m3u8","access_key":"k"},
            {"id":2,"owner_id":7,"artist":"B","title":"U","duration":10}]}}"#;
        let r: ListResp = parse_envelope(j).unwrap();
        let t: Vec<Track> = r.items.into_iter().map(to_track).collect();
        assert_eq!(t.len(), 2);
        assert!(matches!(&t[0].src, TrackSrc::Vk(id) if id == "-5_1_k"));
        assert!(matches!(&t[1].src, TrackSrc::Vk(id) if id == "7_2"));
    }

    #[test]
    fn expired_token_has_hint() {
        let j = r#"{"error":{"error_code":5,"error_msg":"User authorization failed"}}"#;
        let e = parse_envelope::<ListResp>(j).err().unwrap();
        assert!(e.contains("Обновить токен"));
    }

    #[test]
    fn api_error_is_readable() {
        let j = r#"{"error":{"error_code":15,"error_msg":"Access denied"}}"#;
        let e = parse_envelope::<ListResp>(j).err().unwrap();
        assert!(e.contains("15") && e.contains("Access denied"));
    }
}

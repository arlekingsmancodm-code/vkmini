//! Конфиг (%APPDATA%\VKMini\config.json) и подбор темы по игре.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

pub const THEMES: [&str; 3] = ["glass", "tape", "neon"];

pub fn theme_label(key: &str) -> &'static str {
    match key {
        "tape" => "Старый магнитофон",
        "neon" => "Неон",
        _ => "Стекло",
    }
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Rule {
    pub exe: Vec<String>,
    pub title: Vec<String>,
    pub theme: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Vk {
    /// Токен доступа, который ты получаешь сам (в проект не зашит).
    pub token: String,
    /// Когда токен истечёт (unix-время, секунды); 0 - неизвестно.
    pub token_expires_at: u64,
    pub user_agent: String,
    /// Сколько треков из «Моей музыки» подгружать (экономит память).
    pub max_tracks: usize,
    /// Чья музыка (по умолчанию - владелец токена).
    pub owner_id: String,
}

impl Default for Vk {
    fn default() -> Self {
        Vk {
            token: String::new(),
            token_expires_at: 0,
            user_agent: "KateMobileAndroid/56 lite-460 (Android 4.4.2; SDK 19; x86; unknown Android SDK built for x86; en)".into(),
            max_tracks: 300,
            owner_id: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub theme: String,
    pub auto_theme: bool,
    /// Непрозрачность фона: 0.20 = фон на 80% прозрачный.
    pub body_alpha: f32,
    pub scale: f32,
    pub pos: Option<(i32, i32)>,
    pub volume: f32,
    /// "vk" или "folder"
    pub source: String,
    pub folder: String,
    pub autoplay: bool,
    pub vk: Vk,
    pub rules: Vec<Rule>,
    /// Roblox: id игры (place id) -> тема.
    pub roblox_places: HashMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            theme: "glass".into(),
            auto_theme: true,
            body_alpha: 0.20,
            scale: 1.0,
            pos: None,
            volume: 0.7,
            source: "vk".into(),
            folder: String::new(),
            autoplay: false,
            vk: Vk::default(),
            rules: vec![Rule {
                exe: vec![],
                title: vec!["night runners".into(), "nightrunners".into(), "night-runners".into()],
                theme: "tape".into(),
            }],
            roblox_places: HashMap::new(),
        }
    }
}

pub fn config_path() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))
    };
    base.unwrap_or_else(|| PathBuf::from(".")).join("VKMini").join("config.json")
}

impl Config {
    pub fn load() -> Config {
        let mut cfg: Config = std::fs::read_to_string(config_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if !THEMES.contains(&cfg.theme.as_str()) {
            cfg.theme = "glass".into();
        }
        cfg.body_alpha = cfg.body_alpha.clamp(0.05, 1.0);
        cfg.scale = cfg.scale.clamp(0.5, 3.0);
        cfg.volume = cfg.volume.clamp(0.0, 1.0);
        cfg
    }

    pub fn save(&self) {
        let p = config_path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, s);
        }
    }
}

pub struct ParsedToken {
    pub token: String,
    pub expires_in: Option<u64>,
}

/// Достаёт токен из того, что скопировал пользователь: сам токен, строку `access_token=...&expires_in=...`
/// или адрес целиком (`...#access_token=...&expires_in=...&user_id=...`).
pub fn parse_token(text: &str) -> Option<ParsedToken> {
    let t = text.trim().trim_matches(|c| c == '"' || c == '\'' || c == '`');
    let body = if let Some(i) = t.find("access_token=") {
        &t[i + "access_token=".len()..]
    } else if let Some(i) = t.find("vk1.") {
        &t[i..]
    } else {
        t
    };
    let token: String = body.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).collect();
    if token.len() < 20 {
        return None;
    }
    let expires_in = t
        .find("expires_in=")
        .and_then(|i| t[i + "expires_in=".len()..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok());
    Some(ParsedToken { token, expires_in })
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Тема для активного окна или None, если правил нет.
pub fn pick_theme(cfg: &Config, exe: &str, title: &str, place: Option<&str>) -> Option<String> {
    let (e, t) = (exe.to_lowercase(), title.to_lowercase());
    if let Some(p) = place {
        if let Some(th) = cfg.roblox_places.get(p) {
            if THEMES.contains(&th.as_str()) {
                return Some(th.clone());
            }
        }
    }
    for r in &cfg.rules {
        if !THEMES.contains(&r.theme.as_str()) {
            continue;
        }
        let by_exe = r.exe.iter().any(|x| !x.is_empty() && e.contains(&x.to_lowercase()));
        let by_title = r.title.iter().any(|x| !x.is_empty() && t.contains(&x.to_lowercase()));
        if by_exe || by_title {
            return Some(r.theme.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_runners_by_title() {
        let c = Config::default();
        assert_eq!(pick_theme(&c, "game.exe", "Night Runners", None).as_deref(), Some("tape"));
        assert_eq!(pick_theme(&c, "game.exe", "Something else", None), None);
    }

    #[test]
    fn roblox_place_wins() {
        let mut c = Config::default();
        c.roblox_places.insert("123".into(), "neon".into());
        assert_eq!(pick_theme(&c, "RobloxPlayerBeta.exe", "Roblox", Some("123")).as_deref(), Some("neon"));
        assert_eq!(pick_theme(&c, "RobloxPlayerBeta.exe", "Roblox", Some("999")), None);
    }

    #[test]
    fn exe_rule() {
        let mut c = Config::default();
        c.rules.push(Rule { exe: vec!["drift".into()], title: vec![], theme: "neon".into() });
        assert_eq!(pick_theme(&c, "DriftGame.exe", "x", None).as_deref(), Some("neon"));
    }

    const TOK: &str = "vk1.a.AbCdEf-12345_ghijklmnopqrstuvwxyz0123456789";

    #[test]
    fn token_from_raw_and_params() {
        assert_eq!(parse_token(TOK).unwrap().token, TOK);
        assert_eq!(parse_token(&format!("  \"{TOK}\"\n")).unwrap().token, TOK);
        let p = parse_token(&format!("{TOK}&expires_in=86400&user_id=1")).unwrap();
        assert_eq!(p.token, TOK);
        assert_eq!(p.expires_in, Some(86400));
    }

    #[test]
    fn token_from_full_url() {
        let url = format!("https://oauth.vk.com/blank.html#access_token={TOK}&expires_in=3600&user_id=5");
        let p = parse_token(&url).unwrap();
        assert_eq!(p.token, TOK);
        assert_eq!(p.expires_in, Some(3600));
        assert_eq!(parse_token(&format!("access_token={TOK}")).unwrap().token, TOK);
        assert_eq!(parse_token(&format!("мой токен: {TOK} вот")).unwrap().token, TOK);
    }

    #[test]
    fn junk_is_not_a_token() {
        assert!(parse_token("").is_none());
        assert!(parse_token("привет, это не токен").is_none());
        assert!(parse_token("short").is_none());
    }

    #[test]
    fn partial_config_loads_with_defaults() {
        let c: Config = serde_json::from_str(r#"{"theme":"neon","vk":{"token":"abc"}}"#).unwrap();
        assert_eq!(c.theme, "neon");
        assert_eq!(c.vk.token, "abc");
        assert_eq!(c.vk.max_tracks, 300);
        assert!((c.body_alpha - 0.20).abs() < 1e-6);
    }
}

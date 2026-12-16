//! Треки: тип данных и источник «своя папка».

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub enum TrackSrc {
    File(PathBuf),
    /// "owner_id_id[_access_key]"
    Vk(String),
}

#[derive(Clone, Debug)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub dur: f64,
    pub src: TrackSrc,
}

const EXTS: [&str; 7] = ["mp3", "flac", "ogg", "wav", "m4a", "aac", "opus"];

fn scan(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 4 {
                scan(&p, out, depth + 1);
            }
        } else if p.extension().and_then(|x| x.to_str()).map(|x| EXTS.contains(&x.to_lowercase().as_str())).unwrap_or(false) {
            out.push(p);
        }
    }
}

/// "Artist - Title.mp3" -> (artist, title)
pub fn split_name(stem: &str) -> (String, String) {
    match stem.split_once(" - ") {
        Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => (a.trim().into(), t.trim().into()),
        _ => (String::new(), stem.trim().into()),
    }
}

pub fn folder_tracks(dir: &str) -> Result<Vec<Track>, String> {
    if dir.trim().is_empty() {
        return Err("Не указана папка с музыкой (поле folder в config.json)".into());
    }
    let mut files = Vec::new();
    scan(Path::new(dir), &mut files, 0);
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    if files.is_empty() {
        return Err("В папке нет музыки (mp3, flac, ogg, wav, m4a)".into());
    }
    Ok(files
        .into_iter()
        .map(|p| {
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let (artist, title) = split_name(&stem);
            Track { title, artist, dur: 0.0, src: TrackSrc::File(p) }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_names() {
        assert_eq!(split_name("Daft Punk - Veridis Quo"), ("Daft Punk".into(), "Veridis Quo".into()));
        assert_eq!(split_name("Just a title"), (String::new(), "Just a title".into()));
    }
}

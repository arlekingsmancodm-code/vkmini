//! Загрузка HLS-трека (m3u8 + AES-128 + MPEG-TS) в один аудиопоток (MP3 или AAC/ADTS).
//! VK отдаёт музыку именно так: часть сегментов зашифрована, часть нет.

use aes::Aes128;
use cbc::cipher::{block_padding::NoPadding, BlockDecryptMut, KeyIvInit};
use std::collections::HashMap;
use std::io::Read;

type Aes128CbcDec = cbc::Decryptor<Aes128>;

const MAX_BYTES: u64 = 96 * 1024 * 1024;

pub fn http_get(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let resp = agent.get(url).call().map_err(|e| format!("сеть: {e}"))?;
    let mut buf = Vec::new();
    resp.into_reader().take(MAX_BYTES).read_to_end(&mut buf).map_err(|e| format!("чтение: {e}"))?;
    Ok(buf)
}

/// Абсолютный адрес ссылки из плейлиста.
pub fn resolve(base: &str, rel: &str) -> String {
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_string();
    }
    let base = base.split(['?', '#']).next().unwrap_or(base);
    if rel.starts_with('/') {
        if let Some(i) = base.find("://") {
            let rest = &base[i + 3..];
            let host_end = rest.find('/').map(|j| i + 3 + j).unwrap_or(base.len());
            return format!("{}{}", &base[..host_end], rel);
        }
    }
    match base.rfind('/') {
        Some(i) => format!("{}{}", &base[..=i], rel),
        None => rel.to_string(),
    }
}

fn parse_attrs(s: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let (mut key, mut val, mut in_key, mut in_q) = (String::new(), String::new(), true, false);
    let mut flush = |k: &mut String, v: &mut String| {
        if !k.is_empty() {
            map.insert(k.trim().to_string(), v.trim_matches('"').to_string());
        }
        k.clear();
        v.clear();
    };
    for ch in s.chars() {
        match ch {
            '"' => {
                in_q = !in_q;
                val.push(ch);
            }
            '=' if in_key && !in_q => in_key = false,
            ',' if !in_q => {
                flush(&mut key, &mut val);
                in_key = true;
            }
            _ => {
                if in_key {
                    key.push(ch)
                } else {
                    val.push(ch)
                }
            }
        }
    }
    flush(&mut key, &mut val);
    map
}

fn parse_iv(s: &str) -> Option<[u8; 16]> {
    let h = s.trim_start_matches("0x").trim_start_matches("0X");
    if h.is_empty() || h.len() > 32 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let padded = format!("{:0>32}", h);
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = u8::from_str_radix(&padded[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyInfo {
    pub uri: String,
    pub iv: Option<[u8; 16]>,
}

#[derive(Debug, PartialEq)]
pub struct Segment {
    pub uri: String,
    pub key: Option<KeyInfo>,
    pub seq: u64,
}

#[derive(Debug, PartialEq)]
pub enum Playlist {
    Master(String),
    Media(Vec<Segment>),
}

pub fn parse_playlist(text: &str, base: &str) -> Playlist {
    let mut seq: u64 = 0;
    let mut key: Option<KeyInfo> = None;
    let mut segs = Vec::new();
    let mut want_variant = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            seq = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let a = parse_attrs(rest);
            key = match a.get("METHOD").map(String::as_str) {
                Some("AES-128") => a.get("URI").map(|u| KeyInfo {
                    uri: resolve(base, u),
                    iv: a.get("IV").and_then(|s| parse_iv(s)),
                }),
                _ => None,
            };
        } else if line.starts_with("#EXT-X-STREAM-INF") {
            want_variant = true;
        } else if line.starts_with('#') {
            continue;
        } else if want_variant {
            return Playlist::Master(resolve(base, line));
        } else {
            segs.push(Segment { uri: resolve(base, line), key: key.clone(), seq });
            seq += 1;
        }
    }
    Playlist::Media(segs)
}

// ---------------------------------------------------------------- MPEG-TS

#[derive(Default)]
pub struct TsDemux {
    pmt_pid: Option<u16>,
    audio_pid: Option<u16>,
}

fn is_audio_type(t: u8) -> bool {
    matches!(t, 0x03 | 0x04 | 0x0F | 0x11)
}

impl TsDemux {
    /// Достаёт из TS-сегмента элементарный аудиопоток и дописывает в `out`.
    pub fn feed(&mut self, ts: &[u8], out: &mut Vec<u8>) {
        let mut i = 0;
        while i + 188 <= ts.len() {
            if ts[i] != 0x47 {
                i += 1; // потеряли синхронизацию - ищем следующий пакет
                continue;
            }
            let pkt = &ts[i..i + 188];
            i += 188;
            let pusi = pkt[1] & 0x40 != 0;
            let pid = (((pkt[1] & 0x1f) as u16) << 8) | pkt[2] as u16;
            let afc = (pkt[3] >> 4) & 3;
            if afc & 1 == 0 {
                continue;
            }
            let mut off = 4;
            if afc & 2 != 0 {
                off += 1 + pkt[4] as usize;
            }
            if off >= 188 {
                continue;
            }
            let payload = &pkt[off..];

            if pid == 0 {
                if pusi {
                    self.parse_pat(payload);
                }
            } else if Some(pid) == self.pmt_pid {
                if pusi {
                    self.parse_pmt(payload);
                }
            } else if Some(pid) == self.audio_pid {
                out.extend_from_slice(pes_data(payload, pusi));
            } else if self.audio_pid.is_none() && pusi && payload.len() > 9 && payload[0..3] == [0, 0, 1] && (0xC0..=0xDF).contains(&payload[3]) {
                // запасной вариант, если PAT/PMT не попались
                self.audio_pid = Some(pid);
                out.extend_from_slice(pes_data(payload, true));
            }
        }
    }

    fn parse_pat(&mut self, payload: &[u8]) {
        let Some(&ptr) = payload.first() else { return };
        let Some(sec) = payload.get(1 + ptr as usize..) else { return };
        if sec.len() < 12 || sec[0] != 0 {
            return;
        }
        let len = (((sec[1] & 0x0f) as usize) << 8) | sec[2] as usize;
        let end = (3 + len).saturating_sub(4).min(sec.len());
        let mut p = 8;
        while p + 4 <= end {
            let prog = ((sec[p] as u16) << 8) | sec[p + 1] as u16;
            let pid = (((sec[p + 2] & 0x1f) as u16) << 8) | sec[p + 3] as u16;
            if prog != 0 {
                self.pmt_pid = Some(pid);
                return;
            }
            p += 4;
        }
    }

    fn parse_pmt(&mut self, payload: &[u8]) {
        let Some(&ptr) = payload.first() else { return };
        let Some(sec) = payload.get(1 + ptr as usize..) else { return };
        if sec.len() < 13 || sec[0] != 2 {
            return;
        }
        let len = (((sec[1] & 0x0f) as usize) << 8) | sec[2] as usize;
        let end = (3 + len).saturating_sub(4).min(sec.len());
        let pil = (((sec[10] & 0x0f) as usize) << 8) | sec[11] as usize;
        let mut p = 12 + pil;
        while p + 5 <= end {
            let st = sec[p];
            let pid = (((sec[p + 1] & 0x1f) as u16) << 8) | sec[p + 2] as u16;
            let esl = (((sec[p + 3] & 0x0f) as usize) << 8) | sec[p + 4] as usize;
            if is_audio_type(st) {
                self.audio_pid = Some(pid);
                return;
            }
            p += 5 + esl;
        }
    }
}

fn pes_data(payload: &[u8], pusi: bool) -> &[u8] {
    if pusi && payload.len() >= 9 && payload[0..3] == [0, 0, 1] {
        let skip = 9 + payload[8] as usize;
        return payload.get(skip..).unwrap_or(&[]);
    }
    payload
}

// ---------------------------------------------------------------- загрузка

fn decrypt(mut data: Vec<u8>, key: &[u8], iv: [u8; 16]) -> Result<Vec<u8>, String> {
    if key.len() != 16 {
        return Err(format!("ключ шифрования неверной длины ({})", key.len()));
    }
    let n = data.len() / 16 * 16;
    data.truncate(n);
    let dec = Aes128CbcDec::new_from_slices(key, &iv).map_err(|e| e.to_string())?;
    dec.decrypt_padded_mut::<NoPadding>(&mut data).map_err(|e| e.to_string())?;
    Ok(data)
}

/// Скачивает весь трек и возвращает аудио (MP3/AAC), готовое для декодера.
pub fn download(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let mut url = url.to_string();
    let mut segs = None;
    for _ in 0..2 {
        let text = String::from_utf8_lossy(&http_get(agent, &url)?).into_owned();
        match parse_playlist(&text, &url) {
            Playlist::Master(v) => url = v,
            Playlist::Media(s) => {
                segs = Some(s);
                break;
            }
        }
    }
    let segs = segs.ok_or("плейлист трека не распознан")?;
    if segs.is_empty() {
        return Err("в плейлисте нет сегментов".into());
    }
    let mut keys: HashMap<String, Vec<u8>> = HashMap::new();
    let mut demux = TsDemux::default();
    let mut out = Vec::new();
    for s in &segs {
        let mut data = http_get(agent, &s.uri)?;
        if let Some(k) = &s.key {
            if !keys.contains_key(&k.uri) {
                keys.insert(k.uri.clone(), http_get(agent, &k.uri)?);
            }
            let iv = k.iv.unwrap_or_else(|| {
                let mut iv = [0u8; 16];
                iv[8..].copy_from_slice(&s.seq.to_be_bytes());
                iv
            });
            data = decrypt(data, &keys[&k.uri], iv)?;
        }
        if data.first() != Some(&0x47) {
            return Err("сегмент не похож на MPEG-TS (неверный ключ или формат)".into());
        }
        demux.feed(&data, &mut out);
    }
    if out.is_empty() {
        return Err("в сегментах не найден аудиопоток".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_urls() {
        let base = "https://cs1.example.net/a/b/index.m3u8?extra=1";
        assert_eq!(resolve(base, "seg-1.ts"), "https://cs1.example.net/a/b/seg-1.ts");
        assert_eq!(resolve(base, "/k/key.pub"), "https://cs1.example.net/k/key.pub");
        assert_eq!(resolve(base, "https://other/x.ts"), "https://other/x.ts");
    }

    #[test]
    fn parses_keys_and_sequence() {
        let t = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:5\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.pub\"\n#EXTINF:10,\ns1.ts\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:10,\ns2.ts\n";
        match parse_playlist(t, "https://h/p/index.m3u8") {
            Playlist::Media(s) => {
                assert_eq!(s.len(), 2);
                assert_eq!(s[0].seq, 5);
                assert_eq!(s[0].key.as_ref().unwrap().uri, "https://h/p/key.pub");
                assert!(s[1].key.is_none());
            }
            _ => panic!(),
        }
    }

    #[test]
    fn explicit_iv_and_master() {
        let t = "#EXT-X-KEY:METHOD=AES-128,URI=\"k\",IV=0x000102030405060708090a0b0c0d0e0f\ns.ts";
        if let Playlist::Media(s) = parse_playlist(t, "https://h/i.m3u8") {
            assert_eq!(s[0].key.as_ref().unwrap().iv.unwrap()[15], 0x0f);
        } else {
            panic!()
        }
        let m = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nlow/index.m3u8\n";
        assert_eq!(parse_playlist(m, "https://h/m.m3u8"), Playlist::Master("https://h/low/index.m3u8".into()));
    }

    #[test]
    fn decrypt_roundtrip_len_check() {
        assert!(decrypt(vec![0u8; 32], &[0u8; 5], [0; 16]).is_err());
        assert_eq!(decrypt(vec![0u8; 37], &[0u8; 16], [0; 16]).unwrap().len(), 32);
    }
}

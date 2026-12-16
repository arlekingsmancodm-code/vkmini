//! Аудио-движок: отдельный поток, свой звук (rodio/WASAPI), громкость независима от системной.
//! В простое поток спит; главному потоку он шлёт сигнал только когда меняется картинка
//! (смена трека, пауза, новая секунда воспроизведения).

use crate::config::Config;
use crate::source::{self, Track, TrackSrc};
use crate::vk;
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub enum Cmd {
    /// Новые настройки VK (после обновления токена): перезагрузить плейлист.
    Reload(crate::config::Vk),
    Toggle,
    Next,
    Prev,
    Seek(f64),
    Volume(f32),
    Quit,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Snapshot {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub pos: f64,
    pub dur: f64,
    pub can_seek: bool,
    pub has_session: bool,
    /// Сообщение вместо исполнителя: загрузка, ошибка, подсказка.
    pub status: String,
}

pub struct Engine {
    pub tx: Sender<Cmd>,
    pub shared: Arc<Mutex<Snapshot>>,
}

impl Engine {
    pub fn spawn(cfg: &Config, notify: impl Fn() + Send + 'static) -> Engine {
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Snapshot { status: "Загружаю плейлист…".into(), ..Snapshot::default() }));
        let (cfg2, shared2) = (cfg.clone(), shared.clone());
        // Inner создаётся уже внутри потока: OutputStream нельзя переносить между потоками
        std::thread::Builder::new()
            .name("audio".into())
            .stack_size(1 << 20)
            .spawn(move || {
                let mut inner = Inner {
                    agent: vk::agent(&cfg2.vk.user_agent),
                    vol: cfg2.volume,
                    cfg: cfg2,
                    out: None,
                    tracks: Vec::new(),
                    cur: None,
                    sink: None,
                    shared: shared2,
                    notify: Box::new(notify),
                };
                inner.run(rx)
            })
            .expect("audio thread");
        Engine { tx, shared }
    }
}

struct Inner {
    agent: ureq::Agent,
    cfg: Config,
    out: Option<(OutputStream, OutputStreamHandle)>,
    tracks: Vec<Track>,
    cur: Option<usize>,
    sink: Option<Sink>,
    vol: f32,
    shared: Arc<Mutex<Snapshot>>,
    notify: Box<dyn Fn() + Send>,
}

impl Inner {
    fn publish(&self, f: impl FnOnce(&mut Snapshot)) {
        let mut g = self.shared.lock().unwrap();
        let before = g.clone();
        f(&mut g);
        let changed = *g != before;
        drop(g);
        if changed {
            (self.notify)();
        }
    }

    fn curve(&self) -> f32 {
        self.vol * self.vol // на слух громкость ближе к линейной
    }

    fn run(&mut self, rx: std::sync::mpsc::Receiver<Cmd>) {
        self.out = OutputStream::try_default().ok();
        self.load_playlist(self.cfg.autoplay);
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(cmd) => self.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.tick();
        }
        if let Some(s) = self.sink.take() {
            s.stop();
        }
    }

    fn load_playlist(&mut self, autoplay: bool) {
        let loaded = if self.cfg.source == "folder" { source::folder_tracks(&self.cfg.folder) } else { vk::list(&self.agent, &self.cfg.vk) };
        match loaded {
            Ok(t) => {
                self.tracks = t;
                self.cur = None;
                let n = self.tracks.len();
                self.publish(|s| s.status = format!("Треков: {n}. Нажми ▶"));
                if autoplay && n > 0 {
                    self.play_index(0);
                }
            }
            Err(e) => self.publish(|s| s.status = e),
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Reload(vk) => {
                if let Some(s) = self.sink.take() {
                    s.stop();
                }
                self.cfg.vk = vk;
                self.cfg.source = "vk".into();
                self.agent = vk::agent(&self.cfg.vk.user_agent);
                self.publish(|s| *s = Snapshot { status: "Загружаю плейлист…".into(), ..Snapshot::default() });
                self.load_playlist(false);
            }
            Cmd::Toggle => match &self.sink {
                Some(s) if s.is_paused() => {
                    s.play();
                    self.publish(|x| x.playing = true);
                }
                Some(s) => {
                    s.pause();
                    self.publish(|x| x.playing = false);
                }
                None if !self.tracks.is_empty() => self.play_index(self.cur.unwrap_or(0)),
                None => {}
            },
            Cmd::Next => self.step(1),
            Cmd::Prev => {
                let pos = self.sink.as_ref().map(|s| s.get_pos().as_secs_f64()).unwrap_or(0.0);
                if pos > 3.0 {
                    if let Some(s) = &self.sink {
                        let _ = s.try_seek(Duration::ZERO);
                    }
                    self.publish(|x| x.pos = 0.0);
                } else {
                    self.step(-1);
                }
            }
            Cmd::Seek(t) => {
                if let Some(s) = &self.sink {
                    if s.try_seek(Duration::from_secs_f64(t.max(0.0))).is_ok() {
                        self.publish(|x| x.pos = t.floor());
                    }
                }
            }
            Cmd::Volume(v) => {
                self.vol = v.clamp(0.0, 1.0);
                if let Some(s) = &self.sink {
                    s.set_volume(self.curve());
                }
            }
            Cmd::Quit => {}
        }
    }

    fn step(&mut self, d: i64) {
        let n = self.tracks.len() as i64;
        if n == 0 {
            return;
        }
        // если трек ещё не выбран: «вперёд» даёт первый, «назад» - последний
        let start = self.cur.map(|c| c as i64).unwrap_or(if d > 0 { -1 } else { 0 });
        let i = (start + d).rem_euclid(n) as usize;
        self.play_index(i);
    }

    fn tick(&mut self) {
        let Some(s) = &self.sink else { return };
        if s.empty() {
            // трек доиграл - следующий
            self.step(1);
            return;
        }
        let pos = s.get_pos().as_secs_f64().floor();
        self.publish(|x| x.pos = pos);
    }

    fn play_index(&mut self, i: usize) {
        let Some(t) = self.tracks.get(i).cloned() else { return };
        if let Some(s) = self.sink.take() {
            s.stop();
        }
        self.cur = Some(i);
        let (title, artist, dur) = (t.title.clone(), t.artist.clone(), t.dur);
        self.publish(|s| {
            *s = Snapshot { title, artist, dur, has_session: true, status: "Загрузка…".into(), ..Snapshot::default() };
        });
        match self.start(&t) {
            Ok((sink, dur)) => {
                self.sink = Some(sink);
                self.publish(|s| {
                    s.playing = true;
                    s.dur = dur;
                    s.can_seek = dur > 0.0;
                    s.status.clear();
                });
            }
            Err(e) => {
                // не получилось - показываем причину; до следующего трека не прыгаем, чтобы не крутить цикл ошибок
                self.publish(|s| s.status = e);
            }
        }
    }

    fn start(&mut self, t: &Track) -> Result<(Sink, f64), String> {
        let handle = &self.out.as_ref().ok_or("Не найдено устройство вывода звука")?.1;
        let sink = Sink::try_new(handle).map_err(|e| format!("звук: {e}"))?;
        sink.set_volume(self.curve());
        let mut dur = t.dur;
        match &t.src {
            TrackSrc::File(p) => {
                let f = File::open(p).map_err(|e| format!("файл: {e}"))?;
                let d = Decoder::new(BufReader::new(f)).map_err(|e| format!("формат: {e}"))?;
                if dur <= 0.0 {
                    dur = d.total_duration().map(|x| x.as_secs_f64()).unwrap_or(0.0);
                }
                sink.append(d);
            }
            TrackSrc::Vk(id) => {
                let url = vk::fresh_url(&self.agent, &self.cfg.vk, id)?;
                let bytes = vk::fetch_audio(&self.agent, &url)?;
                let d = Decoder::new(Cursor::new(bytes)).map_err(|e| format!("формат: {e}"))?;
                if dur <= 0.0 {
                    dur = d.total_duration().map(|x| x.as_secs_f64()).unwrap_or(0.0);
                }
                sink.append(d);
            }
        }
        Ok((sink, dur))
    }
}

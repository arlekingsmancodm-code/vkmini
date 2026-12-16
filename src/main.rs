#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod audio;
mod config;
mod hls;
mod plat;
mod render;
mod source;
mod vk;

use audio::{Cmd, Engine, Snapshot};
use config::{pick_theme, theme_label, Config, THEMES};
use plat::{GameInfo, MenuItem, Surface};
use render::{hit_test, slider_ratio, Hit, Renderer, View};
use std::time::Duration;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId, WindowLevel};

#[derive(Debug)]
enum UserEvent {
    Audio,
    Game(GameInfo),
}

/// Окна, которые не считаем «игрой» (браузеры, проводник и т.п.).
const IGNORE_EXE: [&str; 14] = [
    "explorer.exe", "searchhost.exe", "applicationframehost.exe", "taskmgr.exe", "cmd.exe", "windowsterminal.exe",
    "chrome.exe", "msedge.exe", "firefox.exe", "browser.exe", "opera.exe", "opera_gx.exe", "vivaldi.exe", "brave.exe",
];

struct App {
    cfg: Config,
    window: Option<Window>,
    surf: Option<Surface>,
    rend: Renderer,
    engine: Engine,
    snap: Snapshot,
    dpi: f64,
    hover: Hit,
    pressed: Hit,
    sliding: Hit,
    seek_drag: Option<f32>,
    vol: f32,
    premute: f32,
    cursor: (f64, f64), // физические px внутри окна
    last_game: Option<GameInfo>,
    cfg_dirty: bool,
    /// Короткое сообщение вместо строки исполнителя (на 5 секунд).
    notice: Option<(String, std::time::Instant)>,
}

const NOTICE_SECS: u64 = 5;

impl App {
    fn say(&mut self, text: &str) {
        self.notice = Some((text.to_string(), std::time::Instant::now()));
        self.request_redraw();
    }

    /// Берёт токен из буфера обмена (сам токен, строка access_token=... или адрес целиком).
    fn update_token(&mut self) {
        let text = plat::clipboard_text().unwrap_or_default();
        let Some(p) = config::parse_token(&text) else {
            self.say("В буфере нет токена VK. Скопируй и повтори");
            return;
        };
        self.cfg.vk.token = p.token;
        self.cfg.vk.token_expires_at = p.expires_in.map(|s| config::now_secs() + s).unwrap_or(0);
        self.cfg.source = "vk".into();
        self.save_cfg();
        let _ = self.engine.tx.send(Cmd::Reload(self.cfg.vk.clone()));
        self.say("Токен обновлён, загружаю плейлист…");
    }

    fn token_menu_label(&self) -> String {
        let v = &self.cfg.vk;
        if v.token.is_empty() {
            return "Вставить токен VK из буфера обмена".into();
        }
        if v.token_expires_at == 0 {
            return "Обновить токен VK из буфера обмена".into();
        }
        let now = config::now_secs();
        if now >= v.token_expires_at {
            "Токен VK истёк - вставить новый из буфера".into()
        } else {
            let h = ((v.token_expires_at - now) / 3600).max(1);
            format!("Обновить токен VK из буфера (ещё ~{h} ч)")
        }
    }

    fn k(&self) -> f32 {
        (self.dpi as f32) * self.cfg.scale
    }

    fn logical(&self) -> (f32, f32) {
        let k = self.rend.scale();
        ((self.cursor.0 as f32) / k, (self.cursor.1 as f32) / k)
    }

    fn redraw(&mut self) {
        let s = &self.snap;
        let notice = self.notice.as_ref().filter(|(_, t)| t.elapsed().as_secs() < NOTICE_SECS).map(|(m, _)| m.as_str());
        let artist = match notice {
            Some(m) => m,
            None if !s.status.is_empty() => s.status.as_str(),
            None => s.artist.as_str(),
        };
        let view = View {
            title: &s.title,
            artist,
            playing: s.playing,
            pos: s.pos,
            dur: s.dur,
            can_seek: s.can_seek,
            has_session: s.has_session,
            vol: self.vol,
            hover: self.hover,
            pressed: self.pressed,
            seek_drag: self.seek_drag,
        };
        let pm = self.rend.render(&view);
        if let Some(surf) = self.surf.as_mut() {
            surf.present(pm);
        }
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn resize(&mut self) {
        self.rend.set_scale(self.k());
        let (w, h) = self.rend.size_px();
        if let Some(win) = &self.window {
            let _ = win.request_inner_size(PhysicalSize::new(w, h));
        }
        self.request_redraw();
    }

    fn save_cfg(&mut self) {
        self.cfg.save();
        self.cfg_dirty = false;
    }

    fn set_volume(&mut self, v: f32) {
        self.vol = v.clamp(0.0, 1.0);
        self.cfg.volume = self.vol;
        self.cfg_dirty = true;
        let _ = self.engine.tx.send(Cmd::Volume(self.vol));
        self.request_redraw();
    }

    fn set_theme(&mut self, t: &str) {
        self.cfg.theme = t.to_string();
        self.rend.set_theme(t);
        self.request_redraw();
    }

    fn bind_theme_to_game(&mut self) {
        let Some(g) = self.last_game.clone() else { return };
        let th = self.cfg.theme.clone();
        if let Some(p) = &g.place {
            self.cfg.roblox_places.insert(p.clone(), th);
        } else {
            let exe = g.exe.to_lowercase();
            self.cfg.rules.retain(|r| !r.exe.iter().any(|x| x.to_lowercase() == exe));
            self.cfg.rules.push(config::Rule { exe: vec![g.exe], title: vec![], theme: th });
        }
        self.cfg.auto_theme = true;
        self.save_cfg();
    }

    fn show_menu(&mut self) {
        let Some(win) = &self.window else { return };
        let origin = win.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
        let (x, y) = (origin.x + self.cursor.0 as i32, origin.y + self.cursor.1 as i32);
        let mut items = Vec::new();
        for (i, t) in THEMES.iter().enumerate() {
            items.push(MenuItem::new(1 + i as u32, format!("Тема: {}", theme_label(t)), self.cfg.theme == *t));
        }
        items.push(MenuItem::sep());
        items.push(MenuItem::new(40, self.token_menu_label(), false));
        items.push(MenuItem::new(41, "Открыть папку с настройками", false));
        items.push(MenuItem::sep());
        items.push(MenuItem::new(10, "Подбирать тему по игре", self.cfg.auto_theme));
        let game = self.last_game.as_ref().map(|g| format!("Привязать эту тему к игре ({})", g.exe));
        items.push(MenuItem { id: 11, label: game.clone().unwrap_or_else(|| "Привязать эту тему к игре".into()), checked: false, enabled: game.is_some() });
        items.push(MenuItem::sep());
        let alphas = [0.10f32, 0.20, 0.35, 0.60];
        for (i, a) in alphas.iter().enumerate() {
            items.push(MenuItem::new(20 + i as u32, format!("Прозрачность фона {}%", ((1.0 - a) * 100.0).round()), (self.cfg.body_alpha - a).abs() < 0.01));
        }
        items.push(MenuItem::sep());
        let scales = [(0.85f32, "Маленький"), (1.0, "Обычный"), (1.25, "Крупный")];
        for (i, (s, n)) in scales.iter().enumerate() {
            items.push(MenuItem::new(30 + i as u32, format!("Размер: {n}"), (self.cfg.scale - s).abs() < 0.01));
        }
        items.push(MenuItem::sep());
        items.push(MenuItem::new(99, "Выход", false));

        let Some(id) = plat::popup_menu(win, &items, x, y) else { return };
        match id {
            1..=3 => {
                self.cfg.auto_theme = false;
                self.set_theme(THEMES[(id - 1) as usize]);
            }
            10 => self.cfg.auto_theme = !self.cfg.auto_theme,
            11 => self.bind_theme_to_game(),
            20..=23 => {
                self.cfg.body_alpha = alphas[(id - 20) as usize];
                self.rend.set_alpha(self.cfg.body_alpha);
                self.request_redraw();
            }
            30..=32 => {
                self.cfg.scale = scales[(id - 30) as usize].0;
                self.resize();
            }
            40 => {
                self.update_token();
                return;
            }
            41 => {
                self.save_cfg(); // чтобы папка и файл точно существовали
                if let Some(dir) = config::config_path().parent() {
                    let _ = std::process::Command::new("explorer").arg(dir).spawn();
                }
                return;
            }
            99 => {
                self.quit_flag();
                return;
            }
            _ => {}
        }
        self.save_cfg();
    }

    fn quit_flag(&mut self) {
        let _ = self.engine.tx.send(Cmd::Quit);
        self.save_cfg();
        std::process::exit(0);
    }

    fn on_game(&mut self, g: GameInfo) {
        if self.cfg.auto_theme {
            if let Some(t) = pick_theme(&self.cfg, &g.exe, &g.title, g.place.as_deref()) {
                if t != self.cfg.theme {
                    self.set_theme(&t);
                }
            }
        }
        self.last_game = Some(g);
    }

    fn press(&mut self, left_press: bool) {
        let (x, y) = self.logical();
        let h = hit_test(x, y);
        if !left_press {
            return;
        }
        match h {
            Hit::Prev | Hit::Play | Hit::Next => self.pressed = h,
            Hit::Seek => {
                if self.snap.can_seek && self.snap.dur > 0.0 {
                    self.sliding = Hit::Seek;
                    self.seek_drag = Some(slider_ratio(Hit::Seek, x));
                }
            }
            Hit::Vol => {
                self.sliding = Hit::Vol;
                self.set_volume(slider_ratio(Hit::Vol, x));
            }
            Hit::Mute => {
                if self.vol > 0.0 {
                    self.premute = self.vol;
                    self.set_volume(0.0);
                } else {
                    let v = if self.premute > 0.0 { self.premute } else { 0.5 };
                    self.set_volume(v);
                }
            }
            Hit::None => {
                if let Some(w) = &self.window {
                    let _ = w.drag_window(); // системное перетаскивание окна
                }
                self.cfg_dirty = true;
            }
        }
        self.request_redraw();
    }

    fn release(&mut self) {
        let (x, y) = self.logical();
        if self.sliding == Hit::Seek {
            if let Some(r) = self.seek_drag.take() {
                let t = r as f64 * self.snap.dur;
                self.snap.pos = t.floor();
                let _ = self.engine.tx.send(Cmd::Seek(t));
            }
        }
        if self.sliding == Hit::Vol {
            self.save_cfg();
        }
        if self.pressed != Hit::None && hit_test(x, y) == self.pressed {
            let cmd = match self.pressed {
                Hit::Play => Some(Cmd::Toggle),
                Hit::Next => Some(Cmd::Next),
                Hit::Prev => Some(Cmd::Prev),
                _ => None,
            };
            if let Some(c) = cmd {
                let _ = self.engine.tx.send(c);
            }
        }
        self.pressed = Hit::None;
        self.sliding = Hit::None;
        if self.cfg_dirty {
            self.save_cfg();
        }
        self.request_redraw();
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let (w, h) = self.rend.size_px();
        let mut attrs = Window::default_attributes()
            .with_title("VK Mini")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_active(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(PhysicalSize::new(w, h));
        let pos = match self.cfg.pos {
            Some((x, y)) => Some(PhysicalPosition::new(x, y)),
            None => el.primary_monitor().map(|m| {
                let (p, s) = (m.position(), m.size());
                PhysicalPosition::new(p.x + 24, p.y + s.height as i32 - h as i32 - 60)
            }),
        };
        if let Some(p) = pos {
            attrs = attrs.with_position(p);
        }
        let Ok(win) = el.create_window(attrs) else {
            el.exit();
            return;
        };
        self.dpi = win.scale_factor();
        self.rend.set_scale(self.k());
        let (w, h) = self.rend.size_px();
        let _ = win.request_inner_size(PhysicalSize::new(w, h));
        self.surf = Surface::new(&win);
        self.window = Some(win);
        self.redraw();
        if let Some(w) = &self.window {
            w.set_visible(true);
        }
        self.redraw();
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::Audio => {
                self.snap = self.engine.shared.lock().unwrap().clone();
                if self.sliding != Hit::Seek {
                    self.request_redraw();
                }
            }
            UserEvent::Game(g) => self.on_game(g),
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => {
                self.quit_flag();
                el.exit();
            }
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.dpi = scale_factor;
                self.resize();
            }
            WindowEvent::Moved(p) => {
                self.cfg.pos = Some((p.x, p.y));
                self.cfg_dirty = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x, position.y);
                let (x, y) = self.logical();
                match self.sliding {
                    Hit::Seek => {
                        self.seek_drag = Some(slider_ratio(Hit::Seek, x));
                        self.request_redraw();
                    }
                    Hit::Vol => self.set_volume(slider_ratio(Hit::Vol, x)),
                    _ => {
                        let h = hit_test(x, y);
                        if h != self.hover {
                            self.hover = h;
                            self.request_redraw();
                        }
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if self.hover != Hit::None {
                    self.hover = Hit::None;
                    self.request_redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match (button, state) {
                (MouseButton::Left, ElementState::Pressed) => self.press(true),
                (MouseButton::Left, ElementState::Released) => self.release(),
                (MouseButton::Right, ElementState::Pressed) => self.show_menu(),
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                if dy != 0.0 {
                    self.set_volume(self.vol + 0.05 * dy.signum());
                    self.cfg_dirty = true;
                }
            }
            _ => {}
        }
    }

    /// Пока висит сообщение - просыпаемся ровно к его концу, иначе цикл событий спит.
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let limit = Duration::from_secs(NOTICE_SECS);
        match &self.notice {
            Some((_, t)) if t.elapsed() < limit => el.set_control_flow(ControlFlow::WaitUntil(*t + limit)),
            Some(_) => {
                self.notice = None;
                self.request_redraw();
                el.set_control_flow(ControlFlow::Wait);
            }
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        let _ = self.engine.tx.send(Cmd::Quit);
        self.save_cfg();
    }
}

/// Раз в 2 секунды смотрит, какая игра в фокусе (только Windows). Поток почти всё время спит.
fn spawn_watcher(proxy: EventLoopProxy<UserEvent>) {
    let _ = std::thread::Builder::new().name("watch".into()).stack_size(256 * 1024).spawn(move || {
        let me = std::process::id();
        let mut last: Option<GameInfo> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let Some((exe, title, pid)) = plat::foreground() else { continue };
            if pid == me || exe.is_empty() || IGNORE_EXE.contains(&exe.to_lowercase().as_str()) {
                continue;
            }
            let place = if exe.eq_ignore_ascii_case("RobloxPlayerBeta.exe") { plat::roblox_place() } else { None };
            let g = GameInfo { exe, title, place };
            if last.as_ref() != Some(&g) {
                last = Some(g.clone());
                if proxy.send_event(UserEvent::Game(g)).is_err() {
                    break;
                }
            }
        }
    });
}

// ---------------------------------------------------------------- служебные режимы (проверка без окна)

fn dev_modes(args: &[String]) -> bool {
    match args.get(1).map(String::as_str) {
        Some("--preview") => {
            let dir = args.get(2).cloned().unwrap_or_else(|| ".".into());
            for th in THEMES {
                let mut r = Renderer::new(th, 0.20, 2.0);
                let v = View {
                    title: "Midnight Touge",
                    artist: "Demo Artist",
                    playing: true,
                    pos: 42.0,
                    dur: 215.0,
                    can_seek: true,
                    has_session: true,
                    vol: 0.7,
                    hover: Hit::None,
                    pressed: Hit::None,
                    seek_drag: None,
                };
                r.render(&v).save_png(format!("{dir}/{th}.png")).unwrap();
            }
            true
        }
        Some("--hls-test") => {
            // vkmini --hls-test <url m3u8> <out file>: скачать и расшифровать трек, как это делает плеер
            let (url, out) = (args.get(2).cloned().unwrap_or_default(), args.get(3).cloned().unwrap_or_else(|| "out.bin".into()));
            match hls::download(&vk::agent("vkmini-test"), &url) {
                Ok(b) => {
                    std::fs::write(&out, &b).unwrap();
                    println!("OK {} bytes -> {out}", b.len());
                }
                Err(e) => {
                    eprintln!("ERR {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        Some("--decode-test") => {
            // vkmini --decode-test <file>: проверить, что декодер понимает файл, и узнать длительность
            use rodio::Source;
            let p = args.get(2).cloned().unwrap_or_default();
            let f = std::fs::File::open(&p).expect("open");
            match rodio::Decoder::new(std::io::BufReader::new(f)) {
                Ok(d) => {
                    let n = d.count();
                    println!("OK samples={n}");
                }
                Err(e) => {
                    eprintln!("ERR {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        Some("--help") | Some("-h") => {
            println!("vkmini - мини-плеер. Настройки: {}", config::config_path().display());
            true
        }
        _ => false,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if dev_modes(&args) {
        return;
    }
    let cfg = Config::load();
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("event loop");
    let proxy = event_loop.create_proxy();
    if cfg!(windows) {
        spawn_watcher(proxy.clone());
    }
    let p = proxy.clone();
    let engine = Engine::spawn(&cfg, move || {
        let _ = p.send_event(UserEvent::Audio);
    });
    let vol = cfg.volume;
    let rend = Renderer::new(&cfg.theme, cfg.body_alpha, cfg.scale);
    let mut app = App {
        cfg,
        window: None,
        surf: None,
        rend,
        engine,
        snap: Snapshot { status: "Загружаю плейлист…".into(), ..Snapshot::default() },
        dpi: 1.0,
        hover: Hit::None,
        pressed: Hit::None,
        sliding: Hit::None,
        seek_drag: None,
        vol,
        premute: if vol > 0.0 { vol } else { 0.5 },
        cursor: (0.0, 0.0),
        last_game: None,
        cfg_dirty: false,
        notice: None,
    };
    let _ = event_loop.run_app(&mut app);
}

//! Программная отрисовка плеера (tiny-skia). Никакого GPU: картинка рисуется только когда
//! что-то изменилось, фон темы кэшируется.

use fontdue::{Font, FontSettings};
use std::f32::consts::{FRAC_PI_2, PI};
use tiny_skia::*;

mod themes;
use themes::*;

pub const W: f32 = 380.0;
pub const H: f32 = 120.0;
const RAD: f32 = 36.0;

// ---------------------------------------------------------------- раскладка (логические px)

#[derive(Clone, Copy, Debug)]
pub struct Rc {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rc {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rc {
        Rc { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
    pub fn adj(&self, l: f32, t: f32, r: f32, b: f32) -> Rc {
        Rc::new(self.x + l, self.y + t, self.w - l + r, self.h - t + b)
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

pub const COVER: Rc = Rc::new(18.0, 16.0, 64.0, 64.0);
pub const TITLE: Rc = Rc::new(96.0, 10.0, 268.0, 20.0);
pub const ARTIST: Rc = Rc::new(96.0, 28.0, 268.0, 15.0);
pub const PREV: Rc = Rc::new(96.0, 48.0, 32.0, 28.0);
pub const PLAY: Rc = Rc::new(134.0, 44.0, 42.0, 36.0);
pub const NEXT: Rc = Rc::new(182.0, 48.0, 32.0, 28.0);
pub const MUTE: Rc = Rc::new(228.0, 49.0, 28.0, 26.0);
pub const VOL: Rc = Rc::new(262.0, 50.0, 98.0, 24.0);
pub const SEEK: Rc = Rc::new(14.0, 82.0, 352.0, 22.0);
pub const T_LEFT: Rc = Rc::new(18.0, 101.0, 70.0, 14.0);
pub const T_RIGHT: Rc = Rc::new(292.0, 101.0, 70.0, 14.0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    None,
    Prev,
    Play,
    Next,
    Mute,
    Vol,
    Seek,
}

pub fn hit_test(x: f32, y: f32) -> Hit {
    for (h, r) in [(Hit::Play, PLAY), (Hit::Prev, PREV), (Hit::Next, NEXT)] {
        if r.adj(-2.0, -2.0, 2.0, 2.0).contains(x, y) {
            return h;
        }
    }
    if MUTE.contains(x, y) {
        return Hit::Mute;
    }
    if VOL.adj(-4.0, -6.0, 4.0, 6.0).contains(x, y) {
        return Hit::Vol;
    }
    if SEEK.contains(x, y) {
        return Hit::Seek;
    }
    Hit::None
}

/// Положение на полоске (0..1) по логической координате x.
pub fn slider_ratio(h: Hit, x: f32) -> f32 {
    let r = if h == Hit::Vol { VOL } else { SEEK };
    let (x0, x1) = (r.x + 7.0, r.right() - 7.0);
    ((x - x0) / (x1 - x0)).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------- состояние для рисования

pub struct View<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub playing: bool,
    pub pos: f64,
    pub dur: f64,
    pub can_seek: bool,
    pub has_session: bool,
    pub vol: f32,
    pub hover: Hit,
    pub pressed: Hit,
    pub seek_drag: Option<f32>,
}

pub fn fmt_time(t: f64) -> String {
    let t = t.max(0.0) as u64;
    let (h, m, s) = (t / 3600, (t % 3600) / 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

// ---------------------------------------------------------------- мелкие помощники

struct Rng(u32);
impl Rng {
    fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    fn int(&mut self, a: u8, b: u8) -> u8 {
        self.range(a as f32, b as f32 + 0.999) as u8
    }
}

fn col(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a)
}

fn solid(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

fn shaded(s: Shader<'static>) -> Paint<'static> {
    let mut p = Paint::default();
    p.shader = s;
    p.anti_alias = true;
    p
}

fn stops(v: &[(f32, Color)]) -> Vec<GradientStop> {
    v.iter().map(|(p, c)| GradientStop::new(*p, *c)).collect()
}

fn lin(x0: f32, y0: f32, x1: f32, y1: f32, st: &[(f32, Color)]) -> Paint<'static> {
    LinearGradient::new(
        Point::from_xy(x0, y0),
        Point::from_xy(x1, y1),
        stops(st),
        SpreadMode::Pad,
        Transform::identity(),
    )
    .map(shaded)
    .unwrap_or_else(|| solid(st[0].1))
}

fn rad(cx: f32, cy: f32, r: f32, st: &[(f32, Color)]) -> Paint<'static> {
    RadialGradient::new(
        Point::from_xy(cx, cy),
        Point::from_xy(cx, cy),
        r,
        stops(st),
        SpreadMode::Pad,
        Transform::identity(),
    )
    .map(shaded)
    .unwrap_or_else(|| solid(st[0].1))
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.01);
    let k = 0.552_284_7 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish().unwrap()
}

fn rrc(r: Rc, rad: f32) -> Path {
    rrect(r.x, r.y, r.w, r.h, rad)
}

fn poly(pts: &[(f32, f32)]) -> Path {
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for p in &pts[1..] {
        pb.line_to(p.0, p.1);
    }
    pb.close();
    pb.finish().unwrap()
}

fn circle(cx: f32, cy: f32, r: f32) -> Path {
    PathBuilder::from_circle(cx, cy, r).unwrap()
}

fn oval(cx: f32, cy: f32, rx: f32, ry: f32) -> Path {
    PathBuilder::from_oval(Rect::from_xywh(cx - rx, cy - ry, rx * 2.0, ry * 2.0).unwrap()).unwrap()
}

fn line_path(x1: f32, y1: f32, x2: f32, y2: f32) -> Path {
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    pb.finish().unwrap()
}

/// Дуга как ломаная (углы в радианах, экранные координаты).
fn arc_path(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Path {
    let mut pb = PathBuilder::new();
    let n = 12;
    for i in 0..=n {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.finish().unwrap()
}

/// Точка и направление на периметре скруглённого прямоугольника (t = 0..1).
fn ring_point(x: f32, y: f32, w: f32, h: f32, r: f32, t: f32) -> (f32, f32, f32) {
    let (sw, sh, arc) = (w - 2.0 * r, h - 2.0 * r, FRAC_PI_2 * r);
    let segs = [sw, arc, sh, arc, sw, arc, sh, arc];
    let total: f32 = segs.iter().sum();
    let mut d = t.rem_euclid(1.0) * total;
    for (i, &l) in segs.iter().enumerate() {
        if d <= l || i == 7 {
            let u = if l > 0.0 { (d / l).min(1.0) } else { 0.0 };
            return match i {
                0 => (x + r + u * sw, y, 0.0),
                1 => {
                    let a = -FRAC_PI_2 + u * FRAC_PI_2;
                    (x + w - r + r * a.cos(), y + r + r * a.sin(), a + FRAC_PI_2)
                }
                2 => (x + w, y + r + u * sh, FRAC_PI_2),
                3 => {
                    let a = u * FRAC_PI_2;
                    (x + w - r + r * a.cos(), y + h - r + r * a.sin(), a + FRAC_PI_2)
                }
                4 => (x + w - r - u * sw, y + h, PI),
                5 => {
                    let a = FRAC_PI_2 + u * FRAC_PI_2;
                    (x + r + r * a.cos(), y + h - r + r * a.sin(), a + FRAC_PI_2)
                }
                6 => (x, y + h - r - u * sh, -FRAC_PI_2),
                _ => {
                    let a = PI + u * FRAC_PI_2;
                    (x + r + r * a.cos(), y + r + r * a.sin(), a + FRAC_PI_2)
                }
            };
        }
        d -= l;
    }
    (x, y, 0.0)
}

fn note_paths(cx: f32, cy: f32, u: f32) -> Vec<Path> {
    vec![
        oval(cx - 0.3 * u, cy + 0.55 * u, 0.5 * u, 0.38 * u),
        poly(&[
            (cx + 0.14 * u, cy - 0.85 * u),
            (cx + 0.28 * u, cy - 0.85 * u),
            (cx + 0.28 * u, cy + 0.6 * u),
            (cx + 0.14 * u, cy + 0.6 * u),
        ]),
        poly(&[
            (cx + 0.28 * u, cy - 0.85 * u),
            (cx + 0.95 * u, cy - 0.45 * u),
            (cx + 0.95 * u, cy - 0.05 * u),
            (cx + 0.28 * u, cy - 0.4 * u),
        ]),
    ]
}

fn icon_paths(kind: &str, cx: f32, cy: f32, u: f32) -> Vec<Path> {
    let b = |x: f32, y: f32, w: f32, h: f32| rrect(cx + x * u, cy + y * u, w * u, h * u, 0.12 * u);
    let p = |v: &[(f32, f32)]| poly(&v.iter().map(|(x, y)| (cx + x * u, cy + y * u)).collect::<Vec<_>>());
    match kind {
        "play" => vec![p(&[(-0.55, -0.85), (0.9, 0.0), (-0.55, 0.85)])],
        "pause" => vec![b(-0.7, -0.85, 0.5, 1.7), b(0.2, -0.85, 0.5, 1.7)],
        "next" => vec![p(&[(-0.85, -0.8), (0.4, 0.0), (-0.85, 0.8)]), b(0.5, -0.8, 0.3, 1.6)],
        _ => vec![p(&[(0.85, -0.8), (-0.4, 0.0), (0.85, 0.8)]), b(-0.8, -0.8, 0.3, 1.6)],
    }
}

// ---------------------------------------------------------------- холст

struct Cv {
    pm: Pixmap,
    ts: Transform,
    clip: Option<Mask>,
    k: f32,
}

impl Cv {
    fn new(w: u32, h: u32, k: f32) -> Cv {
        Cv { pm: Pixmap::new(w, h).unwrap(), ts: Transform::from_scale(k, k), clip: None, k }
    }
    fn fill(&mut self, p: &Path, paint: &Paint) {
        self.pm.fill_path(p, paint, FillRule::Winding, self.ts, self.clip.as_ref());
    }
    fn fillc(&mut self, p: &Path, c: Color) {
        self.fill(p, &solid(c));
    }
    fn stroke(&mut self, p: &Path, paint: &Paint, w: f32) {
        let s = Stroke { width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        self.pm.stroke_path(p, paint, &s, self.ts, self.clip.as_ref());
    }
    fn strokec(&mut self, p: &Path, c: Color, w: f32) {
        self.stroke(p, &solid(c), w);
    }
    fn clip_to(&mut self, ps: &[&Path]) {
        let mut m = Mask::new(self.pm.width(), self.pm.height()).unwrap();
        for p in ps {
            m.fill_path(p, FillRule::Winding, true, self.ts);
        }
        self.clip = Some(m);
    }
    fn unclip(&mut self) {
        self.clip = None;
    }
    /// Рисует содержимое отдельным слоем и накладывает с прозрачностью.
    fn layer(&mut self, opacity: f32, f: impl FnOnce(&mut Cv)) {
        let mut l = Cv::new(self.pm.width(), self.pm.height(), self.k);
        f(&mut l);
        let pp = PixmapPaint { opacity, ..PixmapPaint::default() };
        self.pm.draw_pixmap(0, 0, l.pm.as_ref(), &pp, Transform::identity(), None);
    }
}

// ---------------------------------------------------------------- шрифты и текст

pub struct Fonts {
    reg: Option<Font>,
    bold: Option<Font>,
}

fn win_font(name: &str) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    format!("{root}\\Fonts\\{name}")
}

fn load_font(paths: &[String]) -> Option<Font> {
    for p in paths {
        if let Ok(bytes) = std::fs::read(p) {
            if let Ok(f) = Font::from_bytes(bytes, FontSettings::default()) {
                return Some(f);
            }
        }
    }
    None
}

fn fonts_for(theme: &str) -> Fonts {
    let dv = |n: &str| format!("/usr/share/fonts/truetype/dejavu/{n}");
    let (reg, bold): (Vec<String>, Vec<String>) = match theme {
        "tape" => (
            vec![win_font("cour.ttf"), win_font("consola.ttf"), dv("DejaVuSansMono.ttf")],
            vec![win_font("courbd.ttf"), win_font("consolab.ttf"), dv("DejaVuSansMono-Bold.ttf")],
        ),
        "neon" => (
            vec![win_font("bahnschrift.ttf"), win_font("segoeui.ttf"), dv("DejaVuSans.ttf")],
            vec![win_font("segoeuib.ttf"), win_font("bahnschrift.ttf"), dv("DejaVuSans-Bold.ttf")],
        ),
        _ => (
            vec![win_font("segoeui.ttf"), win_font("arial.ttf"), dv("DejaVuSans.ttf")],
            vec![win_font("segoeuib.ttf"), win_font("arialbd.ttf"), dv("DejaVuSans-Bold.ttf")],
        ),
    };
    Fonts { reg: load_font(&reg), bold: load_font(&bold) }
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Left,
    Right,
}

fn text_width(f: &Font, s: &str, px: f32) -> f32 {
    s.chars().map(|c| f.metrics(c, px).advance_width).sum()
}

fn elide(f: &Font, s: &str, px: f32, max: f32) -> String {
    if text_width(f, s, px) <= max {
        return s.to_string();
    }
    let mut v: Vec<char> = s.chars().collect();
    while !v.is_empty() {
        v.pop();
        let t: String = v.iter().collect::<String>() + "…";
        if text_width(f, &t, px) <= max {
            return t;
        }
    }
    String::new()
}

fn blit_text(cv: &mut Cv, f: &Font, s: &str, ps: f32, x: f32, baseline: f32, c: (u8, u8, u8, u8)) {
    let (pw, ph) = (cv.pm.width() as i32, cv.pm.height() as i32);
    let mut pen = x;
    for ch in s.chars() {
        let (m, bmp) = f.rasterize(ch, ps);
        let gx = (pen + m.xmin as f32).round() as i32;
        let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
        let data = cv.pm.data_mut();
        for row in 0..m.height as i32 {
            let y = gy + row;
            if y < 0 || y >= ph {
                continue;
            }
            for colm in 0..m.width as i32 {
                let xx = gx + colm;
                if xx < 0 || xx >= pw {
                    continue;
                }
                let cov = bmp[(row as usize) * m.width + colm as usize] as f32 / 255.0;
                if cov <= 0.0 {
                    continue;
                }
                let a = cov * c.3 as f32 / 255.0;
                let i = ((y * pw + xx) * 4) as usize;
                for (k, v) in [c.0, c.1, c.2].into_iter().enumerate() {
                    let d = data[i + k] as f32;
                    data[i + k] = (v as f32 * a + d * (1.0 - a)).round().min(255.0) as u8;
                }
                let d = data[i + 3] as f32;
                data[i + 3] = (255.0 * a + d * (1.0 - a)).round().min(255.0) as u8;
            }
        }
        pen += m.advance_width;
    }
}

fn draw_text(cv: &mut Cv, font: &Option<Font>, s: &str, px: f32, r: Rc, color: (u8, u8, u8, u8), al: Align) {
    let Some(f) = font else { return };
    let ps = px * cv.k;
    let max = r.w * cv.k;
    let t = elide(f, s, ps, max);
    if t.is_empty() {
        return;
    }
    let w = text_width(f, &t, ps);
    let x = if al == Align::Right { (r.right() * cv.k) - w } else { r.x * cv.k };
    let (asc, desc) = f.horizontal_line_metrics(ps).map(|m| (m.ascent, m.descent)).unwrap_or((ps * 0.8, -ps * 0.2));
    let base = r.cy() * cv.k + (asc + desc) / 2.0;
    blit_text(cv, f, &t, ps, x, base + cv.k, (0, 0, 0, 150));
    blit_text(cv, f, &t, ps, x, base, color);
}

// ---------------------------------------------------------------- рендерер

pub struct Renderer {
    pub theme: String,
    pub alpha: f32,
    k: f32,
    bg: Option<Pixmap>,
    frame: Option<Pixmap>,
    fonts: Fonts,
}

impl Renderer {
    pub fn new(theme: &str, alpha: f32, k: f32) -> Renderer {
        Renderer { theme: theme.into(), alpha, k, bg: None, frame: None, fonts: fonts_for(theme) }
    }
    pub fn size_px(&self) -> (u32, u32) {
        ((W * self.k).round().max(1.0) as u32, (H * self.k).round().max(1.0) as u32)
    }
    pub fn scale(&self) -> f32 {
        self.k
    }
    pub fn set_theme(&mut self, theme: &str) {
        if self.theme != theme {
            self.theme = theme.into();
            self.fonts = fonts_for(theme);
            self.bg = None;
        }
    }
    pub fn set_alpha(&mut self, a: f32) {
        self.alpha = a;
        self.bg = None;
    }
    pub fn set_scale(&mut self, k: f32) {
        if (self.k - k).abs() > 0.001 {
            self.k = k;
            self.bg = None;
        }
    }

    fn text_colors(&self) -> ((u8, u8, u8, u8), (u8, u8, u8, u8)) {
        match self.theme.as_str() {
            "tape" => ((240, 228, 202, 247), (208, 192, 164, 205)),
            "neon" => ((246, 249, 255, 247), (150, 225, 255, 190)),
            _ => ((255, 255, 255, 242), (255, 255, 255, 165)),
        }
    }

    pub fn render(&mut self, v: &View) -> &Pixmap {
        let (pw, ph) = self.size_px();
        if self.bg.is_none() {
            let mut cv = Cv::new(pw, ph, self.k);
            match self.theme.as_str() {
                "tape" => bg_tape(&mut cv, self.alpha),
                "neon" => bg_neon(&mut cv, self.alpha),
                _ => bg_glass(&mut cv, self.alpha),
            }
            self.bg = Some(cv.pm);
        }
        let mut cv = Cv::new(pw, ph, self.k);
        cv.pm = self.bg.as_ref().unwrap().clone();
        let style = self.theme.clone();
        let st = style.as_str();

        draw_cover(&mut cv, st, v);
        let (tc, sc) = self.text_colors();
        let title = if v.has_session { if v.title.is_empty() { "Без названия" } else { v.title } } else { "Ничего не играет" };
        draw_text(&mut cv, &self.fonts.bold, title, 14.0, TITLE, tc, Align::Left);
        draw_text(&mut cv, &self.fonts.reg, v.artist, 12.0, ARTIST, sc, Align::Left);

        let dur = v.dur;
        let ratio = v.seek_drag.unwrap_or(if dur > 0.0 { (v.pos / dur) as f32 } else { 0.0 }).clamp(0.0, 1.0);
        let dim_all = !v.has_session;
        let dim_seek = !v.can_seek;
        let alpha_all = if dim_all { 0.45 } else { 1.0 };
        cv.layer(alpha_all, |l| {
            for h in [Hit::Prev, Hit::Play, Hit::Next] {
                draw_button(l, st, h, v);
            }
            draw_speaker(l, st, v.vol);
            draw_slider(l, st, VOL, v.vol, 6.0, 4.0, false);
        });
        cv.layer(if dim_seek { 0.55 * alpha_all } else { alpha_all }, |l| {
            draw_slider(l, st, SEEK, ratio, 7.0, 5.0, st == "tape");
        });

        let cur = if v.seek_drag.is_some() { ratio as f64 * dur } else { v.pos };
        let left = if v.has_session { fmt_time(cur) } else { "-:--".into() };
        let right = if dur > 0.0 { fmt_time(dur) } else { "-:--".into() };
        draw_text(&mut cv, &self.fonts.reg, &left, 11.0, T_LEFT, sc, Align::Left);
        draw_text(&mut cv, &self.fonts.reg, &right, 11.0, T_RIGHT, sc, Align::Right);

        self.frame = Some(cv.pm);
        self.frame.as_ref().unwrap()
    }
}

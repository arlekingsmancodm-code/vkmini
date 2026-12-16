//! Рисование трёх тем: фон, обложка-заглушка, кнопки, ползунки.

use super::*;

pub(super) fn bg_glass(cv: &mut Cv, a: f32) {
    let body = rrect(0.75, 0.75, W - 1.5, H - 1.5, RAD);
    cv.fillc(&body, col(22, 24, 34, (255.0 * a) as u8));
    let sheen = lin(0.0, 0.0, 0.0, H, &[(0.0, col(255, 255, 255, 38)), (0.5, col(255, 255, 255, 8)), (1.0, col(255, 255, 255, 0))]);
    cv.fill(&body, &sheen);
    cv.strokec(&body, col(255, 255, 255, 105), 1.2);
}

fn neon_grad(al: u8) -> Paint<'static> {
    lin(0.0, 0.0, W, H, &[(0.0, col(0, 229, 255, al)), (0.55, col(140, 80, 255, al)), (1.0, col(255, 45, 170, al))])
}

pub(super) fn bg_neon(cv: &mut Cv, a: f32) {
    let path = rrect(4.0, 4.0, W - 8.0, H - 8.0, RAD - 4.0);
    cv.fillc(&path, col(16, 10, 32, (255.0 * a) as u8));
    cv.fill(&path, &neon_grad((40.0 * a) as u8));
    for (w, al) in [(9.0, 16u8), (6.0, 30), (3.6, 58)] {
        cv.stroke(&path, &neon_grad(al), w);
    }
    cv.stroke(&path, &neon_grad(240), 1.6);
}

pub(super) fn bg_tape(cv: &mut Cv, a: f32) {
    let (rx, ry, rw, rh, rr) = (3.0, 3.0, W - 6.0, H - 6.0, RAD - 3.0);
    let ring = rrect(rx, ry, rw, rh, rr);
    cv.fillc(&ring, col(78, 66, 54, (255.0 * a) as u8));
    let g = lin(
        0.0,
        0.0,
        W,
        H,
        &[
            (0.00, col(176, 166, 150, 238)),
            (0.30, col(214, 198, 168, 238)),
            (0.62, col(146, 136, 124, 238)),
            (1.00, col(192, 176, 148, 238)),
        ],
    );
    cv.stroke(&ring, &g, 6.0);
    cv.strokec(&rrect(0.6, 0.6, W - 1.2, H - 1.2, RAD), col(46, 36, 28, 215), 1.1);
    cv.strokec(&rrect(6.0, 6.0, W - 12.0, H - 12.0, RAD - 6.0), col(46, 36, 28, 195), 1.0);
    cv.strokec(&rrect(1.7, 1.7, W - 3.4, H - 3.4, RAD - 1.5), col(255, 248, 230, 75), 1.0);

    let mut rng = Rng(0x9E37_79B9);
    // пятна и потёртости
    for _ in 0..6 {
        let (px, py, _) = ring_point(rx, ry, rw, rh, rr, rng.f());
        let r = rng.range(9.0, 17.0);
        let paint = rad(px, py, r, &[(0.0, col(92, 72, 52, 52)), (1.0, col(92, 72, 52, 0))]);
        cv.fill(&circle(px, py, r), &paint);
    }
    // крапинки
    for _ in 0..280 {
        let (px, py, ang) = ring_point(rx, ry, rw, rh, rr, rng.f());
        let off = rng.range(-2.4, 2.4);
        let (nx, ny) = ((ang + FRAC_PI_2).cos(), (ang + FRAC_PI_2).sin());
        let c = if rng.f() < 0.55 { col(238, 228, 206, rng.int(60, 150)) } else { col(58, 46, 36, rng.int(50, 125)) };
        let r = rng.range(0.3, 1.0);
        cv.fillc(&circle(px + nx * off, py + ny * off, r), c);
    }
    // царапины
    for _ in 0..30 {
        let (px, py, ang) = ring_point(rx, ry, rw, rh, rr, rng.f());
        let a0 = ang + rng.range(-0.5, 0.5);
        let ln = rng.range(3.0, 10.0);
        let c = if rng.f() < 0.6 { col(240, 230, 208, rng.int(70, 140)) } else { col(52, 40, 30, rng.int(70, 130)) };
        let w = rng.range(0.5, 0.9);
        cv.strokec(&line_path(px, py, px + a0.cos() * ln, py + a0.sin() * ln), c, w);
    }
}

// ---------------------------------------------------------------- обложка (заглушка, чтобы не тратить память)

pub(super) fn draw_cover(cv: &mut Cv, st: &str, v: &View) {
    let r = COVER;
    let path = rrc(r, 18.0);
    let c = (r.cx(), r.cy());
    match st {
        "tape" => {
            cv.fillc(&path, col(88, 74, 58, 235));
            cv.fillc(&rrc(Rc::new(r.x + 6.0, r.y + 12.0, r.w - 12.0, r.h - 24.0), 6.0), col(206, 190, 158, 240));
            cv.fillc(&rrc(Rc::new(r.x + 12.0, r.y + 22.0, r.w - 24.0, 20.0), 10.0), col(52, 42, 34, 235));
            for dx in [-12.0, 12.0] {
                let (rx, ry) = (c.0 + dx, r.y + 32.0);
                cv.fillc(&circle(rx, ry, 7.5), col(214, 200, 172, 255));
                for k in 0..3 {
                    let a = ((v.pos as f32) * 40.0 + k as f32 * 120.0).to_radians();
                    cv.strokec(&line_path(rx, ry, rx + a.cos() * 6.5, ry + a.sin() * 6.5), col(60, 48, 38, 255), 1.4);
                }
            }
            cv.strokec(&line_path(r.x + 14.0, r.y + 50.0, r.right() - 14.0, r.y + 50.0), col(90, 70, 52, 170), 1.0);
            let gg = lin(
                r.x,
                r.y,
                r.right(),
                r.bottom(),
                &[(0.0, col(212, 196, 166, 255)), (0.5, col(150, 138, 122, 255)), (1.0, col(196, 180, 150, 255))],
            );
            cv.stroke(&rrect(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, 17.5), &gg, 3.2);
            cv.strokec(&rrect(r.x - 1.2, r.y - 1.2, r.w + 2.4, r.h + 2.4, 19.0), col(46, 36, 28, 210), 1.0);
        }
        "neon" => {
            cv.fill(&path, &lin(r.x, r.y, r.right(), r.bottom(), &[(0.0, col(0, 229, 255, 70)), (1.0, col(255, 45, 170, 90))]));
            for p in note_paths(c.0, c.1, 15.0) {
                cv.fillc(&p, col(255, 255, 255, 225));
            }
            for (w, al) in [(6.0, 30u8), (3.0, 70)] {
                cv.strokec(&path, col(0, 229, 255, al), w);
            }
            cv.strokec(&path, col(120, 240, 255, 230), 1.2);
        }
        _ => {
            cv.fill(&path, &lin(r.x, r.y, r.right(), r.bottom(), &[(0.0, col(120, 130, 255, 120)), (1.0, col(255, 110, 180, 120))]));
            for p in note_paths(c.0, c.1, 15.0) {
                cv.fillc(&p, col(255, 255, 255, 225));
            }
            cv.strokec(&path, col(255, 255, 255, 80), 1.0);
        }
    }
}

// ---------------------------------------------------------------- кнопки

pub(super) fn draw_button(cv: &mut Cv, st: &str, h: Hit, v: &View) {
    let r = match h {
        Hit::Prev => PREV,
        Hit::Next => NEXT,
        _ => PLAY,
    };
    let kind = match h {
        Hit::Prev => "prev",
        Hit::Next => "next",
        _ => {
            if v.playing {
                "pause"
            } else {
                "play"
            }
        }
    };
    let (hov, prs) = (v.hover == h, v.pressed == h);
    let is_play = h == Hit::Play;
    let u = if is_play { 8.5 } else { 6.5 };
    let (cx, cy) = (r.cx(), r.cy());

    match st {
        "tape" => {
            let down = prs || (is_play && v.playing); // PLAY на магнитофоне остаётся нажатым
            let radius = if is_play { 10.0 } else { 8.0 };
            let ry = if down { r.y + 1.6 } else { r.y };
            if !down {
                cv.fillc(&rrect(r.x, r.y + 2.2, r.w, r.h, radius), col(0, 0, 0, 110));
            }
            let ((tr, tg, tb), (br, bg, bb)) = if down {
                ((190, 174, 146), (128, 110, 84))
            } else if hov {
                ((230, 217, 192), (166, 148, 120))
            } else {
                ((216, 202, 176), (150, 132, 104))
            };
            let body = rrect(r.x, ry, r.w, r.h, radius);
            cv.fill(&body, &lin(0.0, ry, 0.0, ry + r.h, &[(0.0, col(tr, tg, tb, 242)), (1.0, col(br, bg, bb, 242))]));
            cv.strokec(&body, col(58, 44, 32, 235), 1.2);
            cv.strokec(&line_path(r.x + radius * 0.7, ry + 1.7, r.right() - radius * 0.7, ry + 1.7), col(255, 250, 235, 110), 1.0);

            // потёртости (одни и те же для каждой кнопки)
            let mut rng = Rng(match h {
                Hit::Prev => 0x1234_5671,
                Hit::Next => 0x7654_3213,
                _ => 0x0BAD_CAFE,
            });
            cv.clip_to(&[&body]);
            for _ in 0..11 {
                let (x1, y1) = (rng.f(), rng.f());
                let (a, ln) = (rng.range(-0.6, 0.6), rng.range(0.12, 0.4));
                let light = rng.f() < 0.6;
                let al = rng.int(55, 125);
                let w = rng.range(0.5, 0.9);
                let (x2, y2) = (x1 + a.cos() * ln, y1 + a.sin() * ln * 0.8);
                let c = if light { col(244, 234, 210, al) } else { col(70, 54, 40, al) };
                cv.strokec(&line_path(r.x + x1 * r.w, ry + y1 * r.h, r.x + x2 * r.w, ry + y2 * r.h), c, w);
            }
            for _ in 0..4 {
                let pick = |rng: &mut Rng| match (rng.f() * 3.0) as u32 {
                    0 => 0.0,
                    1 => 1.0,
                    _ => rng.f(),
                };
                let (bx, by) = (pick(&mut rng), pick(&mut rng));
                let br_ = rng.range(0.18, 0.4) * r.w;
                let (px, py) = (r.x + bx * r.w, ry + by * r.h);
                cv.fill(&circle(px, py, br_), &rad(px, py, br_, &[(0.0, col(240, 230, 206, 85)), (1.0, col(240, 230, 206, 0))]));
            }
            cv.unclip();

            let icon_c = if is_play { col(128, 44, 32, 225) } else { col(52, 38, 28, 220) };
            let ic = icon_paths(kind, r.cx(), ry + r.h / 2.0, u);
            for p in &ic {
                cv.fillc(p, icon_c);
            }
            cv.clip_to(&ic.iter().collect::<Vec<_>>());
            for _ in 0..3 {
                let (sx, sy, sr) = (rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(0.12, 0.35));
                cv.fillc(&oval(r.cx() + sx * u, ry + r.h / 2.0 + sy * u, sr * u, sr * u * 0.8), col(186, 168, 138, 120));
            }
            cv.unclip();
        }
        "neon" => {
            if is_play {
                let c = circle(cx, cy, 17.0);
                if hov || prs {
                    cv.fillc(&c, col(0, 229, 255, if prs { 60 } else { 34 }));
                }
                for (w, al) in [(7.0, 26u8), (4.2, 64)] {
                    cv.strokec(&c, col(0, 229, 255, al), w);
                }
                cv.strokec(&c, col(110, 242, 255, 255), 1.6);
            } else if hov || prs {
                cv.fillc(&rrc(r, 12.0), col(0, 229, 255, if prs { 50 } else { 28 }));
            }
            for p in icon_paths(kind, cx, cy, u) {
                cv.strokec(&p, col(0, 229, 255, 70), 4.2);
                cv.fillc(&p, col(196, 250, 255, 248));
            }
        }
        _ => {
            if is_play {
                let a = if prs { 190 } else if hov { 255 } else { 238 };
                cv.fillc(&circle(cx, cy, 17.0), col(255, 255, 255, a));
                for p in icon_paths(kind, cx, cy, u) {
                    cv.fillc(&p, col(22, 24, 34, 245));
                }
            } else {
                if hov || prs {
                    cv.fillc(&rrc(r, 13.0), col(255, 255, 255, if prs { 70 } else { 38 }));
                }
                for p in icon_paths(kind, cx, cy, u) {
                    cv.fillc(&p, col(255, 255, 255, 240));
                }
            }
        }
    }
}

pub(super) fn draw_speaker(cv: &mut Cv, st: &str, vol: f32) {
    let (cx, cy) = (MUTE.cx() - 1.0, MUTE.cy());
    let u = 7.0;
    let c = match st {
        "tape" => col(232, 220, 196, 235),
        "neon" => col(150, 240, 255, 245),
        _ => col(255, 255, 255, 225),
    };
    let body = poly(
        &[(-1.0, -0.35), (-0.45, -0.35), (0.2, -0.9), (0.2, 0.9), (-0.45, 0.35), (-1.0, 0.35)]
            .iter()
            .map(|(x, y)| (cx + x * u, cy + y * u))
            .collect::<Vec<_>>(),
    );
    if st == "neon" {
        cv.strokec(&body, col(0, 229, 255, 70), 3.6);
    }
    cv.fillc(&body, c);
    if vol < 0.02 {
        cv.strokec(&line_path(cx + 0.6 * u, cy - 0.5 * u, cx + 1.4 * u, cy + 0.5 * u), c, 1.5);
        cv.strokec(&line_path(cx + 0.6 * u, cy + 0.5 * u, cx + 1.4 * u, cy - 0.5 * u), c, 1.5);
    } else {
        for i in 1..=2 {
            if vol > (i as f32 - 1.0) * 0.5 + 0.02 {
                let r = 0.6 * u * i as f32;
                cv.strokec(&arc_path(cx + 0.2 * u, cy, r, -42f32.to_radians(), 42f32.to_radians()), c, 1.5);
            }
        }
    }
}

pub(super) fn draw_slider(cv: &mut Cv, st: &str, r: Rc, v: f32, knob: f32, h: f32, ticks: bool) {
    let (x0, x1) = (r.x + 7.0, r.right() - 7.0);
    let cy = r.cy();
    let xp = x0 + (x1 - x0) * v.clamp(0.0, 1.0);
    let groove = Rc::new(x0 - 3.0, cy - h / 2.0, x1 - x0 + 6.0, h);
    let fill = Rc::new(x0 - 3.0, cy - h / 2.0, (xp - x0 + 3.0).max(h), h);
    match st {
        "tape" => {
            if ticks {
                for i in 0..13 {
                    let x = x0 + (x1 - x0) * i as f32 / 12.0;
                    let top = cy - h / 2.0 - 5.5;
                    let bot = cy - h / 2.0 - if i % 3 != 0 { 3.0 } else { 1.5 };
                    cv.strokec(&line_path(x, top, x, bot), col(214, 200, 172, 110), 1.0);
                }
            }
            cv.fillc(&rrc(groove.adj(-1.0, -1.0, 1.0, 1.0), h), col(30, 24, 19, 225));
            let g = lin(groove.x, 0.0, groove.right(), 0.0, &[(0.0, col(166, 126, 78, 255)), (1.0, col(220, 184, 128, 255))]);
            cv.fill(&rrc(fill, h / 2.0), &g);
            let kn = rad(xp - 2.0, cy - 2.0, knob * 1.6, &[(0.0, col(240, 232, 212, 255)), (0.55, col(158, 144, 118, 255)), (1.0, col(96, 84, 66, 255))]);
            cv.fill(&circle(xp, cy, knob), &kn);
            cv.strokec(&circle(xp, cy, knob), col(48, 38, 28, 230), 1.1);
            cv.strokec(&line_path(xp - knob * 0.55, cy, xp + knob * 0.55, cy), col(60, 48, 36, 150), 1.0);
        }
        "neon" => {
            cv.fillc(&rrc(groove, h / 2.0), col(255, 255, 255, 34));
            let glow = lin(x0, 0.0, x1, 0.0, &[(0.0, col(0, 229, 255, 60)), (1.0, col(255, 45, 170, 60))]);
            cv.fill(&rrc(fill.adj(0.0, -2.0, 0.0, 2.0), h), &glow);
            let g = lin(x0, 0.0, x1, 0.0, &[(0.0, col(0, 229, 255, 255)), (1.0, col(255, 45, 170, 255))]);
            cv.fill(&rrc(fill, h / 2.0), &g);
            cv.fillc(&circle(xp, cy, knob + 3.0), col(255, 255, 255, 50));
            cv.fillc(&circle(xp, cy, knob - 1.5), col(245, 252, 255, 255));
        }
        _ => {
            cv.fillc(&rrc(groove, h / 2.0), col(255, 255, 255, 52));
            cv.fillc(&rrc(fill, h / 2.0), col(255, 255, 255, 238));
            cv.fillc(&circle(xp, cy, knob - 1.0), col(255, 255, 255, 255));
        }
    }
}

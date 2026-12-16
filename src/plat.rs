//! Всё, что зависит от ОС. Windows: полупрозрачное окно без фокуса (UpdateLayeredWindow),
//! контекстное меню и определение активной игры. На других ОС - заглушки, чтобы проект
//! собирался и тестировался (приложение рассчитано на Windows).

use std::path::PathBuf;
use std::sync::Mutex;
use tiny_skia::Pixmap;
use winit::window::Window;

#[derive(Clone, Debug, PartialEq)]
pub struct GameInfo {
    pub exe: String,
    pub title: String,
    pub place: Option<String>,
}

/// Пункт меню. id == 0 - разделитель.
pub struct MenuItem {
    pub id: u32,
    pub label: String,
    pub checked: bool,
    pub enabled: bool,
}

impl MenuItem {
    pub fn new(id: u32, label: impl Into<String>, checked: bool) -> MenuItem {
        MenuItem { id, label: label.into(), checked, enabled: true }
    }
    pub fn sep() -> MenuItem {
        MenuItem { id: 0, label: String::new(), checked: false, enabled: true }
    }
}

// ---------------------------------------------------------------- Roblox: id игры из лога

static RB_CACHE: Mutex<Option<(PathBuf, u64, Option<String>)>> = Mutex::new(None);

pub fn parse_roblox_place(log: &str) -> Option<String> {
    let i = log.rfind("! Joining game '")?;
    let rest = &log[i..];
    let j = rest.find("' place ")?;
    let digits: String = rest[j + 8..].chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        Some(digits)
    }
}

pub fn roblox_place() -> Option<String> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let dir = PathBuf::from(base).join("Roblox").join("logs");
    let newest = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().map(|x| x == "log").unwrap_or(false))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)?
        .1;
    let len = std::fs::metadata(&newest).ok()?.len();
    let mut cache = RB_CACHE.lock().ok()?;
    if let Some((p, l, place)) = cache.as_ref() {
        if *p == newest && *l == len {
            return place.clone();
        }
    }
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(&newest).ok()?;
    f.seek(SeekFrom::Start(len.saturating_sub(256 * 1024))).ok()?;
    let mut data = Vec::new();
    f.read_to_end(&mut data).ok()?;
    let place = parse_roblox_place(&String::from_utf8_lossy(&data));
    *cache = Some((newest, len, place.clone()));
    place
}

// ---------------------------------------------------------------- Windows

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HWND, POINT, SIZE};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    };
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

    const CF_UNICODETEXT: u32 = 13;

    /// Текст из буфера обмена (до 100 000 символов).
    pub fn clipboard_text() -> Option<String> {
        unsafe {
            if OpenClipboard(null_mut()) == 0 {
                return None;
            }
            let mut out = None;
            let h = GetClipboardData(CF_UNICODETEXT);
            if !h.is_null() {
                let p = GlobalLock(h) as *const u16;
                if !p.is_null() {
                    let mut n = 0usize;
                    while n < 100_000 && *p.add(n) != 0 {
                        n += 1;
                    }
                    out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                    GlobalUnlock(h);
                }
            }
            CloseClipboard();
            out
        }
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, GetForegroundWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, TrackPopupMenu, UpdateLayeredWindow, GWL_EXSTYLE,
        MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        TPM_NONOTIFY, TPM_RETURNCMD, ULW_ALPHA, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    /// Стили, без которых плеер не работает (прозрачность, без фокуса, без иконки в панели задач).
    const EX_ADD: u32 = WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;

    static LOGGED: AtomicU32 = AtomicU32::new(0);

    /// Короткий лог ошибок (первые 20) рядом с config.json.
    fn log(msg: &str) {
        if LOGGED.fetch_add(1, Ordering::Relaxed) >= 20 {
            return;
        }
        let p = crate::config::config_path().with_file_name("log.txt");
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{msg}");
        }
    }
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    fn hwnd_of(w: &Window) -> Option<HWND> {
        match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
            _ => None,
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Окно с попиксельной прозрачностью: не берёт фокус, не видно в панели задач, поверх всех окон.
    pub struct Surface {
        hwnd: HWND,
        dc: HDC,
        bmp: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u8,
        w: i32,
        h: i32,
    }

    impl Surface {
        pub fn new(window: &Window) -> Option<Surface> {
            let hwnd = hwnd_of(window)?;
            unsafe {
                let dc = CreateCompatibleDC(null_mut());
                if dc.is_null() {
                    return None;
                }
                let s = Surface { hwnd, dc, bmp: null_mut(), old: null_mut(), bits: null_mut(), w: 0, h: 0 };
                s.ensure_styles();
                Some(s)
            }
        }

        /// winit сам перезаписывает стили окна при любом изменении своих флагов (например, при показе окна)
        /// и стирает прозрачность. Поэтому перед каждым кадром проверяем стили и возвращаем нужные.
        fn ensure_styles(&self) {
            unsafe {
                let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
                if (ex as u32) & EX_ADD != EX_ADD {
                    SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | EX_ADD as isize);
                    SetWindowPos(self.hwnd, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
                }
            }
        }

        fn ensure(&mut self, w: i32, h: i32) -> bool {
            if !self.bmp.is_null() && self.w == w && self.h == h {
                return true;
            }
            unsafe {
                if !self.bmp.is_null() {
                    SelectObject(self.dc, self.old);
                    DeleteObject(self.bmp as HGDIOBJ);
                    self.bmp = null_mut();
                }
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader = BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // сверху вниз
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                };
                let mut bits: *mut c_void = null_mut();
                let bmp = CreateDIBSection(self.dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bmp.is_null() || bits.is_null() {
                    return false;
                }
                self.old = SelectObject(self.dc, bmp as HGDIOBJ);
                self.bmp = bmp;
                self.bits = bits as *mut u8;
                self.w = w;
                self.h = h;
            }
            true
        }

        /// Выводит картинку (premultiplied RGBA) в окно, позиция окна не меняется.
        pub fn present(&mut self, pm: &Pixmap) {
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            self.ensure_styles();
            if !self.ensure(w, h) {
                log("не удалось создать буфер кадра (CreateDIBSection)");
                return;
            }
            let src = pm.data();
            unsafe {
                let dst = std::slice::from_raw_parts_mut(self.bits, (w * h * 4) as usize);
                for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
                let size = SIZE { cx: w, cy: h };
                let origin = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                let ok = UpdateLayeredWindow(self.hwnd, null_mut(), null(), &size, self.dc, &origin, 0, &blend, ULW_ALPHA);
                if ok == 0 {
                    log(&format!("UpdateLayeredWindow не сработал, код ошибки {}", GetLastError()));
                }
            }
        }
    }

    impl Drop for Surface {
        fn drop(&mut self) {
            unsafe {
                if !self.bmp.is_null() {
                    SelectObject(self.dc, self.old);
                    DeleteObject(self.bmp as HGDIOBJ);
                }
                DeleteDC(self.dc);
            }
        }
    }

    /// (exe, заголовок окна, pid) активного окна.
    pub fn foreground() -> Option<(String, String, u32)> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let n = GetWindowTextLengthW(hwnd).max(0) as usize;
            let mut buf = vec![0u16; n + 1];
            let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
            let title = String::from_utf16_lossy(&buf[..got.min(buf.len())]);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let mut exe = String::new();
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !h.is_null() {
                let mut size = 1040u32;
                let mut pb = vec![0u16; 1040];
                if QueryFullProcessImageNameW(h, 0, pb.as_mut_ptr(), &mut size) != 0 {
                    let full = String::from_utf16_lossy(&pb[..size as usize]);
                    exe = full.rsplit(['\\', '/']).next().unwrap_or("").to_string();
                }
                CloseHandle(h);
            }
            Some((exe, title, pid))
        }
    }

    /// Контекстное меню; возвращает id выбранного пункта.
    pub fn popup_menu(window: &Window, items: &[MenuItem], x: i32, y: i32) -> Option<u32> {
        let hwnd = hwnd_of(window)?;
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return None;
            }
            for it in items {
                if it.id == 0 {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                } else {
                    let mut f = MF_STRING;
                    if it.checked {
                        f |= MF_CHECKED;
                    }
                    if !it.enabled {
                        f |= MF_GRAYED;
                    }
                    let w = wide(&it.label);
                    AppendMenuW(menu, f, it.id as usize, w.as_ptr());
                }
            }
            let prev = GetForegroundWindow();
            SetForegroundWindow(hwnd); // без этого меню не закрывается кликом мимо
            let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, x, y, 0, hwnd, null());
            DestroyMenu(menu);
            if !prev.is_null() {
                SetForegroundWindow(prev); // вернуть фокус игре
            }
            if cmd > 0 {
                Some(cmd as u32)
            } else {
                None
            }
        }
    }
}

// ---------------------------------------------------------------- не Windows (заглушки)

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub struct Surface;

    impl Surface {
        pub fn new(_w: &Window) -> Option<Surface> {
            Some(Surface)
        }
        pub fn present(&mut self, _pm: &Pixmap) {}
    }

    pub fn foreground() -> Option<(String, String, u32)> {
        None
    }

    pub fn clipboard_text() -> Option<String> {
        None
    }

    pub fn popup_menu(_w: &Window, _items: &[MenuItem], _x: i32, _y: i32) -> Option<u32> {
        None
    }
}

pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_last_place() {
        let log = "x\n! Joining game 'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa' place 111 at 1.2.3.4\n...\n! Joining game 'bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb' place 987654 at 5.6.7.8\n";
        assert_eq!(parse_roblox_place(log).as_deref(), Some("987654"));
        assert_eq!(parse_roblox_place("nothing here"), None);
    }
}

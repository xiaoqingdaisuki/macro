use crate::{
    app::*,
    hooks::Capture,
    input::{label, shortcut},
    model::*,
};
use windows_sys::{
    Win32::{Foundation::*, Graphics::Gdi::*},
    core::w,
};

pub const WIDTH: i32 = 408;
pub const HEIGHT: i32 = 262;
const BG: u32 = 0xf3f5f8;
const WHITE: u32 = 0xffffff;
const TEXT: u32 = 0x18263e;
const SUB: u32 = 0x596b86;
const LINE: u32 = 0xdce4ef;
const BLUE: u32 = 0x2560d9;
const LIGHT: u32 = 0xeaf1ff;
const GREEN: u32 = 0x0d866a;
const RED: u32 = 0xc43646;
const MUTED: u32 = 0x8194b3;

fn rgb(c: u32) -> u32 {
    c.swap_bytes() >> 8
}
pub fn scale(x: i32, dpi: i32) -> i32 {
    (x * dpi + 48) / 96
}
struct Canvas {
    dc: HDC,
    dpi: i32,
    fonts: [HFONT; 4],
    buttons: Vec<(Button, Rect)>,
}
impl Canvas {
    fn px(&self, x: i32) -> i32 {
        scale(x, self.dpi)
    }
    fn rect(&self, [x, y, w, h]: Rect) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    fn panel(&self, r: Rect, fill: u32, border: u32, radius: i32) {
        let t = self.rect(r);
        unsafe {
            SetDCBrushColor(self.dc, rgb(fill));
            SetDCPenColor(self.dc, rgb(border));
            RoundRect(
                self.dc,
                t.left,
                t.top,
                t.right,
                t.bottom,
                self.px(radius * 2),
                self.px(radius * 2),
            );
        }
    }
    fn block(&self, r: Rect, color: u32, radius: i32) {
        self.panel(r, color, color, radius)
    }
    fn text(&self, r: Rect, s: &str, font: usize, col: u32, center: bool) {
        let mut wide = [0u16; 96];
        let mut len = 0;
        for unit in s.encode_utf16().take(wide.len()) {
            wide[len] = unit;
            len += 1;
        }
        unsafe {
            SelectObject(self.dc, self.fonts[font]);
            SetTextColor(self.dc, rgb(col));
            DrawTextW(
                self.dc,
                wide.as_ptr(),
                len as i32,
                &mut self.rect(r),
                DT_SINGLELINE
                    | DT_VCENTER
                    | DT_END_ELLIPSIS
                    | DT_NOPREFIX
                    | if center { DT_CENTER } else { DT_LEFT },
            );
        }
    }
    fn left(&self, r: Rect, s: &str, f: usize, c: u32) {
        self.text(r, s, f, c, false)
    }
    fn mid(&self, r: Rect, s: &str, f: usize, c: u32) {
        self.text(r, s, f, c, true)
    }
    fn hit(&mut self, r: Rect, b: Button) {
        self.buttons.push((b, r))
    }
    fn btn(&mut self, r: Rect, s: &str, b: Button, active: bool) {
        if active {
            self.block(r, BLUE, 7)
        } else {
            self.panel(r, WHITE, LINE, 7)
        }
        self.mid(r, s, 1, if active { WHITE } else { TEXT });
        self.hit(r, b);
    }
    fn segment(&mut self, [x, y, w, h]: Rect, options: [(&str, Button); 2], right: bool) {
        self.block([x, y, w, h], BG, 8);
        for (i, (s, b)) in options.into_iter().enumerate() {
            let r = [x + 3 + i as i32 * (w - 6) / 2, y + 3, (w - 6) / 2, h - 6];
            let on = right == (i == 1);
            if on {
                self.panel(r, WHITE, LINE, 6)
            }
            self.mid(r, s, if on { 2 } else { 1 }, if on { BLUE } else { SUB });
            self.hit(r, b);
        }
    }

    fn header(&mut self, a: &App) {
        self.left([14, 7, 40, 30], "方案", 1, SUB);
        for (i, s) in ["1", "2", "3", "4"].into_iter().enumerate() {
            let r = [54 + i as i32 * 34, 8, 28, 28];
            if i == a.selected {
                self.block(r, BLUE, 7)
            }
            self.mid(r, s, 2, if i == a.selected { WHITE } else { SUB });
            self.hit(r, Button::Select(i));
        }
        let (state, color) = match (a.enabled, a.running) {
            (false, _) => ("已关闭", SUB),
            (true, Some(_)) => ("运行中", GREEN),
            _ => ("待机", TEXT),
        };
        self.mid([220, 7, 60, 30], state, 1, color);
        self.block([283, 12, 36, 20], if a.enabled { BLUE } else { MUTED }, 10);
        self.block([if a.enabled { 301 } else { 285 }, 14, 16, 16], WHITE, 8);
        self.hit([218, 5, 109, 34], Button::Enable);
        self.block([336, 8, 58, 28], 0xffeff1, 6);
        self.mid([336, 8, 58, 28], "停止", 1, RED);
        self.hit([336, 8, 58, 28], Button::Stop);
        self.block([0, 43, WIDTH, 1], LINE, 0);
    }

    fn actions(&mut self, a: &App) {
        let p = a.profile();
        let add = [14, 55, 91, 29];
        self.block(add, LIGHT, 6);
        self.mid(add, "＋ 按键", 2, BLUE);
        self.hit(add, Button::Capture(Capture::Add));
        let record = [113, 55, 85, 29];
        self.block(record, BG, 6);
        self.block([132, 66, 7, 7], RED, 4);
        self.mid([141, 55, 42, 29], "录制", 1, TEXT);
        self.hit(record, Button::Capture(Capture::Record));
        let pages = p.rows.len().div_ceil(PAGE);
        let height = if pages > 1 { 27 } else { 32 };
        if p.rows.is_empty() {
            self.mid([14, 92, 184, 148], "暂无按键", 1, MUTED)
        }
        for (i, row) in p.rows.iter().enumerate().skip(a.page * PAGE).take(PAGE) {
            let y = 90 + (i % PAGE) as i32 * height;
            let check = [16, y + (height - 16) / 2, 16, 16];
            if row.enabled {
                self.block(check, BLUE, 4);
                self.mid(check, "✓", 2, WHITE);
            } else {
                self.panel(check, WHITE, MUTED, 4)
            }
            self.hit([10, y, 29, height], Button::Check(i));
            let name = [41, y, 84, height];
            let (text, color, button) = match &row.action {
                Action::Tap(k) => (label(*k), TEXT, Button::Check(i)),
                Action::Macro(e) => (format!("宏 · {} 步 ›", e.len()), BLUE, Button::Detail(i, 0)),
            };
            self.left(name, &text, 1, if row.enabled { color } else { MUTED });
            self.hit(name, button);
            for (x, s, b, show) in [
                (127, "↑", Button::Shift(i, -1), i > 0),
                (152, "↓", Button::Shift(i, 1), i + 1 < p.rows.len()),
                (177, "×", Button::Remove(i), true),
            ] {
                if show {
                    let r = [x, y, 24, height];
                    self.mid(r, s, 3, SUB);
                    self.hit(r, b);
                }
            }
        }
        if pages > 1 {
            self.mid(
                [74, 226, 64, 26],
                &format!("{} / {}", a.page + 1, pages),
                0,
                SUB,
            );
            if a.page > 0 {
                self.plain([27, 226, 42, 26], "‹", Button::Page(a.page - 1))
            }
            if a.page + 1 < pages {
                self.plain([143, 226, 42, 26], "›", Button::Page(a.page + 1))
            }
        }
    }
    fn plain(&mut self, r: Rect, s: &str, b: Button) {
        self.mid(r, s, 3, SUB);
        self.hit(r, b);
    }
    fn parameters(&mut self, a: &App) {
        let p = a.profile();
        self.block([211, 56, 1, 190], LINE, 0);
        for (y, title, h, cap) in [
            (55, "触发", p.trigger, Capture::Trigger),
            (88, "暂停", a.s.pause, Capture::Pause),
            (121, "切换", a.s.order, Capture::Order),
        ] {
            self.left([226, y, 42, 27], title, 1, SUB);
            let r = [269, y, 125, 27];
            self.block(r, BG, 6);
            let name = shortcut(h);
            self.mid(
                [272, y, 119, 27],
                &name,
                if name.len() > 12 { 0 } else { 1 },
                BLUE,
            );
            self.hit(r, Button::Capture(cap));
        }
        self.left([226, 154, 42, 27], "间隔", 1, SUB);
        self.block([269, 154, 125, 27], BG, 6);
        self.plain([269, 154, 25, 27], "−", Button::Adjust(-1));
        let r = [294, 154, 75, 27];
        self.mid(r, &format!("{} ms", p.interval), 1, TEXT);
        self.hit(r, Button::Edit);
        self.plain([369, 154, 25, 27], "＋", Button::Adjust(1));
        self.segment(
            [225, 187, 170, 30],
            [("开关", Button::Hold(false)), ("长按", Button::Hold(true))],
            p.hold,
        );
        self.segment(
            [225, 221, 170, 30],
            [
                ("依次", Button::Order(false)),
                ("同时", Button::Order(true)),
            ],
            p.simultaneous,
        );
    }
    fn overlay(&mut self, a: &App) {
        if let Some(c) = a.capture {
            let title = match c {
                Capture::Record => "录制中",
                Capture::Add => "按下键盘或鼠标键",
                Capture::Trigger => "按下触发键",
                Capture::Pause => "按下暂停键",
                Capture::Order => "按下切换键",
            };
            self.mid(
                [10, 85, 388, 40],
                title,
                3,
                if c == Capture::Record { RED } else { TEXT },
            );
            self.mid(
                [10, 130, 388, 32],
                if c == Capture::Record {
                    "F12 保存    Esc 取消"
                } else {
                    "15 秒后自动取消"
                },
                1,
                SUB,
            );
        } else if let Some(s) = &a.edit {
            self.mid([10, 37, 388, 38], "间隔（1–60000 ms）", 1, SUB);
            self.block([112, 87, 184, 42], LIGHT, 7);
            self.mid([112, 87, 184, 42], &format!("{}▏", s), 3, BLUE);
            self.btn([112, 158, 86, 32], "取消", Button::Cancel, false);
            self.btn([210, 158, 86, 32], "确定", Button::Accept, true);
        } else if let Some((i, page)) = a.detail
            && let Some(Row {
                action: Action::Macro(events),
                ..
            }) = a.profile().rows.get(i)
        {
            self.left(
                [16, 6, 240, 34],
                &format!("宏 · {} 步", events.len()),
                2,
                TEXT,
            );
            self.btn([328, 7, 65, 29], "返回", Button::Back, false);
            for (j, e) in events.iter().enumerate().skip(page * 6).take(6) {
                let y = 44 + (j % 6) as i32 * 29;
                self.block([16, y, 376, 1], LINE, 0);
                self.left([17, y, 44, 29], &(j + 1).to_string(), 0, SUB);
                self.left([63, y, 128, 29], &label(e.key), 1, TEXT);
                self.left(
                    [198, y, 61, 29],
                    if e.down { "按下" } else { "松开" },
                    1,
                    if e.down { BLUE } else { SUB },
                );
                self.left([277, y, 108, 29], &format!("+ {} ms", e.ms), 1, SUB);
            }
            if page > 0 {
                self.plain([95, 221, 45, 32], "‹", Button::Detail(i, page - 1))
            }
            if (page + 1) * 6 < events.len() {
                self.plain([268, 221, 45, 32], "›", Button::Detail(i, page + 1))
            }
            self.mid(
                [143, 221, 122, 32],
                &format!("{} / {}", page + 1, events.len().div_ceil(6)),
                1,
                SUB,
            );
        }
    }
}
pub fn paint(hwnd: HWND, app: &mut App) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(hwnd, &mut ps);
        let dc = CreateCompatibleDC(screen);
        let (width, height) = (scale(WIDTH, app.dpi), scale(HEIGHT, app.dpi));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(dc, bitmap);
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SetBkMode(dc, TRANSPARENT as i32);
        let fonts = [(12, 400), (14, 400), (14, 600), (17, 600)].map(|(size, weight)| {
            CreateFontW(
                -scale(size, app.dpi),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                w!("Microsoft YaHei UI"),
            )
        });
        let mut c = Canvas {
            dc,
            dpi: app.dpi,
            fonts,
            buttons: std::mem::take(&mut app.buttons),
        };
        c.buttons.clear();
        c.block([0, 0, WIDTH, HEIGHT], WHITE, 0);
        if app.capture.is_some() || app.edit.is_some() || app.detail.is_some() {
            c.overlay(app)
        } else {
            c.header(app);
            c.actions(app);
            c.parameters(app);
            if let Some(msg) = app.warning {
                c.block([1, 1, WIDTH - 2, 41], 0xffeff1, 0);
                c.left([12, 2, 352, 40], msg, 1, RED);
                c.buttons.retain(|(_, r)| r[1] > 43);
                c.plain([363, 4, 40, 34], "×", Button::Dismiss);
            }
        }
        if let Some(i) = app.focus
            && let Some((_, r)) = c.buttons.get(i)
        {
            DrawFocusRect(dc, &c.rect(*r));
        }
        app.buttons = c.buttons;
        BitBlt(screen, 0, 0, width, height, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        for f in fonts {
            DeleteObject(f);
        }
        EndPaint(hwnd, &ps);
    }
}

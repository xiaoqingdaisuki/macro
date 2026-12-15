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

pub const WIDTH: i32 = 520;
pub const HEIGHT: i32 = 386;
const BG: u32 = 0xf3f5fb;
const WHITE: u32 = 0xffffff;
const TEXT: u32 = 0x18263e;
const SUB: u32 = 0x596b86;
const LINE: u32 = 0xdce4ef;
const BLUE: u32 = 0x4462ec;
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

    fn poly(&self, points: &[(i32, i32)], fill: u32) {
        let pts: Vec<_> = points
            .iter()
            .map(|&(x, y)| POINT {
                x: self.px(x),
                y: self.px(y),
            })
            .collect();
        unsafe {
            SetDCBrushColor(self.dc, rgb(fill));
            SetDCPenColor(self.dc, rgb(fill));
            Polygon(self.dc, pts.as_ptr(), pts.len() as i32);
        }
    }
    fn header(&mut self, a: &App) {
        self.block([0, 0, 520, 60], WHITE, 0);
        self.block([20, 13, 34, 34], BLUE, 10);
        for (i, h) in [10, 20, 14].into_iter().enumerate() {
            self.block([28 + i as i32 * 7, 30 - h / 2, 4, h], WHITE, 2)
        }
        self.left([65, 9, 170, 42], "老情按键", 3, TEXT);
        self.block([419, 18, 24, 24], TEXT, 12);
        self.poly(
            &[
                (424, 23),
                (428, 25),
                (434, 25),
                (438, 23),
                (438, 27),
                (439, 30),
                (438, 33),
                (436, 35),
                (433, 36),
                (434, 42),
                (428, 42),
                (429, 36),
                (425, 35),
                (423, 32),
                (423, 29),
                (424, 27),
            ],
            WHITE,
        );
        self.poly(
            &[(429, 39), (425, 38), (423, 35), (426, 37), (430, 37)],
            WHITE,
        );
        self.hit([409, 10, 43, 40], Button::Link(false));
        self.block([455, 20, 1, 20], LINE, 0);
        self.poly(
            &[
                (480, 17),
                (484, 25),
                (493, 26),
                (486, 33),
                (488, 42),
                (480, 38),
                (472, 42),
                (474, 33),
                (467, 26),
                (476, 25),
            ],
            0xf4af24,
        );
        self.hit([460, 10, 43, 40], Button::Link(true));
        for (i, s) in ["方案 1", "方案 2", "方案 3", "方案 4"].iter().enumerate() {
            let r = [18 + i as i32 * 78, 73, 72, 34];
            let on = a.s.selected == i;
            if on {
                self.block(r, BLUE, 10)
            }
            self.mid(r, s, 2, if on { WHITE } else { SUB });
            self.hit(r, Button::Select(i));
        }
        self.mid(
            [380, 72, 65, 36],
            if !a.enabled {
                "已停止"
            } else if a.running != 0 {
                "执行中"
            } else {
                "已启用"
            },
            1,
            if a.enabled { BLUE } else { SUB },
        );
        let t = a.position();
        let channel = |a: f32, b: f32| (a + (b - a) * t) as u32;
        self.block(
            [453, 77, 47, 26],
            (channel(181., 68.) << 16) | (channel(191., 98.) << 8) | channel(207., 236.),
            13,
        );
        self.block([456 + (21. * t).round() as i32, 80, 20, 20], WHITE, 10);
        self.hit([380, 70, 124, 40], Button::Enable);
    }
    fn plain(&mut self, r: Rect, s: &str, b: Button) {
        self.mid(r, s, 1, SUB);
        self.hit(r, b)
    }
    fn pager(&mut self, x: i32, y: i32, i: usize, count: usize) {
        let n = count.div_ceil(PAGE);
        if n <= 1 {
            return;
        }
        if i > 0 {
            self.plain([x, y, 30, 28], "‹", Button::Page(i - 1))
        }
        self.mid([x + 30, y, 58, 28], &format!("{} / {}", i + 1, n), 0, SUB);
        if i + 1 < n {
            self.plain([x + 88, y, 30, 28], "›", Button::Page(i + 1))
        }
    }
    fn actions(&mut self, a: &App) {
        self.block([18, 120, 247, 248], WHITE, 16);
        self.block([32, 134, 105, 34], LIGHT, 9);
        self.mid([32, 134, 105, 34], "＋ 添加按键", 2, BLUE);
        self.hit([32, 134, 105, 34], Button::Add);
        self.block([146, 134, 105, 34], 0xffeff2, 9);
        self.block([169, 147, 8, 8], RED, 4);
        self.mid([178, 134, 60, 34], "录制宏", 2, RED);
        self.hit([146, 134, 105, 34], Button::Record);
        let p = a.profile();
        if p.rows.is_empty() {
            self.panel([115, 227, 54, 36], LIGHT, 0xcad6ff, 8);
            for j in 0..2 {
                for k in 0..5 {
                    self.block([123 + k * 8, 235 + j * 7, 5, 4], 0x879eea, 1)
                }
            }
            self.block([131, 250, 21, 4], 0x879eea, 2);
            self.mid([32, 271, 219, 26], "暂无按键", 1, MUTED);
        }
        let h = if p.rows.len() > PAGE { 32 } else { 36 };
        for (i, r) in p.rows.iter().enumerate().skip(a.page * PAGE).take(PAGE) {
            let y = 175 + (i % PAGE) as i32 * h;
            let check = [34, y + h / 2 - 9, 18, 18];
            if r.enabled {
                self.block(check, BLUE, 5);
                self.mid(check, "✓", 2, WHITE)
            } else {
                self.panel(check, WHITE, MUTED, 5)
            }
            self.hit([26, y, 32, h], Button::Check(i));
            let (name, b) = match r.action {
                Action::Tap(k) => (label(k), Button::Check(i)),
                Action::Macro(_) => (
                    format!(
                        "宏 · {}",
                        r.binding.map(shortcut).unwrap_or("待绑定".into())
                    ),
                    Button::Detail(i),
                ),
            };
            let rect = [62, y, 100, h];
            self.left(
                rect,
                &name,
                2,
                if a.running & (1 << i) != 0 {
                    GREEN
                } else if r.enabled {
                    TEXT
                } else {
                    MUTED
                },
            );
            self.hit(rect, b);
            if i > 0 {
                self.plain([164, y, 29, h], "↑", Button::Shift(i, -1))
            }
            if i + 1 < p.rows.len() {
                self.plain([193, y, 29, h], "↓", Button::Shift(i, 1))
            }
            self.plain([222, y, 30, h], "×", Button::Remove(i));
        }
        self.pager(82, 336, a.page, p.rows.len())
    }
    fn parameters(&mut self, a: &App) {
        let p = a.profile();
        self.block([279, 120, 223, 248], WHITE, 16);
        for (y, t) in [(134, "按键模式"), (210, "执行方式"), (286, "按键间隔")] {
            self.left([295, y, 190, 23], t, 1, SUB)
        }
        self.segment(
            [295, 164, 191, 37],
            [
                ("开关模式", Button::Hold(false)),
                ("长按模式", Button::Hold(true)),
            ],
            p.hold,
        );
        self.segment(
            [295, 240, 191, 37],
            [
                ("顺序执行", Button::Order(false)),
                ("同时执行", Button::Order(true)),
            ],
            p.simultaneous,
        );
        let r = [295, 315, 191, 37];
        self.block(r, BG, 9);
        self.left([310, 315, 119, 37], &p.interval.to_string(), 2, TEXT);
        self.mid([440, 315, 42, 37], "ms", 1, SUB);
        self.hit(r, Button::Interval(None))
    }
    fn overlay(&mut self, a: &App) {
        self.block([0, 0, WIDTH, HEIGHT], WHITE, 0);
        if let Some((target, v)) = &a.edit {
            self.mid(
                [0, 80, 520, 40],
                if target.is_none() {
                    "按键间隔 · 1–60000 ms"
                } else {
                    "事件间隔 · 0–60000 ms"
                },
                2,
                TEXT,
            );
            self.block([144, 143, 232, 48], LIGHT, 10);
            self.mid([144, 143, 232, 48], &format!("{}▏", v), 3, BLUE);
            self.btn([144, 222, 110, 38], "取消", Button::Cancel, false);
            self.btn([266, 222, 110, 38], "确定", Button::Accept, true);
        } else if let Some(c) = a.capture
            && c != Capture::Record
        {
            self.mid(
                [0, 145, 520, 44],
                if c == Capture::Trigger {
                    "按下宏绑定键"
                } else {
                    "按下键盘或鼠标键"
                },
                3,
                TEXT,
            );
            self.mid([0, 196, 520, 30], "15 秒后自动取消", 1, SUB);
        } else if let Some(d) = &a.draft {
            let live = a.capture == Some(Capture::Record);
            self.left(
                [21, 11, 180, 43],
                if live {
                    "●  正在录制"
                } else {
                    "编辑宏"
                },
                3,
                if live { RED } else { TEXT },
            );
            if live {
                self.block(PAD, LIGHT, 9);
                self.mid(PAD, "鼠标左键录制区", 1, BLUE)
            } else {
                self.btn(
                    [284, 15, 214, 35],
                    &format!(
                        "绑定按键    {}",
                        d.binding.map(shortcut).unwrap_or("未绑定".into())
                    ),
                    Button::Bind,
                    true,
                )
            }
            self.block([20, 65, 480, 32], BG, 7);
            for (x, t) in [
                (30, "序号"),
                (98, "按键"),
                (236, "操作"),
                (328, "间隔 (ms)"),
            ] {
                self.left([x, 65, 100, 32], t, 0, SUB)
            }
            for (i, e) in d.events.iter().enumerate().skip(d.page * PAGE).take(PAGE) {
                let y = 102 + (i % PAGE) as i32 * 39;
                self.left([30, y, 48, 34], &(i + 1).to_string(), 1, SUB);
                self.left(
                    [236, y, 70, 34],
                    if e.down { "按下" } else { "松开" },
                    1,
                    if e.down { GREEN } else { SUB },
                );
                for (x, w, t, b) in [
                    (87, 126, label(e.key), Button::Replace(i)),
                    (317, 108, e.ms.to_string(), Button::Interval(Some(i))),
                ] {
                    let r = [x, y + 2, w, 30];
                    {
                        self.block(r, BG, 7);
                        self.hit(r, b)
                    }
                    self.left([x + 11, y, w - 16, 34], &t, 1, TEXT)
                }
                self.plain([445, y, 44, 34], "×", Button::DeleteEvent(i));
            }
            if !live {
                self.pager(200, 297, d.page, d.events.len())
            }
            if d.events.is_empty() {
                self.mid([0, 172, 520, 34], "按下键盘或鼠标键", 1, SUB)
            }
            if live {
                self.btn([20, 330, 125, 38], "结束录制", Button::Finish, false)
            }
            self.btn([284, 330, 100, 38], "取消", Button::Cancel, false);
            self.btn([396, 330, 102, 38], "确定", Button::Accept, true);
        }
    }
}
const PAD: Rect = [313, 14, 185, 36];
pub fn in_pad(x: i32, y: i32) -> bool {
    let [l, t, w, h] = PAD;
    x >= l && x < l + w && y >= t && y < t + h
}
pub fn paint(hwnd: HWND, app: &mut App) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(hwnd, &mut ps);
        let dc = CreateCompatibleDC(screen);
        let (width, height) = (scale(WIDTH, app.dpi), scale(HEIGHT, app.dpi));
        let z = if app.dpi < 144 { 2 } else { 1 };
        let mut bits = std::ptr::null_mut();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width * z,
                biHeight: -height * z,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let bitmap = CreateDIBSection(
            screen,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if bitmap.is_null() || dc.is_null() {
            DeleteDC(dc);
            DeleteObject(bitmap);
            EndPaint(hwnd, &ps);
            return;
        }
        let old = SelectObject(dc, bitmap);
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SetBkMode(dc, TRANSPARENT as i32);
        let fonts = [(12, 400), (14, 400), (14, 600), (19, 700)].map(|(size, weight)| {
            CreateFontW(
                -scale(size, app.dpi * z),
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
                ANTIALIASED_QUALITY as u32,
                0,
                w!("Microsoft YaHei UI"),
            )
        });
        let mut c = Canvas {
            dc,
            dpi: app.dpi * z,
            fonts,
            buttons: std::mem::take(&mut app.buttons),
        };
        c.buttons.clear();
        c.block([0, 0, WIDTH, HEIGHT], BG, 0);
        if app.capture.is_some() || app.edit.is_some() || app.draft.is_some() {
            c.overlay(app)
        } else {
            c.header(app);
            c.actions(app);
            c.parameters(app);
        }
        if let Some(msg) = app.warning {
            c.block([1, 1, WIDTH - 2, 41], 0xffeff1, 0);
            c.left([12, 2, 352, 40], msg, 1, RED);
            c.buttons.retain(|(_, r)| r[1] > 43);
            c.plain([474, 4, 40, 34], "×", Button::Dismiss);
        }
        if let Some(i) = app.focus
            && let Some((_, r)) = c.buttons.get(i)
        {
            DrawFocusRect(dc, &c.rect(*r));
        }
        app.buttons = c.buttons;
        if z == 2 {
            GdiFlush();
            // Reduce each 2x2 block in-place on a top-down 32-bit DIB.
            let stride = width as usize * 2;
            let px =
                std::slice::from_raw_parts_mut(bits.cast::<u32>(), stride * height as usize * 2);
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let i = y * 2 * stride + x * 2;
                    let avg = |a, b| (a & b) + (((a ^ b) & 0xfefefefeu32) >> 1);
                    px[y * stride + x] = avg(
                        avg(px[i], px[i + 1]),
                        avg(px[i + stride], px[i + stride + 1]),
                    );
                }
            }
        }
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

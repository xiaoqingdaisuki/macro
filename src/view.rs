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
pub const HEIGHT: i32 = 286;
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

    fn icon(&self, x: i32, star: bool) {
        // Draw the two silhouettes in a 100-unit square, with cubic curves.
        let mut points = Vec::with_capacity(160);
        let mut curve = |start: (i32, i32), segments: &[[i32; 6]], color| {
            points.clear();
            let mut p = start;
            for &[a, b, c, d, e, f] in segments {
                for i in 0..=10 {
                    let t = i as f32 / 10.;
                    let u = 1. - t;
                    let coord = |v: i32, w: i32, j: i32, k: i32, offset: i32| {
                        let r = u * u * u * v as f32
                            + 3. * u * u * t * w as f32
                            + 3. * u * t * t * j as f32
                            + t * t * t * k as f32;
                        ((offset as f32 + r * 0.20) * self.dpi as f32 / 96.).round() as i32
                    };
                    points.push(POINT {
                        x: coord(p.0, a, c, e, x),
                        y: coord(p.1, b, d, f, 11),
                    });
                }
                p = (e, f);
            }
            unsafe {
                let old = SelectObject(self.dc, GetStockObject(NULL_PEN));
                SetDCBrushColor(self.dc, rgb(color));
                Polygon(self.dc, points.as_ptr(), points.len() as i32);
                SelectObject(self.dc, old);
            }
        };
        if star {
            curve(
                (44, 8),
                &[
                    [47, 1, 53, 1, 56, 8],
                    [60, 16, 63, 23, 68, 32],
                    [76, 33, 85, 34, 94, 36],
                    [101, 37, 102, 42, 97, 47],
                    [90, 54, 84, 59, 78, 66],
                    [79, 74, 81, 83, 82, 92],
                    [83, 98, 78, 100, 72, 97],
                    [64, 93, 57, 89, 50, 85],
                    [43, 89, 36, 93, 28, 97],
                    [22, 100, 17, 98, 18, 92],
                    [19, 83, 21, 74, 22, 66],
                    [16, 59, 10, 54, 3, 47],
                    [-2, 42, -1, 37, 6, 36],
                    [15, 34, 24, 33, 32, 32],
                    [37, 23, 40, 16, 44, 8],
                ],
                0xf2a51d,
            );
        } else {
            curve(
                (50, 1),
                &[
                    [23, 1, 1, 23, 1, 50],
                    [1, 72, 15, 90, 35, 97],
                    [38, 98, 39, 96, 39, 94],
                    [39, 91, 39, 88, 39, 85],
                    [25, 88, 22, 78, 22, 78],
                    [20, 73, 18, 72, 15, 70],
                    [12, 68, 18, 67, 21, 69],
                    [25, 71, 26, 78, 32, 78],
                    [35, 79, 37, 78, 39, 77],
                    [40, 74, 41, 72, 43, 71],
                    [27, 69, 18, 64, 18, 46],
                    [18, 40, 20, 35, 25, 30],
                    [23, 26, 23, 20, 25, 15],
                    [30, 14, 37, 19, 41, 21],
                    [47, 19, 54, 19, 60, 21],
                    [65, 18, 71, 14, 76, 15],
                    [78, 20, 78, 26, 76, 30],
                    [81, 35, 83, 40, 83, 46],
                    [83, 64, 73, 69, 58, 71],
                    [61, 73, 62, 77, 62, 82],
                    [62, 86, 62, 90, 62, 94],
                    [62, 97, 63, 98, 66, 97],
                    [85, 90, 99, 72, 99, 50],
                    [99, 23, 77, 1, 50, 1],
                ],
                TEXT,
            );
        }
    }
    fn header(&mut self, a: &App) {
        self.block([0, 0, WIDTH, 42], WHITE, 0);
        self.left([14, 0, 172, 42], "老情按键", 3, TEXT);
        self.icon(330, false);
        self.icon(373, true);
        self.block([361, 13, 1, 16], LINE, 0);
        self.hit([319, 2, 41, 38], Button::Link(false));
        self.hit([363, 2, 41, 38], Button::Link(true));
        for (i, s) in ["方案 1", "方案 2", "方案 3", "方案 4"].iter().enumerate() {
            let r = [10 + i as i32 * 61, 50, 58, 28];
            let on = i == a.s.selected;
            if on {
                self.block(r, BLUE, 8)
            }
            self.mid(r, s, 1, if on { WHITE } else { SUB });
            self.hit(r, Button::Select(i));
        }
        self.mid(
            [296, 48, 61, 32],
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
            [358, 53, 39, 22],
            (channel(181., 68.) << 16) | (channel(191., 98.) << 8) | channel(207., 236.),
            11,
        );
        self.block([361 + (17. * t).round() as i32, 56, 16, 16], WHITE, 8);
        self.hit([289, 46, 113, 36], Button::Enable);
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
        self.block([10, 86, 189, 190], WHITE, 12);
        let add = [19, 96, 86, 28];
        self.block(add, LIGHT, 7);
        self.mid(add, "＋ 添加按键", 1, BLUE);
        self.hit(add, Button::Add);
        let rec = [112, 96, 78, 28];
        self.block(rec, 0xffeff2, 7);
        self.block([123, 107, 6, 6], RED, 3);
        self.mid([131, 96, 53, 28], "录制宏", 1, RED);
        self.hit(rec, Button::Record);
        let p = a.profile();
        if p.rows.is_empty() {
            self.mid([14, 130, 181, 132], "暂无按键", 1, MUTED)
        }
        let h = if p.rows.len() > PAGE { 23 } else { 28 };
        for (i, r) in p.rows.iter().enumerate().skip(a.page * PAGE).take(PAGE) {
            let y = 128 + (i % PAGE) as i32 * h;
            let check = [20, y + h / 2 - 8, 16, 16];
            if r.enabled {
                self.block(check, BLUE, 5);
                self.mid(check, "✓", 2, WHITE)
            } else {
                self.panel(check, WHITE, MUTED, 5)
            }
            self.hit([12, y, 31, h], Button::Check(i));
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
            let rect = [43, y, 84, h];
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
                self.plain([128, y, 21, h], "↑", Button::Shift(i, -1))
            }
            if i + 1 < p.rows.len() {
                self.plain([149, y, 21, h], "↓", Button::Shift(i, 1))
            }
            self.plain([170, y, 23, h], "×", Button::Remove(i));
        }
        self.pager(45, 244, a.page, p.rows.len())
    }
    fn parameters(&mut self, a: &App) {
        let p = a.profile();
        self.block([207, 86, 191, 190], WHITE, 12);
        for (i, title) in ["启用", "停止", "间隔"].iter().enumerate() {
            let y = 96 + i as i32 * 34;
            self.left([220, y, 44, 28], title, 1, SUB);
            let r = [264, y, 123, 28];
            self.block(r, BG, 7);
            if i < 2 {
                let name = shortcut(a.s.controls[i]);
                self.mid(r, &name, if name.len() > 13 { 0 } else { 1 }, BLUE);
                self.hit(r, Button::Control(i));
            } else {
                self.mid(r, &format!("{} ms", p.interval), 1, TEXT);
                self.hit(r, Button::Interval(None))
            }
        }
        self.segment(
            [217, 199, 171, 31],
            [
                ("开关模式", Button::Hold(false)),
                ("长按模式", Button::Hold(true)),
            ],
            p.hold,
        );
        self.segment(
            [217, 236, 171, 31],
            [
                ("顺序执行", Button::Order(false)),
                ("同时执行", Button::Order(true)),
            ],
            p.simultaneous,
        );
    }
    fn overlay(&mut self, a: &App) {
        self.block([0, 0, WIDTH, HEIGHT], WHITE, 0);
        if let Some((target, v)) = &a.edit {
            self.mid(
                [0, 43, WIDTH, 40],
                if target.is_none() {
                    "按键间隔 · 1–60000 ms"
                } else {
                    "事件间隔 · 0–60000 ms"
                },
                2,
                TEXT,
            );
            self.block([98, 95, 212, 44], LIGHT, 10);
            self.mid([98, 95, 212, 44], &format!("{}▏", v), 3, BLUE);
            self.btn([98, 171, 100, 34], "取消", Button::Cancel, false);
            self.btn([210, 171, 100, 34], "确定", Button::Accept, true);
        } else if let Some(c) = a.capture
            && c != Capture::Record
        {
            self.mid(
                [0, 93, WIDTH, 44],
                if c == Capture::Control(0) {
                    "按下启用快捷键"
                } else if c == Capture::Control(1) {
                    "按下停止快捷键"
                } else if c == Capture::Trigger {
                    "按下宏绑定键"
                } else {
                    "按下键盘或鼠标键"
                },
                3,
                TEXT,
            );
            self.mid([0, 145, WIDTH, 30], "15 秒后自动取消", 1, SUB);
        } else if let Some(d) = &a.draft {
            let live = a.capture == Some(Capture::Record);
            self.left(
                [13, 6, 158, 32],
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
                    [189, 7, 206, 30],
                    &format!(
                        "绑定按键    {}",
                        d.binding.map(shortcut).unwrap_or("未绑定".into())
                    ),
                    Button::Bind,
                    true,
                )
            }
            self.block([12, 44, 384, 25], BG, 7);
            for (x, t) in [
                (18, "序号"),
                (69, "按键"),
                (185, "操作"),
                (256, "间隔 (ms)"),
            ] {
                self.left([x, 44, 100, 25], t, 0, SUB)
            }
            for (i, e) in d.events.iter().enumerate().skip(d.page * PAGE).take(PAGE) {
                let y = 70 + (i % PAGE) as i32 * 29;
                self.left([20, y, 38, 28], &(i + 1).to_string(), 1, SUB);
                self.left(
                    [185, y, 56, 28],
                    if e.down { "按下" } else { "松开" },
                    1,
                    if e.down { GREEN } else { SUB },
                );
                for (x, w, t, b) in [
                    (59, 111, label(e.key), Button::Replace(i)),
                    (246, 102, e.ms.to_string(), Button::Interval(Some(i))),
                ] {
                    let r = [x, y + 2, w, 24];
                    {
                        self.block(r, BG, 7);
                        self.hit(r, b)
                    }
                    self.left([x + 11, y, w - 16, 28], &t, 1, TEXT)
                }
                self.plain([354, y, 42, 28], "×", Button::DeleteEvent(i));
            }
            if !live {
                self.pager(145, 214, d.page, d.events.len())
            }
            if d.events.is_empty() {
                self.mid([0, 126, WIDTH, 34], "按下键盘或鼠标键", 1, SUB)
            }
            if live {
                self.btn([12, 245, 103, 30], "结束录制", Button::Finish, false)
            }
            self.btn([215, 245, 85, 30], "取消", Button::Cancel, false);
            self.btn([310, 245, 85, 30], "确定", Button::Accept, true);
        }
    }
}
const PAD: Rect = [225, 7, 170, 30];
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
        let fonts = [(11, 400), (13, 400), (13, 500), (17, 700)].map(|(size, weight)| {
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
                w!("Microsoft YaHei"),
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
            c.plain([366, 4, 40, 34], "×", Button::Dismiss);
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

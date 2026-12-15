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

pub const WIDTH: i32 = 760;
pub const HEIGHT: i32 = 544;
const BG: u32 = 0xf2f5fa;
const WHITE: u32 = 0xffffff;
const TEXT: u32 = 0x18263e;
const SUB: u32 = 0x596b86;
const LINE: u32 = 0xdce4ef;
const BLUE: u32 = 0x265de1;
const LIGHT: u32 = 0xeaf1ff;
const GREEN: u32 = 0x0d866a;
const RED: u32 = 0xc43646;
const FOCUS: u32 = 0x8194b3;

fn rgb(c: u32) -> u32 {
    c.swap_bytes() >> 8
}
pub fn scale(x: i32, dpi: i32) -> i32 {
    (x * dpi + 48) / 96
}
struct Canvas {
    dc: HDC,
    dpi: i32,
    fonts: [HFONT; 5],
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
        let wide: Vec<_> = s.encode_utf16().collect();
        unsafe {
            SelectObject(self.dc, self.fonts[font]);
            SetTextColor(self.dc, rgb(col));
            DrawTextW(
                self.dc,
                wide.as_ptr(),
                wide.len() as i32,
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
        self.block([0, 0, WIDTH, 68], WHITE, 0);
        self.block([0, 67, WIDTH, 1], LINE, 0);
        self.block([22, 15, 38, 38], BLUE, 11);
        for (i, h) in [11, 21, 15].into_iter().enumerate() {
            self.block([31 + i as i32 * 8, 34 - h / 2, 5, h], WHITE, 2);
        }
        self.left([72, 11, 124, 44], "KeyFlow", 4, TEXT);
        self.left([181, 14, 82, 40], "键序", 3, SUB);
        let (col, msg) = if a.capture.is_some() {
            (RED, "采集中")
        } else if a.running.is_some() {
            (GREEN, "运行中")
        } else if a.enabled {
            (BLUE, "待机中")
        } else {
            (SUB, "已停用")
        };
        self.block([502, 30, 9, 9], col, 5);
        self.left([521, 17, 75, 34], msg, 2, col);
        self.block([592, 22, 1, 24], LINE, 0);
        self.left([614, 16, 78, 36], "启用热键", 1, TEXT);
        self.block([691, 22, 45, 24], if a.enabled { BLUE } else { FOCUS }, 12);
        self.block([if a.enabled { 715 } else { 694 }, 25, 18, 18], WHITE, 9);
        self.hit([608, 16, 132, 36], Button::Enable);
        for (i, p) in a.s.profiles.iter().enumerate() {
            let x = 20 + i as i32 * 183;
            let r = [x, 86, 171, 44];
            let on = a.selected == i;
            self.panel(
                r,
                if on { LIGHT } else { WHITE },
                if on { BLUE } else { LINE },
                9,
            );
            self.left(
                [x + 14, 86, 66, 44],
                &format!("方案 {:02}", i + 1),
                2,
                if on { BLUE } else { SUB },
            );
            self.block([x + 81, 94, 79, 28], if on { WHITE } else { BG }, 6);
            self.mid(
                [x + 84, 94, 73, 28],
                &shortcut(p.trigger),
                0,
                if on { BLUE } else { SUB },
            );
            self.hit(r, Button::Select(i));
        }
    }
    fn actions(&mut self, a: &App) {
        let p = a.profile();
        self.panel([20, 146, 404, 326], WHITE, LINE, 12);
        self.left([38, 157, 83, 40], "执行列表", 3, TEXT);
        self.mid(
            [118, 157, 51, 40],
            &format!("{} / 64", p.rows.len()),
            0,
            SUB,
        );
        self.btn(
            [204, 160, 92, 34],
            "录制宏",
            Button::Capture(Capture::Record),
            false,
        );
        self.block([214, 173, 8, 8], RED, 4);
        self.btn(
            [305, 160, 102, 34],
            "＋ 添加按键",
            Button::Capture(Capture::Add),
            true,
        );
        self.block([38, 207, 368, 1], LINE, 0);
        if p.rows.is_empty() {
            self.panel([191, 251, 62, 42], LIGHT, 0xb8cffb, 8);
            for y in [261, 270] {
                for i in 0..6 {
                    self.block([199 + 8 * i, y, 6, 5], BLUE, 2)
                }
            }
            self.block([208, 279, 28, 5], BLUE, 2);
            self.mid([36, 305, 372, 28], "还没有执行动作", 2, TEXT);
            self.mid(
                [36, 335, 372, 24],
                "添加键盘或鼠标按键，也可以直接录制一段宏",
                1,
                SUB,
            );
        }
        for (j, row) in p.rows.iter().enumerate().skip(a.page * PAGE).take(PAGE) {
            let y = 211 + (j % PAGE) as i32 * 42;
            let col = if row.enabled { TEXT } else { FOCUS };
            let boxr = [39, y + 12, 18, 18];
            if row.enabled {
                self.block(boxr, BLUE, 5);
                self.mid(boxr, "✓", 2, WHITE)
            } else {
                self.panel(boxr, WHITE, FOCUS, 5)
            }
            self.hit([32, y, 36, 42], Button::Check(j));
            self.mid([64, y, 28, 42], &format!("{:02}", j + 1), 0, SUB);
            match &row.action {
                Action::Tap(k) => {
                    self.left([104, y, 178, 42], &label(*k), 2, col);
                    self.hit([68, y, 206, 42], Button::Check(j));
                }
                Action::Macro(es) => {
                    let duration: u32 = es.iter().map(|e| e.ms).sum();
                    self.left(
                        [104, y, 187, 42],
                        &format!("宏 · {} 步 · {} ms  ›", es.len(), duration),
                        1,
                        if row.enabled { BLUE } else { FOCUS },
                    );
                    self.hit([68, y, 218, 42], Button::Detail(j, 0));
                }
            }
            for (x, b, s, ok) in [
                (294, Button::Shift(j, -1), "↑", j > 0),
                (330, Button::Shift(j, 1), "↓", j + 1 < p.rows.len()),
                (374, Button::Remove(j), "×", true),
            ] {
                let r = [x, y + 4, 32, 34];
                self.mid(r, s, 3, if ok { SUB } else { LINE });
                if ok {
                    self.hit(r, b)
                }
            }
            self.block([38, y + 41, 368, 1], BG, 0);
        }
        self.left(
            [38, 427, 160, 32],
            &format!("已勾选 {} 项", p.rows.iter().filter(|r| r.enabled).count()),
            1,
            SUB,
        );
        let pages = p.rows.len().div_ceil(PAGE).max(1);
        self.mid(
            [290, 427, 68, 32],
            &format!("{} / {}", a.page + 1, pages),
            1,
            SUB,
        );
        for (x, step, ok, s) in [
            (255, -1, a.page > 0, "‹"),
            (373, 1, a.page + 1 < pages, "›"),
        ] {
            let r = [x, 427, 32, 32];
            self.panel(r, WHITE, LINE, 6);
            self.mid(r, s, 3, if ok { TEXT } else { LINE });
            if ok {
                self.hit(r, Button::Page(a.page.saturating_add_signed(step)))
            }
        }
    }
    fn parameters(&mut self, a: &App) {
        let p = a.profile();
        self.panel([440, 146, 300, 326], WHITE, LINE, 12);
        self.left([458, 157, 96, 40], "运行设置", 3, TEXT);
        self.left([563, 157, 66, 40], "切换顺序", 1, SUB);
        self.block([631, 162, 91, 30], LIGHT, 6);
        self.mid([634, 162, 85, 30], &shortcut(a.s.order), 1, BLUE);
        self.hit([560, 157, 162, 40], Button::Capture(Capture::Order));
        self.block([458, 207, 264, 1], LINE, 0);
        for (i, title) in ["触发方式", "执行顺序", "触发按键", "全局停止", "动作间隔"]
            .iter()
            .enumerate()
        {
            self.left([458, 221 + i as i32 * 50, 80, 36], title, 1, SUB);
        }
        self.segment(
            [538, 219, 184, 40],
            [("开关", Button::Hold(false)), ("长按", Button::Hold(true))],
            p.hold,
        );
        self.segment(
            [538, 269, 184, 40],
            [
                ("依次", Button::Order(false)),
                ("同时", Button::Order(true)),
            ],
            p.simultaneous,
        );
        for (y, key, cap) in [
            (320, p.trigger, Capture::Trigger),
            (370, a.s.pause, Capture::Pause),
        ] {
            let r = [538, y, 184, 37];
            self.panel(r, WHITE, LINE, 7);
            self.mid([543, y, 174, 37], &shortcut(key), 2, BLUE);
            self.hit(r, Button::Capture(cap));
        }
        self.btn([538, 420, 36, 37], "−", Button::Adjust(-1), false);
        self.btn(
            [581, 420, 98, 37],
            &format!("{} ms", p.interval),
            Button::Edit,
            false,
        );
        self.btn([686, 420, 36, 37], "＋", Button::Adjust(1), false);
    }
    fn footer(&mut self, a: &App) {
        let p = a.profile();
        let default = if !a.enabled {
            "热键已停用".into()
        } else if !p.ready() {
            "添加并勾选动作后，在目标窗口按触发键启动".into()
        } else if let Some(i) = a.running {
            format!("方案 {:02} 正在运行，切换窗口将自动停止", i + 1)
        } else if p.hold {
            format!("在目标窗口按住 {} 连续执行，松开停止", shortcut(p.trigger))
        } else {
            format!("在目标窗口按 {} 开始，再按一次暂停", shortcut(p.trigger))
        };
        self.left(
            [22, 482, 590, 26],
            if a.status.is_empty() {
                &default
            } else {
                a.status
            },
            1,
            if a.error { RED } else { TEXT },
        );
        self.left(
            [22, 508, 590, 23],
            "紧急停止  Ctrl + Alt + F12     ·     自动保存到本机     ·     切换窗口自动停止",
            0,
            SUB,
        );
        self.panel([616, 487, 124, 40], WHITE, 0xf0c4ca, 8);
        self.block([635, 502, 11, 11], RED, 2);
        self.mid([651, 487, 76, 40], "立即停止", 2, RED);
        self.hit([616, 487, 124, 40], Button::Stop);
    }
    fn overlay(&mut self, a: &App) {
        self.buttons.clear();
        self.panel([19, 84, 722, 448], WHITE, LINE, 12);
        if let Some(c) = a.capture {
            let (title, help) = match c {
                Capture::Record => (
                    "正在录制",
                    "请在本窗口内操作。按 F12 保存，Esc 取消，最长 60 秒。",
                ),
                Capture::Add => (
                    "按下要执行的按键",
                    "直接按键，或在此窗口内点击鼠标左键、中键、右键、侧键 4 或 5。",
                ),
                Capture::Trigger => (
                    "设置方案触发键",
                    "按下单键、组合键或鼠标键。组合键请先按 Ctrl、Shift、Alt 或 Win。",
                ),
                Capture::Order => (
                    "设置顺序切换键",
                    "在目标窗口按此键可停止当前方案，并切换依次或同时执行。",
                ),
                Capture::Pause => (
                    "设置全局停止键",
                    "按下单键、组合键或鼠标键。此设置对全部方案生效。",
                ),
            };
            self.block(
                [370, 181, 20, 20],
                if c == Capture::Record { RED } else { BLUE },
                10,
            );
            self.mid([44, 217, 672, 51], title, 4, TEXT);
            self.mid([44, 278, 672, 40], help, 1, SUB);
            self.mid(
                [44, 324, 672, 38],
                if c == Capture::Record {
                    "仅记录按键与时间，鼠标位置和轨迹不会保存。请勿输入密码。"
                } else {
                    "切换窗口或等待 15 秒可取消。"
                },
                1,
                SUB,
            );
            self.mid([44, 414, 672, 44], "Ctrl + Alt + F12   紧急停止", 2, BLUE);
        } else if let Some(s) = &a.edit {
            self.mid([50, 157, 660, 46], "设置动作间隔", 4, TEXT);
            self.mid(
                [50, 209, 660, 32],
                "输入 1 至 60000 之间的整数，按 Enter 确定",
                1,
                SUB,
            );
            self.panel([260, 264, 240, 56], LIGHT, BLUE, 8);
            self.mid([260, 264, 240, 56], &format!("{}▏ ms", s), 4, BLUE);
            self.btn([260, 365, 110, 40], "取消", Button::Cancel, false);
            self.btn([390, 365, 110, 40], "确定", Button::Accept, true);
        } else if let Some((i, page)) = a.detail
            && let Action::Macro(events) = &a.profile().rows[i].action
        {
            self.left(
                [52, 104, 490, 40],
                &format!("宏 {:02}    ·    {} 个事件", i + 1, events.len()),
                3,
                TEXT,
            );
            self.btn([612, 104, 96, 36], "返回", Button::Back, false);
            for (j, e) in events.iter().enumerate().skip(page * 8).take(8) {
                let y = 154 + (j % 8) as i32 * 39;
                self.block([52, y, 655, 1], LINE, 0);
                self.left([56, y, 60, 39], &format!("{:02}", j + 1), 1, SUB);
                self.left([136, y, 195, 39], &label(e.key), 2, TEXT);
                self.left(
                    [340, y, 100, 39],
                    if e.down { "按下" } else { "松开" },
                    1,
                    if e.down { BLUE } else { SUB },
                );
                self.left([475, y, 195, 39], &format!("距上一步  {} ms", e.ms), 1, SUB);
            }
            if page > 0 {
                self.btn(
                    [52, 477, 88, 36],
                    "上一页",
                    Button::Detail(i, page - 1),
                    false,
                )
            }
            if (page + 1) * 8 < events.len() {
                self.btn(
                    [619, 477, 88, 36],
                    "下一页",
                    Button::Detail(i, page + 1),
                    false,
                )
            }
            self.mid(
                [180, 477, 400, 36],
                &format!("{} / {}", page + 1, events.len().div_ceil(8)),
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
        let fonts =
            [(12, 400), (14, 400), (14, 600), (17, 600), (23, 700)].map(|(size, weight)| {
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
            buttons: Vec::with_capacity(60),
        };
        c.block([0, 0, WIDTH, HEIGHT], BG, 0);
        c.header(app);
        if app.capture.is_some() || app.edit.is_some() || app.detail.is_some() {
            c.overlay(app)
        } else {
            c.actions(app);
            c.parameters(app);
            c.footer(app)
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

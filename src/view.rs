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
const DIAGNOSTICS: Rect = [24, 18, 360, 250];
const NOTICE: Rect = [45, 66, 318, 154];
const NUMBER: Rect = [52, 49, 304, 188];
const CAPTURE: Rect = [48, 50, 312, 186];
const RECORDER: Rect = [10, 10, 388, 266];

// Never discard a macro draft by clicking outside it.
pub fn backdrop(a: &App, x: i32, y: i32) -> Option<Button> {
    let (r, action) = if a.warning.is_some() {
        (NOTICE, Button::Dismiss)
    } else if a.show_diagnostics {
        (DIAGNOSTICS, Button::Dismiss)
    } else if a.edit.is_some() {
        (NUMBER, Button::Cancel)
    } else if a.capture.is_some_and(|c| c != Capture::Record) {
        (CAPTURE, Button::CloseCapture)
    } else {
        return None;
    };
    let [l, t, w, h] = r;
    (x < scale(l, a.dpi)
        || x >= scale(l + w, a.dpi)
        || y < scale(t, a.dpi)
        || y >= scale(t + h, a.dpi))
    .then_some(action)
}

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

    fn star(&self, x: i32) {
        // Draw the star in a 100-unit square, with cubic curves.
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
    }
    fn header(&mut self, a: &App) {
        self.block([0, 0, WIDTH, 42], WHITE, 0);
        self.left([14, 0, 172, 42], "老情按键", 3, TEXT);
        self.mid([91, 6, 40, 30], "诊断", 0, BLUE);
        self.hit([91, 6, 40, 30], Button::Diagnostics);
        let check = [134, 14, 14, 14];
        if a.s.chime {
            self.block(check, BLUE, 4);
            self.mid(check, "✓", 0, WHITE);
        } else {
            self.panel(check, WHITE, MUTED, 4)
        }
        self.left([153, 0, 70, 42], "开启提示音", 1, SUB);
        self.hit([128, 5, 96, 32], Button::Chime);
        self.mid([224, 0, 94, 42], "by 唯满侠-墙纸", 0, SUB);
        self.block([318, 13, 1, 16], LINE, 0);
        self.mid([321, 0, 54, 42], "好评star", 0, SUB);
        self.star(376);
        self.hit([320, 2, 83, 38], Button::Project);
        for (i, s) in ["方案 1", "方案 2", "方案 3", "方案 4"].iter().enumerate() {
            let r = [10 + i as i32 * 61, 50, 58, 28];
            let on = i == a.s.selected;
            if on {
                self.block(r, BLUE, 8)
            }
            self.mid(r, s, 1, if on { WHITE } else { SUB });
            self.hit(r, Button::Select(i));
        }
        #[cfg(feature = "hid")]
        let (mode, color) = match a.diagnostics.backend {
            crate::hid::Status::Starting => ("准备中", SUB),
            crate::hid::Status::Active => ("HID", BLUE),
            crate::hid::Status::System(_) => ("系统", 0xb76b04),
        };
        #[cfg(feature = "hid")]
        self.mid([254, 48, 42, 32], mode, 0, color);
        self.mid(
            [296, 48, 61, 32],
            if !a.enabled {
                "已停止"
            } else if !a.ready() {
                "无按键"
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
        let add = [18, 96, 79, 28];
        self.block(add, LIGHT, 7);
        self.mid(add, "＋添加按键", 1, BLUE);
        self.hit(add, Button::Add);
        let rec = [102, 96, 89, 28];
        self.block(rec, 0xffeff2, 7);
        self.block([110, 107, 6, 6], RED, 3);
        self.mid([118, 96, 70, 28], "录制宏命令", 1, RED);
        self.hit(rec, Button::Record);
        let p = a.profile();
        if p.rows.is_empty() {
            self.mid([14, 130, 181, 132], "请先添加并勾选按键", 1, MUTED)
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
            let y = 95 + i as i32 * 35;
            self.left([220, y, 44, 28], title, 1, SUB);
            let r = [264, y, 123, 28];
            self.block(r, BG, 7);
            if i < 2 {
                let name = shortcut(a.s.controls[i]);
                self.mid(r, &name, if name.len() > 13 { 0 } else { 1 }, BLUE);
                self.hit(r, Button::Control(i));
            } else {
                self.mid(r, &format!("{} ms", p.interval), 1, TEXT);
                self.hit(r, Button::Interval(Timing::Gap))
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
                ("同时执行", Button::Order(true)),
                ("顺序执行", Button::Order(false)),
            ],
            !p.simultaneous,
        );
    }
    fn dialog(&mut self, r: Rect, close: Option<Button>) {
        self.buttons.clear();
        self.block(r, WHITE, 15);
        if let Some(b) = close {
            let [x, y, w, _] = r;
            let cross = [x + w - 39, y + 8, 30, 30];
            self.mid(cross, "×", 3, MUTED);
            self.hit(cross, b);
        }
    }
    fn notice(&mut self, msg: &str, editing: bool) {
        self.dialog(NOTICE, Some(Button::Dismiss));
        self.block([64, 84, 29, 29], 0xfff1d6, 15);
        self.mid([64, 84, 29, 29], "!", 3, 0xb76b04);
        self.left(
            [103, 82, 210, 33],
            if editing {
                "请检查间隔"
            } else {
                "操作提示"
            },
            3,
            TEXT,
        );
        self.left([65, 122, 280, 27], msg, 1, SUB);
        self.btn(
            [258, 168, 85, 33],
            if editing { "返回修改" } else { "知道了" },
            Button::Dismiss,
            true,
        );
    }
    fn diagnostics(&mut self, a: &App) {
        self.dialog(DIAGNOSTICS, Some(Button::Dismiss));
        self.left([43, 28, 148, 35], "本次运行诊断", 3, TEXT);
        let d = &a.diagnostics;
        let report = &d.report;
        if report.build != 0 {
            self.left(
                [190, 28, 148, 35],
                &format!("Win {} · {}", report.build, report.timer),
                0,
                SUB,
            );
        }
        let fault = report.fault();
        #[cfg(not(feature = "hid"))]
        let (backend, reason) = ("系统输入 · 无驱动版", None);
        #[cfg(feature = "hid")]
        let (backend, reason) = match d.backend {
            crate::hid::Status::Starting => ("系统 · HID 准备中", None),
            crate::hid::Status::Active => ("HIDMaestro", None),
            crate::hid::Status::System(why) => ("系统输入", Some(why)),
        };
        let last = match d.last_control {
            Some(true) => "启用",
            Some(false) => "停止",
            None => "未收到",
        };
        let sound = if !a.s.chime {
            "已静音"
        } else {
            match d.sound {
                None => "未请求",
                Some(true) => "系统已接受",
                Some(false) => "播放失败",
            }
        };
        let rows = [
            (
                "最近前台目标",
                if report.target.is_empty() {
                    "未获取".into()
                } else {
                    report.target.clone()
                },
            ),
            (
                "键盘设备 / 事件",
                match d.raw_keyboard {
                    Some(true) => format!("{} / {} · Raw Input", report.devices, report.raw),
                    Some(false) => "Raw Input 注册失败".into(),
                    None => "等待初始化".into(),
                },
            ),
            (
                "启用来源 / 提示音",
                format!(
                    "{} / {}",
                    if report.source.is_empty() {
                        "未收到"
                    } else {
                        report.source
                    },
                    sound
                ),
            ),
            (
                "后台启用 / 停止",
                format!("{} / {} · 最近{}", d.background[0], d.background[1], last),
            ),
            (
                "执行键 / 回放",
                format!("{} / {}", report.triggers, d.activations),
            ),
            #[cfg(feature = "hid")]
            (
                "HID / 系统 / 失败",
                format!(
                    "{} / {} / {}",
                    report.accepted - report.system,
                    report.system,
                    report.rejected
                ),
            ),
            #[cfg(not(feature = "hid"))]
            (
                "系统提交 / 失败",
                format!("{} / {}", report.accepted, report.rejected),
            ),
            ("输出通道", backend.into()),
            (
                "去重 / 松键失败 / 恢复",
                format!(
                    "{} / {} / {}",
                    report.duplicates, report.release_failures, report.recoveries
                ),
            ),
        ];
        for (i, (title, v)) in rows.iter().enumerate() {
            let y = 58 + 18 * i as i32;
            self.left([44, y, 137, 26], title, 1, SUB);
            self.left([181, y, 184, 26], v, 1, TEXT);
        }
        self.block([43, 208, 318, 1], LINE, 0);
        self.left(
            [44, 217, 320, 32],
            fault
                .as_deref()
                .or(d.issue)
                .or(reason)
                .unwrap_or(if !d.session_ready {
                    "锁屏通知不可用，请在锁屏前停用"
                } else if !report.stop.is_empty() {
                    report.stop
                } else if !a.ready() {
                    "请在当前方案添加并勾选按键。"
                } else {
                    d.background_stage
                        .unwrap_or("系统接收后，目标程序仍可能忽略输入。")
                }),
            0,
            SUB,
        );
    }
    fn number(&mut self, timing: Timing, value: &str, selected: bool) {
        self.dialog(NUMBER, Some(Button::Cancel));
        self.left(
            [72, 62, 215, 29],
            match timing {
                Timing::Event(_) => "事件间隔",
                Timing::Gap => "按键间隔",
            },
            3,
            TEXT,
        );
        self.panel([72, 102, 264, 40], WHITE, BLUE, 8);
        let w = 10 * value.len() as i32;
        if selected && !value.is_empty() {
            self.block([82, 110, w + 3, 24], 0xdbe6ff, 3)
        } else {
            self.block([85 + w, 114, 1, 17], BLUE, 0)
        }
        self.left([84, 102, 175, 40], value, 3, TEXT);
        self.mid([287, 102, 48, 40], "ms", 1, SUB);
        self.left(
            [73, 144, 252, 24],
            if timing != Timing::Gap {
                "范围  0 – 60000 ms"
            } else {
                "范围  1 – 60000 ms"
            },
            0,
            SUB,
        );
        self.btn([169, 185, 78, 33], "取消", Button::Cancel, false);
        self.btn([257, 185, 79, 33], "确定", Button::Accept, true);
    }
    fn capture_dialog(&mut self, c: Capture) {
        self.dialog(CAPTURE, Some(Button::CloseCapture));
        let title = match c {
            Capture::Control(0) => "设置启用快捷键",
            Capture::Control(_) => "设置停止快捷键",
            Capture::Trigger => "绑定宏按键",
            _ => "设置按键",
        };
        self.left([68, 63, 226, 29], title, 3, TEXT);
        self.block(KEY_PAD, LIGHT, 9);
        self.mid(
            KEY_PAD,
            if matches!(c, Capture::Control(_)) {
                "请按下快捷键"
            } else {
                "按下键盘按键或在此点击鼠标"
            },
            2,
            BLUE,
        );
        self.left([69, 180, 176, 34], "15 秒后自动取消", 0, SUB);
        self.btn([260, 181, 80, 33], "取消", Button::CloseCapture, false);
    }
    fn recorder(&mut self, d: &Draft, live: bool) {
        self.dialog(RECORDER, None);
        if live {
            self.block([25, 32, 8, 8], RED, 4)
        }
        self.left(
            [if live { 41 } else { 25 }, 20, 156, 32],
            if live {
                "录制宏命令"
            } else {
                "编辑宏命令"
            },
            3,
            TEXT,
        );
        if live {
            self.block(PAD, LIGHT, 7);
            self.mid(PAD, "鼠标左键录制区", 1, BLUE);
        } else {
            self.block([194, 21, 188, 30], LIGHT, 7);
            self.mid(
                [198, 21, 180, 30],
                &format!(
                    "绑定按键    {}",
                    d.binding.map(shortcut).unwrap_or("未绑定".into())
                ),
                1,
                BLUE,
            );
            self.hit([194, 21, 188, 30], Button::Bind);
        }
        self.block([24, 61, 360, 23], BG, 6);
        for (x, t) in [
            (30, "序号"),
            (82, "按键"),
            (183, "操作"),
            (259, "间隔 (ms)"),
        ] {
            self.left([x, 61, 90, 23], t, 0, SUB);
        }
        for (i, e) in d.events.iter().enumerate().skip(d.page * PAGE).take(PAGE) {
            let y = 86 + (i % PAGE) as i32 * 25;
            self.left([30, y, 40, 24], &(i + 1).to_string(), 0, SUB);
            self.left(
                [183, y, 55, 24],
                if e.down { "按下" } else { "松开" },
                1,
                if e.down { GREEN } else { SUB },
            );
            for (x, w, t, b) in [
                (72, 99, label(e.key), Button::Replace(i)),
                (
                    249,
                    88,
                    e.ms.to_string(),
                    Button::Interval(Timing::Event(i)),
                ),
            ] {
                let r = [x, y + 1, w, 22];
                self.block(r, BG, 6);
                self.hit(r, b);
                self.left([x + 10, y, w - 12, 24], &t, 1, TEXT)
            }
            self.plain([349, y, 35, 24], "×", Button::DeleteEvent(i));
        }
        if d.events.is_empty() {
            self.mid([0, 126, WIDTH, 34], "按下键盘或鼠标键", 1, SUB)
        }
        if live {
            self.btn([24, 233, 100, 31], "结束录制", Button::Finish, false)
        } else {
            self.btn([24, 233, 92, 31], "开始录制", Button::Resume, false);
            let pages = d.events.len().div_ceil(PAGE);
            if pages > 1 {
                if d.page > 0 {
                    self.plain([118, 233, 23, 31], "‹", Button::Page(d.page - 1))
                }
                self.mid(
                    [140, 233, 48, 31],
                    &format!("{}/{}", d.page + 1, pages),
                    0,
                    SUB,
                );
                if d.page + 1 < pages {
                    self.plain([188, 233, 24, 31], "›", Button::Page(d.page + 1))
                }
            }
        }
        self.btn([217, 233, 78, 31], "取消", Button::Cancel, false);
        self.btn([305, 233, 78, 31], "确定", Button::Accept, true);
    }
}
const PAD: Rect = [221, 21, 161, 30];
const KEY_PAD: Rect = [68, 103, 272, 59];
pub fn in_pad(c: Capture, x: i32, y: i32) -> bool {
    let [l, t, w, h] = if c == Capture::Record { PAD } else { KEY_PAD };
    x >= l && x < l + w && y >= t && y < t + h
}

// Blend a translucent slate scrim into the existing 32-bit DIB between layers.
unsafe fn dim(bits: *mut std::ffi::c_void, len: usize) {
    unsafe {
        GdiFlush();
        for p in std::slice::from_raw_parts_mut(bits.cast::<u32>(), len) {
            *p = ((*p & 0xfefefe) >> 1) + ((*p & 0xf8f8f8) >> 3) + 0x091027;
        }
    }
}
#[derive(Default)]
pub struct Fonts {
    dpi: i32,
    handles: [HFONT; 4],
}
impl Fonts {
    fn get(&mut self, dpi: i32) -> [HFONT; 4] {
        if self.dpi != dpi {
            *self = Self::default();
            self.dpi = dpi;
            unsafe {
                self.handles =
                    [(11, 400), (13, 400), (13, 500), (17, 700)].map(|(size, weight)| {
                        CreateFontW(
                            -scale(size, dpi),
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
            }
        }
        self.handles
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for f in self.handles {
            if !f.is_null() {
                unsafe {
                    DeleteObject(f);
                }
            }
        }
    }
}

pub fn paint(hwnd: HWND, app: &mut App) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(hwnd, &mut ps);
        let r = ps.rcPaint;
        let (left, top) = (r.left, r.top);
        let (width, height) = (r.right - left, r.bottom - top);
        if width <= 0 || height <= 0 {
            EndPaint(hwnd, &ps);
            return;
        }
        let dc = CreateCompatibleDC(screen);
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
        let fonts = app.fonts.get(app.dpi * z);
        SetViewportOrgEx(dc, -left * z, -top * z, std::ptr::null_mut());
        let mut c = Canvas {
            dc,
            dpi: app.dpi * z,
            fonts,
            buttons: std::mem::take(&mut app.buttons),
        };
        c.buttons.clear();
        c.block([0, 0, WIDTH, HEIGHT], BG, 0);
        c.header(app);
        c.actions(app);
        c.parameters(app);
        let len = (width * z * height * z) as usize;
        if let Some(d) = &app.draft {
            dim(bits, len);
            c.recorder(d, app.capture == Some(Capture::Record));
        }
        if let Some(msg) = app.warning {
            dim(bits, len);
            c.notice(msg, app.edit.is_some());
        } else if app.show_diagnostics {
            dim(bits, len);
            c.diagnostics(app);
        } else if let Some((target, value)) = &app.edit {
            dim(bits, len);
            c.number(*target, value, app.select_number);
        } else if let Some(mode) = app.capture
            && mode != Capture::Record
        {
            dim(bits, len);
            c.capture_dialog(mode);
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
        SetViewportOrgEx(dc, 0, 0, std::ptr::null_mut());
        BitBlt(screen, left, top, width, height, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);

        EndPaint(hwnd, &ps);
    }
}

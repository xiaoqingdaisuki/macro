#![cfg_attr(not(test), windows_subsystem = "windows")]
mod app;
mod chime;
mod config;
mod engine;
mod hooks;
mod input;
mod model;
mod view;

use app::{App, Button};
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
};
use view::{HEIGHT, WIDTH, scale};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{HiDpi::*, Input::KeyboardAndMouse::GetKeyState, WindowsAndMessaging::*},
    },
    core::w,
};

thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
thread_local! {static PRESSED:Cell<Option<Button>>=const{Cell::new(None)};}
const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
fn dimensions(dpi: i32) -> (i32, i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: scale(WIDTH, dpi),
        bottom: scale(HEIGHT, dpi),
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut r, STYLE, 0, WS_EX_DLGMODALFRAME, dpi as u32);
    }
    (r.right - r.left, r.bottom - r.top)
}
fn update(hwnd: HWND, f: impl FnOnce(&mut App)) {
    let sound = APP.with_borrow_mut(|a| {
        let app = a.as_mut()?;
        let previous = app.enabled;
        f(app);
        app.buttons.clear();
        let acknowledge = std::mem::take(&mut app.acknowledge);
        (app.s.chime && (acknowledge || previous != app.enabled)).then_some(app.enabled)
    });
    if let Some(on) = sound {
        let ok = chime::play(on);
        APP.with_borrow_mut(|a| {
            if let Some(app) = a {
                app.diagnostics.sound = Some(ok)
            }
        });
    }

    unsafe {
        let Some((animate, link)) = APP.with_borrow_mut(|a| {
            let a = a.as_mut()?;
            if a.animation
                .is_some_and(|(start, _)| start.elapsed().as_millis() >= 160)
            {
                a.animation = None
            }
            Some((a.animation.is_some(), a.link.take()))
        }) else {
            return;
        };
        if animate && IsIconic(hwnd) == 0 {
            SetTimer(hwnd, 1, 15, None);
        } else {
            KillTimer(hwnd, 1);
        }
        InvalidateRect(hwnd, null(), 0);
        if IsIconic(hwnd) == 0 {
            UpdateWindow(hwnd);
        }
        if let Some(project) = link {
            let url = if project {
                w!("https://github.com/xiaoqingdaisuki/macro")
            } else {
                w!("https://github.com/xiaoqingdaisuki")
            };
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                hwnd,
                w!("open"),
                url,
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    }
}
fn hit(x: i32, y: i32) -> Option<Button> {
    APP.with_borrow(|a| {
        let a = a.as_ref()?;
        a.buttons
            .iter()
            .find(|(_, [l, t, w, h])| {
                x >= scale(*l, a.dpi)
                    && y >= scale(*t, a.dpi)
                    && x < scale(l + w, a.dpi)
                    && y < scale(t + h, a.dpi)
            })
            .map(|(b, _)| *b)
            .or_else(|| view::backdrop(a, x, y))
    })
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER if w == 1 => {
                let dirty = APP.with_borrow_mut(|a| {
                    let app = a.as_mut()?;
                    let (start, _) = app.animation?;
                    if start.elapsed().as_millis() >= 160 || IsIconic(hwnd) != 0 {
                        app.animation = None;
                        KillTimer(hwnd, 1);
                    }
                    let px = |x| scale(x, app.dpi);
                    Some(RECT {
                        left: px(355),
                        top: px(50),
                        right: px(400),
                        bottom: px(78),
                    })
                });
                if let Some(r) = dirty {
                    InvalidateRect(hwnd, &r, 0);
                } else {
                    KillTimer(hwnd, 1);
                }
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT if IsIconic(hwnd) != 0 => {
                ValidateRect(hwnd, null());
                return 0;
            }
            WM_SIZE if w == SIZE_MINIMIZED as usize => {
                APP.with_borrow_mut(|a| {
                    if let Some(app) = a {
                        app.fonts = Default::default();
                    }
                });
                return 0;
            }
            WM_SIZE => {
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            WM_PAINT => {
                APP.with_borrow_mut(|a| {
                    if let Some(app) = a {
                        view::paint(hwnd, app)
                    } else {
                        ValidateRect(hwnd, null());
                    }
                });
                return 0;
            }
            WM_LBUTTONDOWN => {
                PRESSED.set(hit(l as i16 as i32, (l >> 16) as i16 as i32));
                return 0;
            }
            WM_LBUTTONUP => {
                if let Some(b) = PRESSED.take()
                    && Some(b) == hit(l as i16 as i32, (l >> 16) as i16 as i32)
                {
                    update(hwnd, |a| a.click(b))
                }
                return 0;
            }
            WM_SETCURSOR if l as u16 == HTCLIENT as u16 => {
                let mut pt = POINT::default();
                GetCursorPos(&mut pt);
                ScreenToClient(hwnd, &mut pt);
                let id = if hit(pt.x, pt.y).is_some() {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                SetCursor(LoadCursorW(null_mut(), id));
                return 1;
            }
            WM_KEYDOWN if w == 9 => {
                let dirty = APP.with_borrow_mut(|a| {
                    let app = a.as_mut()?;
                    if !app.handles_key(9) {
                        return None;
                    }
                    let rect = |app: &App| {
                        app.focus
                            .and_then(|i| app.buttons.get(i))
                            .map(|(_, [x, y, w, h])| {
                                let px = |n| scale(n, app.dpi);
                                RECT {
                                    left: px(*x) - 1,
                                    top: px(*y) - 1,
                                    right: px(x + w) + 1,
                                    bottom: px(y + h) + 1,
                                }
                            })
                    };
                    let old = rect(app);
                    app.key(9, GetKeyState(16) < 0);
                    Some([old, rect(app)])
                });
                if let Some(regions) = dirty {
                    for rect in regions.iter().flatten() {
                        InvalidateRect(hwnd, rect, 0);
                    }
                    if IsIconic(hwnd) == 0 {
                        UpdateWindow(hwnd);
                    }
                }
                return 0;
            }
            WM_KEYDOWN => {
                if APP.with_borrow(|a| a.as_ref().is_some_and(|app| app.handles_key(w))) {
                    update(hwnd, |a| a.key(w, GetKeyState(16) < 0));
                }
                return 0;
            }
            WM_DPICHANGED => {
                let dpi = (w & 65535) as i32;
                let r = &*(l as *const RECT);
                let (width, height) = dimensions(dpi);
                APP.with_borrow_mut(|a| {
                    if let Some(app) = a {
                        app.dpi = dpi
                    }
                });
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            engine::CHANGED => {
                // Drain redundant notifications before handling all queued engine events.
                let mut pending = MSG::default();
                while PeekMessageW(
                    &mut pending,
                    hwnd,
                    engine::CHANGED,
                    engine::CHANGED,
                    PM_REMOVE,
                ) != 0
                {}
                update(hwnd, App::receive);
                return 0;
            }
            WM_POWERBROADCAST if w == 4 => {
                update(hwnd, |a| a.click(Button::Stop));
                return 1;
            }
            WM_DESTROY => {
                APP.with_borrow_mut(|a| {
                    a.take();
                });
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = w!("macro.MainWindow");
        let mutex = CreateMutexW(null(), 0, w!("Local\\macro.SingleInstance"));
        if mutex.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            let existing = FindWindowW(class, null());
            if !existing.is_null() {
                ShowWindow(existing, SW_RESTORE);
                SetForegroundWindow(existing);
            }
            return;
        }
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),

            ..Default::default()
        };
        RegisterClassW(&wc);
        let (width, height) = dimensions(GetDpiForSystem() as i32);
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class,
            w!(""),
            STYLE,
            (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
            (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            MessageBoxW(
                null_mut(),
                w!("无法创建主窗口"),
                w!("老情按键"),
                MB_ICONERROR,
            );
            return;
        }
        let app = App::new(hwnd as usize, GetDpiForWindow(hwnd) as i32);
        APP.with_borrow_mut(|a| *a = Some(app));
        ShowWindow(hwnd, SW_SHOWNORMAL);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CloseHandle(mutex);
    }
}

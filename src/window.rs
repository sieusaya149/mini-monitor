//! The window itself: placement, dragging, the menu and the timer.
use crate::autostart;
use crate::sample::{wide, Sort};
use crate::settings::Settings;
use crate::view::{View, HEIGHT, WIDTH};
use std::{mem, ptr};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

const CLASS: &str = "mini-monitor";
const REFRESH_MS: u32 = 1000;
const OPACITY: u8 = 240;

const CMD_SORT_CPU: usize = 1;
const CMD_SORT_MEMORY: usize = 2;
const CMD_SORT_IO: usize = 3;
const CMD_GROUP: usize = 4;
const CMD_ON_TOP: usize = 5;
const CMD_AUTOSTART: usize = 6;
const CMD_CORNER: usize = 7;
const CMD_EXIT: usize = 8;

/// Shows the window and returns when it is closed.
pub fn run() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CreateMutexW(ptr::null(), 0, wide(r"Local\mini-monitor").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // started twice: bring the running one back into sight
            let running = FindWindowW(wide(CLASS).as_ptr(), ptr::null());
            if !running.is_null() {
                move_to_corner(running);
            }
            return;
        }
        if create().is_null() {
            return;
        }
        let mut message: MSG = mem::zeroed();
        while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

unsafe fn create() -> HWND {
    let class = wide(CLASS);
    let module = GetModuleHandleW(ptr::null());
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: module,
        hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        ..mem::zeroed()
    });

    let settings = Settings::load();
    let (x, y) = settings.position.unwrap_or_default();
    let window = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
        class.as_ptr(),
        wide("Mini Monitor").as_ptr(),
        WS_POPUP,
        x,
        y,
        WIDTH,
        HEIGHT,
        ptr::null_mut(),
        ptr::null_mut(),
        module,
        ptr::null(),
    );
    if window.is_null() {
        return window;
    }
    let view = Box::new(View::new(settings, GetDpiForWindow(window)));
    let (width, height) = (view.px(WIDTH), view.px(HEIGHT));
    SetWindowPos(window, ptr::null_mut(), 0, 0, width, height, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    let center = POINT { x: x + width / 2, y: y + height / 2 };
    // the monitor it was on may be gone
    if settings.position.is_none() || MonitorFromPoint(center, MONITOR_DEFAULTTONULL).is_null() {
        move_to_corner(window);
    }
    SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(view) as isize);
    SetLayeredWindowAttributes(window, 0, OPACITY, LWA_ALPHA);
    ShowWindow(window, SW_SHOWNOACTIVATE);
    set_on_top(window, settings.always_on_top);
    SetTimer(window, 1, REFRESH_MS, None);
    window
}

/// The view belongs to the window. It is only touched from the window's thread, and callers do not
/// hold it across a call that runs a message loop, such as the menu.
unsafe fn view_of<'a>(window: HWND) -> Option<&'a mut View> {
    (GetWindowLongPtrW(window, GWLP_USERDATA) as *mut View).as_mut()
}

unsafe fn repaint(window: HWND) {
    InvalidateRect(window, ptr::null(), 0);
}

unsafe fn set_on_top(window: HWND, on_top: bool) {
    let layer = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
    SetWindowPos(window, layer, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
}

/// Windows or another program can take the topmost flag away. It is only set again when it is gone,
/// as setting it every second would cover open menus.
unsafe fn keep_on_top(window: HWND) {
    if GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0 {
        set_on_top(window, true);
    }
}

/// Bottom right of the current monitor, above the taskbar.
unsafe fn move_to_corner(window: HWND) {
    const GAP: i32 = 8;
    let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..mem::zeroed() };
    let mut rect: RECT = mem::zeroed();
    GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY), &mut monitor);
    GetWindowRect(window, &mut rect);
    let x = monitor.rcWork.right - (rect.right - rect.left) - GAP;
    let y = monitor.rcWork.bottom - (rect.bottom - rect.top) - GAP;
    SetWindowPos(window, ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
}

unsafe fn save(window: HWND) {
    let mut rect: RECT = mem::zeroed();
    if let Some(view) = view_of(window) {
        if GetWindowRect(window, &mut rect) != 0 {
            view.settings.position = Some((rect.left, rect.top));
        }
        view.settings.save();
    }
}

unsafe fn show_menu(window: HWND) {
    let Some(settings) = view_of(window).map(|v| v.settings) else { return };
    let menu = CreatePopupMenu();
    let item = |command: usize, text: &str, checked: bool| {
        let flags = MF_STRING | if checked { MF_CHECKED } else { 0 };
        AppendMenuW(menu, flags, command, wide(text).as_ptr());
    };
    let separator = || AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    item(CMD_SORT_CPU, "Sort by CPU", settings.sort == Sort::Cpu);
    item(CMD_SORT_MEMORY, "Sort by RAM", settings.sort == Sort::Memory);
    item(CMD_SORT_IO, "Sort by I/O", settings.sort == Sort::Io);
    separator();
    item(CMD_GROUP, "Group processes by name", settings.group_by_name);
    item(CMD_ON_TOP, "Always on top", settings.always_on_top);
    item(CMD_AUTOSTART, "Start with Windows", autostart::is_enabled());
    separator();
    item(CMD_CORNER, "Move to the bottom right corner", false);
    item(CMD_EXIT, "Exit", false);

    let mut cursor: POINT = mem::zeroed();
    GetCursorPos(&mut cursor);
    // without this the menu stays open when the user clicks elsewhere
    SetForegroundWindow(window);
    TrackPopupMenu(menu, TPM_RIGHTBUTTON, cursor.x, cursor.y, 0, window, ptr::null());
    DestroyMenu(menu);
}

unsafe fn run_command(window: HWND, command: usize) {
    let Some(view) = view_of(window) else { return };
    let settings = &mut view.settings;
    match command {
        CMD_SORT_CPU => settings.sort = Sort::Cpu,
        CMD_SORT_MEMORY => settings.sort = Sort::Memory,
        CMD_SORT_IO => settings.sort = Sort::Io,
        CMD_GROUP => settings.group_by_name = !settings.group_by_name,
        CMD_ON_TOP => {
            settings.always_on_top = !settings.always_on_top;
            set_on_top(window, settings.always_on_top);
        }
        CMD_AUTOSTART => autostart::set_enabled(!autostart::is_enabled()),
        CMD_CORNER => move_to_corner(window),
        CMD_EXIT => {
            DestroyWindow(window);
            return;
        }
        _ => return,
    }
    view.rank();
    save(window);
    repaint(window);
}

/// Mouse positions arrive as two signed 16-bit numbers.
fn point_from(lparam: LPARAM) -> POINT {
    POINT { x: lparam as i16 as i32, y: (lparam >> 16) as i16 as i32 }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_TIMER => {
            if let Some(view) = view_of(window) {
                view.refresh();
                if view.settings.always_on_top {
                    keep_on_top(window);
                }
                repaint(window);
            }
        }
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = mem::zeroed();
            let dc = BeginPaint(window, &mut paint);
            if let Some(view) = view_of(window) {
                view.paint(dc);
            }
            EndPaint(window, &paint);
        }
        // everything is painted anyway
        WM_ERASEBKGND => return 1,
        // the whole window acts as its title bar, so it can be dragged anywhere but at the column names
        WM_NCHITTEST => {
            let mut point = point_from(lparam);
            ScreenToClient(window, &mut point);
            let on_column = view_of(window).is_some_and(|v| v.column_at(point).is_some());
            return if on_column { HTCLIENT } else { HTCAPTION } as LRESULT;
        }
        WM_LBUTTONDOWN => {
            if let Some(sort) = view_of(window).and_then(|v| v.column_at(point_from(lparam))) {
                let command = match sort {
                    Sort::Cpu => CMD_SORT_CPU,
                    Sort::Memory => CMD_SORT_MEMORY,
                    Sort::Io => CMD_SORT_IO,
                };
                run_command(window, command);
            }
        }
        // a double click on a title bar would maximize the window
        WM_NCLBUTTONDBLCLK => {}
        WM_NCRBUTTONUP | WM_RBUTTONUP => show_menu(window),
        WM_COMMAND => run_command(window, wparam & 0xffff),
        WM_EXITSIZEMOVE => save(window),
        WM_DPICHANGED => {
            if let Some(view) = view_of(window) {
                view.set_dpi(wparam as u32 & 0xffff);
                let suggested = &*(lparam as *const RECT);
                let (width, height) = (view.px(WIDTH), view.px(HEIGHT));
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                SetWindowPos(window, ptr::null_mut(), suggested.left, suggested.top, width, height, flags);
                repaint(window);
            }
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(window, message, wparam, lparam),
    }
    0
}

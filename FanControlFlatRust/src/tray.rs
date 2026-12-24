#![allow(non_snake_case, dead_code)]

use eframe::egui;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use crate::win::{wide, Handle};

const WM_NULL: u32 = 0x0000;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = 0x0401;

const WM_APP: u32 = 0x8000;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_TRAY_ICON_ON: u32 = WM_APP + 2;
const WM_TRAY_ICON_OFF: u32 = WM_APP + 3;

const NIM_ADD: u32 = 0;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;

const IMAGE_ICON: u32 = 1;
const GWLP_USERDATA: i32 = -21;
const MF_STRING: u32 = 0x0;
const MF_SEPARATOR: u32 = 0x800;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_NONOTIFY: u32 = 0x0080;
const TPM_RETURNCMD: u32 = 0x0100;
const CMD_SHOW: u32 = 1;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;
const CMD_EXIT: u32 = 2;

const CLASS_NAME: &str = "FeiHuoLiuXingTrayWnd";

pub enum TrayEvent {
    Show,
    Quit,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Handle,
    message: u32,
    wParam: usize,
    lParam: isize,
    time: u32,
    pt: Point,
    lPrivate: u32,
}

#[repr(C)]
struct WndClassExW {
    cbSize: u32,
    style: u32,
    lpfnWndProc: Option<unsafe extern "system" fn(Handle, u32, usize, isize) -> isize>,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: Handle,
    hIcon: Handle,
    hCursor: Handle,
    hbrBackground: Handle,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
    hIconSm: Handle,
}

#[repr(C)]
struct NotifyIconDataW {
    cbSize: u32,
    hWnd: Handle,
    uID: u32,
    uFlags: u32,
    uCallbackMessage: u32,
    hIcon: Handle,
    szTip: [u16; 128],
    dwState: u32,
    dwStateMask: u32,
    szInfo: [u16; 256],
    uVersion: u32,
    szInfoTitle: [u16; 64],
    dwInfoFlags: u32,
    guidItem: [u8; 16],
    hBalloonIcon: Handle,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: *mut c_void,
    ) -> Handle;
    fn DefWindowProcW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn ShowWindow(hwnd: Handle, cmd: i32) -> i32;
    fn IsIconic(hwnd: Handle) -> i32;
    fn InvalidateRect(hwnd: Handle, rect: *const c_void, erase: i32) -> i32;
    fn SetWindowLongPtrW(hwnd: Handle, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
    fn LoadImageW(inst: Handle, name: *const u16, ty: u32, cx: i32, cy: i32, flags: u32) -> Handle;
    fn LoadIconW(inst: Handle, name: *const u16) -> Handle;
    fn CreatePopupMenu() -> Handle;
    fn AppendMenuW(menu: Handle, flags: u32, id: usize, item: *const u16) -> i32;
    fn TrackPopupMenu(
        menu: Handle,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: Handle,
        rect: *const c_void,
    ) -> i32;
    fn DestroyMenu(menu: Handle) -> i32;
    fn GetCursorPos(pt: *mut Point) -> i32;
    fn SetForegroundWindow(hwnd: Handle) -> i32;
    fn PostMessageW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(msg: u32, data: *const NotifyIconDataW) -> i32;
}

struct TrayState {
    nid: NotifyIconDataW,
    events: Arc<Mutex<Vec<TrayEvent>>>,
    ctx: egui::Context,
    icon_on: bool,
    taskbar_created: u32,
    main_hwnd: Arc<AtomicIsize>,
    quit: Arc<AtomicBool>,
}

fn emit(st: &TrayState, ev: TrayEvent) {
    if let Ok(mut q) = st.events.lock() {
        q.push(ev);
    }
    st.ctx.request_repaint();
}

unsafe fn add_icon(st: &mut TrayState) {
    if st.icon_on || st.nid.hIcon.is_null() {
        return;
    }
    if Shell_NotifyIconW(NIM_ADD, &st.nid) != 0 {
        st.icon_on = true;
    }
}

unsafe fn remove_icon(st: &mut TrayState) {
    if st.icon_on {
        Shell_NotifyIconW(NIM_DELETE, &st.nid);
        st.icon_on = false;
    }
}

unsafe fn activate_main(st: &TrayState) {
    let hwnd = st.main_hwnd.load(Ordering::Acquire) as Handle;
    if hwnd.is_null() {
        return;
    }
    if IsIconic(hwnd) != 0 {
        ShowWindow(hwnd, SW_RESTORE);
    } else {
        ShowWindow(hwnd, SW_SHOW);
    }
    SetForegroundWindow(hwnd);
    InvalidateRect(hwnd, std::ptr::null(), 0);
}

unsafe fn show_menu(st: &mut TrayState) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let show = wide("显示主窗口");
    let quit = wide("退出");
    AppendMenuW(menu, MF_STRING, CMD_SHOW as usize, show.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(menu, MF_STRING, CMD_EXIT as usize, quit.as_ptr());
    let mut pt = Point { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let hwnd = st.nid.hWnd;
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    if cmd == CMD_SHOW as i32 {
        activate_main(st);
        emit(st, TrayEvent::Show);
    } else if cmd == CMD_EXIT as i32 {
        st.quit.store(true, Ordering::Release);
        activate_main(st);
        emit(st, TrayEvent::Quit);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: Handle,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;
    if msg == WM_TRAY_CALLBACK {
        let ev = lparam as u32;
        if ev == WM_LBUTTONUP
            || ev == WM_LBUTTONDBLCLK
            || ev == NIN_SELECT
            || ev == NIN_KEYSELECT
        {
            activate_main(st);
            emit(st, TrayEvent::Show);
        } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
            show_menu(st);
        }
        return 0;
    }
    if msg == WM_TRAY_ICON_ON {
        add_icon(st);
        return 0;
    }
    if msg == WM_TRAY_ICON_OFF {
        remove_icon(st);
        return 0;
    }
    if st.taskbar_created != 0 && msg == st.taskbar_created {
        if st.icon_on {
            st.icon_on = false;
            add_icon(st);
        }
        return 0;
    }
    match msg {
        WM_CLOSE => {
            remove_icon(st);
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn tray_thread(
    ctx: egui::Context,
    events: Arc<Mutex<Vec<TrayEvent>>>,
    ready: mpsc::Sender<Option<isize>>,
    main_hwnd: Arc<AtomicIsize>,
    quit: Arc<AtomicBool>,
) {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS_NAME);
        let wc = WndClassExW {
            cbSize: std::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        let _ = RegisterClassExW(&wc);
        let title = wide("飞火流星");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            let _ = ready.send(None);
            return;
        }
        let hicon = {
            let img = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, 16, 16, 0);
            if img.is_null() {
                LoadIconW(hinst, 1 as *const u16)
            } else {
                img
            }
        };
        let mut tip = [0u16; 128];
        for (i, c) in "飞火流星 - 风扇温控".encode_utf16().take(127).enumerate() {
            tip[i] = c;
        }
        let nid = NotifyIconDataW {
            cbSize: std::mem::size_of::<NotifyIconDataW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: hicon,
            szTip: tip,
            dwState: 0,
            dwStateMask: 0,
            szInfo: [0u16; 256],
            uVersion: 0,
            szInfoTitle: [0u16; 64],
            dwInfoFlags: 0,
            guidItem: [0u8; 16],
            hBalloonIcon: std::ptr::null_mut(),
        };
        let tc_name = wide("TaskbarCreated");
        let taskbar_created = RegisterWindowMessageW(tc_name.as_ptr());
        let state = Box::new(TrayState {
            nid,
            events,
            ctx,
            icon_on: false,
            taskbar_created,
            main_hwnd,
            quit,
        });
        let state_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        let _ = ready.send(Some(hwnd as isize));
        let mut msg: Msg = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let st = &mut *state_ptr;
        remove_icon(st);
        drop(Box::from_raw(state_ptr));
    }
}

pub struct Tray {
    hwnd: Handle,
    events: Arc<Mutex<Vec<TrayEvent>>>,
    icon_on: bool,
    main_hwnd: Arc<AtomicIsize>,
    quit: Arc<AtomicBool>,
}

impl Tray {
    pub fn spawn(ctx: egui::Context) -> Option<Self> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let main_hwnd = Arc::new(AtomicIsize::new(0));
        let quit = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<Option<isize>>();
        let ev = events.clone();
        let mh = main_hwnd.clone();
        let q = quit.clone();
        std::thread::Builder::new()
            .name("tray".to_string())
            .spawn(move || tray_thread(ctx, ev, tx, mh, q))
            .ok()?;
        let hwnd = rx.recv_timeout(Duration::from_secs(3)).ok()?? as isize as Handle;
        Some(Self {
            hwnd,
            events,
            icon_on: false,
            main_hwnd,
            quit,
        })
    }

    pub fn set_main_window(&mut self, hwnd: isize) {
        if self.main_hwnd.load(Ordering::Acquire) != hwnd {
            self.main_hwnd.store(hwnd, Ordering::Release);
        }
    }

    pub fn hide_main(&self) {
        let hwnd = self.main_hwnd.load(Ordering::Acquire) as Handle;
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    pub fn show_main(&self) {
        let hwnd = self.main_hwnd.load(Ordering::Acquire) as Handle;
        if !hwnd.is_null() {
            unsafe {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                } else {
                    ShowWindow(hwnd, SW_SHOW);
                }
                SetForegroundWindow(hwnd);
            }
        }
    }

    pub fn quit_requested(&self) -> bool {
        self.quit.load(Ordering::Acquire)
    }

    pub fn request_quit(&self) {
        self.quit.store(true, Ordering::Release);
    }

    pub fn set_icon(&mut self, on: bool) {
        if self.icon_on == on {
            return;
        }
        self.icon_on = on;
        unsafe {
            PostMessageW(
                self.hwnd,
                if on { WM_TRAY_ICON_ON } else { WM_TRAY_ICON_OFF },
                0,
                0,
            );
        }
    }

    pub fn poll(&self) -> Vec<TrayEvent> {
        self.events
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
        }
    }
}

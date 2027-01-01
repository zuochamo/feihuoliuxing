//! Linux 版暂不提供系统托盘（与 egui 的 X11/Wayland 集成复杂度较高），接口保持空实现。
#![allow(dead_code)]

use eframe::egui;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayEvent {
    Show,
    Quit,
}

pub struct Tray {
    quit: bool,
}

impl Tray {
    pub fn spawn(_ctx: egui::Context) -> Option<Self> {
        None
    }
    pub fn set_main_window(&mut self, _hwnd: isize) {}
    pub fn hide_main(&self) {}
    pub fn show_main(&self) {}
    pub fn quit_requested(&self) -> bool {
        self.quit
    }
    pub fn request_quit(&self) {}
    pub fn set_icon(&mut self, _on: bool) {}
    pub fn poll(&self) -> Vec<TrayEvent> {
        Vec::new()
    }
}

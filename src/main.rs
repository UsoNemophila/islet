#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alarm;
mod app;
mod autostart;
mod battery;
mod calendar;
mod claude_api;
mod color;
mod config;
mod fullscreen;
mod glyph;
mod hanzi;
mod hardware;
mod install;
mod installer;
mod hover;
mod hotkeys;
mod i18n;
mod ime;
mod jump;
mod jump_win;
mod layout;
mod limits;
mod lrc;
mod lyrics;
mod notify;
mod notify_send;
mod media;
mod monitor;
mod occlusion;
mod pages;
mod pdh;
mod modules;
mod render;
mod scene;
mod settings_items;
mod settings_layout;
mod spring;
mod taskbar;
mod textenc;
mod theme;
mod timeline;
mod todo;
mod todo_input;
mod tray;
mod usage;

use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

fn main() {
    match install::Cli::parse(std::env::args().skip(1)) {
        install::Cli::Install => return installer::install(),
        install::Cli::Uninstall => return installer::uninstall(),
        install::Cli::Notify => return notify_send::run(),
        install::Cli::Run => {}
    }
    // Single instance: a second copy exits at once. The handle stays open
    // (and the mutex owned) for the life of the process.
    let _instance = unsafe { CreateMutexW(None, true, w!("Local\\islet-single-instance")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }
    // Must precede window creation; failure (e.g. already set by manifest) is harmless.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Err(e) = app::run() {
        eprintln!("islet: {e}");
        std::process::exit(1);
    }
}

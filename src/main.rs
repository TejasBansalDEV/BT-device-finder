#![windows_subsystem = "windows"]

mod app;
mod model;
#[cfg_attr(windows, path = "scan_windows.rs")]
#[cfg_attr(not(windows), path = "scan_demo.rs")]
mod scan;
#[cfg(windows)]
mod scan_demo;
mod sound;

use eframe::egui;
use std::sync::mpsc;

fn main() {
    let demo = cfg!(not(windows)) || std::env::args().any(|a| a == "--demo");
    let (tx, rx) = mpsc::channel();
    #[cfg(windows)]
    if demo {
        scan_demo::spawn(tx);
    } else {
        scan::spawn(tx);
    }
    #[cfg(not(windows))]
    scan::spawn(tx);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(if demo { "BT Finder \u{2013} demo" } else { "BT Finder" })
        .with_inner_size([380.0, 620.0])
        .with_min_inner_size([320.0, 480.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let result = eframe::run_native(
        "BT Finder",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(&cc.egui_ctx, rx, demo)))),
    );
    if let Err(error) = result {
        fatal(&format!("BT Finder could not open its window.\n\n{error}\n\nUpdating the graphics driver usually fixes this."));
    }
}

/// There is no console to print to, so show a message box.
#[cfg(windows)]
fn fatal(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    use windows::core::{HSTRING, w};
    // SAFETY: both strings outlive the call.
    unsafe {
        MessageBoxW(None, &HSTRING::from(message), w!("BT Finder"), MB_ICONERROR);
    }
}

#[cfg(not(windows))]
fn fatal(message: &str) {
    eprintln!("{message}");
}

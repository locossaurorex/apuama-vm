//! This computer's text clipboard, for sharing with SPICE guests. Through GTK because
//! WebKitGTK refuses navigator.clipboard.readText() even with clipboard access enabled.
// shortcut: Linux only; the macOS port needs its own two bodies

use crate::libvirt::CmdResult;
use gtk::{gdk::SELECTION_CLIPBOARD, Clipboard};
use std::{sync::mpsc, time::Duration};
use tauri::AppHandle;

#[tauri::command]
pub async fn clipboard_read(app: AppHandle) -> CmdResult<String> {
    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        Clipboard::get(&SELECTION_CLIPBOARD).request_text(move |_, text| {
            let _ = tx.send(text.unwrap_or_default().to_string());
        });
    })
    .map_err(|e| e.to_string())?;
    // the program that owns the clipboard may never answer
    tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(3)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn clipboard_write(app: AppHandle, text: String) -> CmdResult<()> {
    // the text comes from the guest: a NUL would panic in the conversion to a C string
    let text = text.replace('\0', "");
    app.run_on_main_thread(move || Clipboard::get(&SELECTION_CLIPBOARD).set_text(&text)).map_err(|e| e.to_string())
}

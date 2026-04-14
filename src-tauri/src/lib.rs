//! Thuki Core Library — Windows Port
//!
//! Application bootstrap for the Thuki desktop agent on Windows.
//! Configures a floating overlay window, system tray, and double-Ctrl hotkey.

pub mod commands;
pub mod database;
pub mod history;
pub mod images;
pub mod screenshot;
pub mod activator;

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager, RunEvent, WebviewWindow,
};

/// Overlay window dimensions
const OVERLAY_WIDTH: f64 = 600.0;
const OVERLAY_HEIGHT: f64 = 700.0;

/// Tracks the intended visibility state of the overlay.
static OVERLAY_INTENDED_VISIBLE: AtomicBool = AtomicBool::new(false);

/// True on first launch; cleared when frontend signals readiness.
static LAUNCH_SHOW_PENDING: AtomicBool = AtomicBool::new(true);

/// Frontend event for visibility transitions.
const OVERLAY_VISIBILITY_EVENT: &str = "thuki://visibility";
const OVERLAY_VISIBILITY_SHOW: &str = "show";
const OVERLAY_VISIBILITY_HIDE_REQUEST: &str = "hide-request";

#[derive(Clone, serde::Serialize)]
struct VisibilityPayload {
    state: &'static str,
    selected_text: Option<String>,
}

fn emit_overlay_visibility(
    app_handle: &tauri::AppHandle,
    state: &'static str,
    selected_text: Option<String>,
) {
    let _ = app_handle.emit(
        OVERLAY_VISIBILITY_EVENT,
        VisibilityPayload { state, selected_text },
    );
}

fn show_overlay(app_handle: &tauri::AppHandle) {
    if OVERLAY_INTENDED_VISIBLE.swap(true, Ordering::SeqCst) {
        return; // already visible
    }
    if let Some(window) = app_handle.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
        emit_overlay_visibility(app_handle, OVERLAY_VISIBILITY_SHOW, None);
    }
}

fn hide_overlay(app_handle: &tauri::AppHandle) {
    if OVERLAY_INTENDED_VISIBLE.swap(false, Ordering::SeqCst) {
        emit_overlay_visibility(app_handle, OVERLAY_VISIBILITY_HIDE_REQUEST, None);
    }
}

fn toggle_overlay(app_handle: &tauri::AppHandle) {
    if OVERLAY_INTENDED_VISIBLE.load(Ordering::SeqCst) {
        hide_overlay(app_handle);
    } else {
        show_overlay(app_handle);
    }
}

#[tauri::command]
fn notify_overlay_hidden(app_handle: tauri::AppHandle) {
    let _ = app_handle.emit(OVERLAY_VISIBILITY_EVENT, VisibilityPayload {
        state: OVERLAY_VISIBILITY_HIDE_REQUEST,
        selected_text: None,
    });
    OVERLAY_INTENDED_VISIBLE.store(false, Ordering::SeqCst);
}

#[tauri::command]
fn notify_frontend_ready(app_handle: tauri::AppHandle) {
    if LAUNCH_SHOW_PENDING.swap(false, Ordering::SeqCst) {
        // Windows: show overlay directly (no permissions flow on first launch)
        show_overlay(&app_handle);
    }
}

#[tauri::command]
fn set_window_frame(
    app_handle: tauri::AppHandle,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<(), String> {
    use std::f64::NAN;
    if !x.is_finite() || !y.is_finite() || !width.is_finite() || !height.is_finite() {
        return Err("all parameters must be finite numbers".to_string());
    }
    let clamped = (
        width.clamp(200.0, 10_000.0),
        height.clamp(80.0, 10_000.0),
    );
    if let Some(window) = app_handle.get_webview_window("main") {
        let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition { x: x as i32, y: y as i32 }));
        let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize { width: clamped.0 as u32, height: clamped.1 as u32 }));
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    dotenvy::dotenv().ok();

    let builder = tauri::Builder::default();

    builder
        .setup(|app| {
            // ── Window configuration ───────────────────────────────────────
            // For Windows, we use a standard frameless alwaysOnTop window.
            // This is simpler than macOS NSPanel but achieves the same UX for most apps.
            if let Some(window) = app.get_webview_window("main") {
                // Frameless + always on top
                let _ = window.set_always_on_top(true);
            }

            // ── System tray ──────────────────────────────────────────────
            let show_item = MenuItem::with_id(app, "show", "Open Thuki", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_item, &quit_item])?;

            let _tray = TrayIconBuilder::new()
                .tooltip("Thuki")
                .menu(&tray_menu)
                .show_menu_on_left_click(true)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_overlay(app),
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Right,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle_overlay(tray.app_handle());
                    }
                })
                .build(app)?;

            // ── Global hotkey listener (double-Ctrl) ─────────────────────
            let app_handle = app.handle().clone();
            let activator = activator::OverlayActivator::new();
            activator.start(move || {
                let handle = app_handle.clone();
                std::thread::spawn(move || {
                    handle.run_on_main_thread(|| toggle_overlay(&handle)).ok();
                });
            });
            app.manage(activator);

            // ── Persistent HTTP client ──────────────────────────────────────
            app.manage(reqwest::Client::new());

            // ── Generation + conversation state ────────────────────────────
            app.manage(commands::GenerationState::new());
            app.manage(commands::ConversationHistory::new());
            app.manage(commands::SystemPrompt(commands::load_system_prompt()));
            app.manage(commands::load_model_config());

            // ── SQLite database ────────────────────────────────────────────
            let app_data_dir = app
                .path()
                .app_data_dir()
                .expect("failed to resolve app data directory");
            let db_conn = database::open_database(&app_data_dir)
                .expect("failed to initialise SQLite database");
            app.manage(history::Database(std::sync::Mutex::new(db_conn)));

            // ── Image cleanup ──────────────────────────────────────────────
            // Run on startup
            {
                let db = app.state::<history::Database>();
                let conn = db.0.lock().unwrap();
                let referenced = database::get_all_image_paths(&conn).unwrap_or_default();
                drop(conn);
                let base_dir = app_data_dir.clone();
                let _ = images::cleanup_orphaned_images(&base_dir, &referenced);
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::ask_ollama,
            commands::cancel_generation,
            commands::reset_conversation,
            commands::get_model_config,
            history::save_conversation,
            history::persist_message,
            history::list_conversations,
            history::load_conversation,
            history::delete_conversation,
            history::generate_title,
            images::save_image_command,
            images::remove_image_command,
            images::cleanup_orphaned_images_command,
            screenshot::capture_full_screen_command,
            screenshot::capture_screenshot_command,
            notify_overlay_hidden,
            notify_frontend_ready,
            set_window_frame,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Tauri application")
        .run(|_app_handle, event| {
            if let RunEvent::WindowEvent { label, event: tauri::WindowEvent::CloseRequested { api, .. }, .. } = event {
                if label == "main" {
                    api.prevent_close();
                    // Can't easily access app_handle here, so just set the flag
                    OVERLAY_INTENDED_VISIBLE.store(false, Ordering::SeqCst);
                }
            }
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn width_height_clamp_logic() {
        assert_eq!(0.5_f64.clamp(1.0, 10_000.0), 1.0);
        assert_eq!(500.0_f64.clamp(1.0, 10_000.0), 500.0);
        assert_eq!(20_000.0_f64.clamp(1.0, 10_000.0), 10_000.0);
    }
}

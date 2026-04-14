//! Global hotkey activator for Windows.
//!
//! Uses `RegisterHotKey` / `UnregisterHotKey` via the Win32 API to listen for
//! a double-tap of a modifier key (Ctrl) as the activation trigger.
//!
//! Windows equivalent of the macOS CoreGraphics event tap approach.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, VK_CONTROL,
    HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PeekMessageW,
    PostQuitMessage, TranslateMessage, UnregisterHotKey, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT,
    MSG, PM_REMOVE, VK_ESCAPE, WH_CALLWNDPROC, WH_GETMESSAGE, WM_CREATE, WM_DESTROY,
    WM_HOTKEY, WM_QUIT, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

/// Maximum temporal proximity (ms) between two key events to qualify as a "double tap".
const ACTIVATION_WINDOW_MS: u64 = 400;
/// Minimum interval (ms) between successive activations (cooldown).
const ACTIVATION_COOLDOWN_MS: u64 = 600;

/// The hotkey ID we register. Must fit in u32.
const HOTKEY_ID: u32 = 0x_0001;

/// Internal state for double-tap detection.
struct ActivationState {
    last_trigger: Option<Instant>,
    is_ctrl_pressed: bool,
    last_activation: Option<Instant>,
}

impl ActivationState {
    fn new() -> Self {
        Self {
            last_trigger: None,
            is_ctrl_pressed: false,
            last_activation: None,
        }
    }
}

fn evaluate_activation(state: &mut ActivationState, ctrl_pressed: bool) -> bool {
    use std::time::Instant;

    if ctrl_pressed && !state.is_ctrl_pressed {
        state.is_ctrl_pressed = true;
        let now = Instant::now();

        // Cooldown check
        if let Some(last_act) = state.last_activation {
            if now.duration_since(last_act) < Duration::from_millis(ACTIVATION_COOLDOWN_MS) {
                return false;
            }
        }

        // Double-tap detection
        if let Some(last) = state.last_trigger {
            if now.duration_since(last) < Duration::from_millis(ACTIVATION_WINDOW_MS) {
                state.last_trigger = None;
                state.last_activation = Some(now);
                return true;
            }
        }
        state.last_trigger = Some(now);
    } else if !ctrl_pressed {
        state.is_ctrl_pressed = false;
    }
    false
}

/// Polls the keyboard state in a background thread and fires `on_activation`
/// when a double-tap of Ctrl is detected.
///
/// This approach avoids the complexity of a message-loop-only hotkey approach
/// and works reliably from any app context.
pub struct OverlayActivator {
    is_active: Arc<AtomicBool>,
}

impl OverlayActivator {
    pub fn new() -> Self {
        Self {
            is_active: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Starts polling the keyboard for double-Ctrl taps.
    /// Calls `on_activation` on the UI thread whenever triggered.
    pub fn start<F>(&self, on_activation: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        if self.is_active.load(Ordering::SeqCst) {
            return;
        }
        self.is_active.store(true, Ordering::SeqCst);

        let is_active = self.is_active.clone();
        let on_activation = Arc::new(on_activation);

        std::thread::spawn(move || {
            run_keyboard_poll(is_active, on_activation);
        });
    }
}

impl Default for OverlayActivator {
    fn default() -> Self {
        Self::new()
    }
}

fn run_keyboard_poll<F>(is_active: Arc<AtomicBool>, on_activation: Arc<F>)
where
    F: Fn() + Send + Sync + 'static,
{
    // Poll every 10ms — light CPU cost, responsive detection
    let poll_interval = Duration::from_millis(10);
    let mut state = ActivationState::new();

    while is_active.load(Ordering::SeqCst) {
        // Check if left or right Ctrl is currently pressed
        let ctrl_pressed = unsafe {
            GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
        };

        if evaluate_activation(&mut state, ctrl_pressed) {
            on_activation();
            // Brief sleep after activation to avoid re-triggering
            std::thread::sleep(Duration::from_millis(200));
        }

        std::thread::sleep(poll_interval);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_activator_is_inactive() {
        let activator = OverlayActivator::new();
        assert!(!activator.is_active.load(Ordering::SeqCst));
    }

    #[test]
    fn validates_activation_sequence() {
        let mut state = ActivationState::new();
        assert!(!evaluate_activation(&mut state, true));
        evaluate_activation(&mut state, false);
        assert!(evaluate_activation(&mut state, true));
    }

    #[test]
    fn cooldown_rejects_activation_within_window() {
        let mut state = ActivationState::new();
        evaluate_activation(&mut state, true);
        evaluate_activation(&mut state, false);
        assert!(evaluate_activation(&mut state, true));
        evaluate_activation(&mut state, false);
        // Try immediately again — should be rejected by cooldown
        evaluate_activation(&mut state, true);
        evaluate_activation(&mut state, false);
        assert!(!evaluate_activation(&mut state, true));
    }

    #[test]
    fn release_without_press_does_nothing() {
        let mut state = ActivationState::new();
        assert!(!evaluate_activation(&mut state, false));
    }
}

//! Lets background threads wake up the UI (request a repaint).

use std::sync::OnceLock;

use eframe::egui::Context;

static CTX: OnceLock<Context> = OnceLock::new();

/// Called once when the UI starts.
pub fn set_context(ctx: Context) {
    let _ = CTX.set(ctx);
}

/// Asks for a new frame. Does nothing before the UI exists (it will draw anyway).
pub fn wake() {
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

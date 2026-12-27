//! "Always on top": the window stays above the other windows. Not saved, off at start.

use eframe::egui;

use super::RustViewApp;

/// True when the level has to be applied again: full screen has just been left (the system
/// may reset the level on the way) and the option is on.
fn level_lost(was_fullscreen: bool, fullscreen: bool, always_on_top: bool) -> bool {
    was_fullscreen && !fullscreen && always_on_top
}

impl RustViewApp {
    pub(super) fn toggle_always_on_top(&mut self, ctx: &egui::Context) {
        self.always_on_top = !self.always_on_top;
        log::info!("always on top: {}", self.always_on_top);
        send_level(ctx, self.always_on_top);
        crate::platform::set_always_on_top_check(self.always_on_top);
    }

    /// Call every frame. `fullscreen`: the window is full screen or still on its way out.
    pub(super) fn keep_window_level(&mut self, ctx: &egui::Context, fullscreen: bool) {
        if level_lost(self.was_fullscreen, fullscreen, self.always_on_top) {
            send_level(ctx, true);
        }
        self.was_fullscreen = fullscreen;
    }
}

fn send_level(ctx: &egui::Context, on_top: bool) {
    let level = if on_top {
        egui::WindowLevel::AlwaysOnTop
    } else {
        egui::WindowLevel::Normal
    };
    ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_is_applied_again_only_when_full_screen_is_left() {
        assert!(level_lost(true, false, true));
        // staying windowed or full screen, or entering full screen: nothing to do
        assert!(!level_lost(false, false, true));
        assert!(!level_lost(true, true, true));
        assert!(!level_lost(false, true, true));
    }

    #[test]
    fn nothing_is_applied_while_the_option_is_off() {
        assert!(!level_lost(true, false, false));
    }
}

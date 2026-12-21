//! Mouse, trackpad and keyboard handling of the viewer.

use eframe::egui::{
    self, Event, Key, MouseWheelSource, MouseWheelUnit, PointerButton, Response, TouchPhase,
};

use super::view::{Frame, View};
use crate::decode::Orientation;
use crate::editor::effects::{EffectKind, InstantEffect};
use crate::settings::{Show, SortBy};

/// Something the app must do in response to input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Next,
    Prev,
    First,
    Last,
    ToggleFullscreen,
    Escape,
    /// Animation: play / pause.
    TogglePause,
    /// Animation or video: one frame forward (+1) or back (-1), pausing.
    StepFrame(isize),
    /// Video: jump by this many seconds.
    Seek(f64),
    /// Video: change the volume by this much (0-100 scale).
    Volume(f64),
    /// Video: mute on / off.
    ToggleMute,
    /// Move the file to the Trash.
    Trash,
    Rename,
    CopyToFolder,
    MoveToFolder,
    /// Show the file in the Finder / Explorer.
    Reveal,
    CopyImage,
    CopyPath,
    /// Take back the last file operation.
    Undo,
    /// Rotate or flip (losslessly for JPEG, else only the view).
    Turn(Orientation),
    SortBy(SortBy),
    ToggleDescending,
    Show(Show),
    /// Editor: do again what was undone.
    Redo,
    /// Save over the file (⌘S) / to a new file (⌘⇧S).
    Save,
    SaveAs,
    /// E: open or close the editor.
    ToggleEdit,
    /// T: thumbnail grid of the folder.
    ToggleGrid,
    /// I: the info panel on / off.
    ToggleInfo,
    /// Menu: change the EXIF dates of the file.
    ExifDate,
    /// Menu: edit the IPTC fields of the file.
    Iptc,
    /// Menu: turn the file upright by its EXIF orientation (on disk, lossless JPEG).
    AutoRotate,
    /// ⌘F: the file search window.
    Search,
    /// B: the batch window (convert / rename) for the whole folder.
    Batch,
    /// Editor, Enter: apply the crop or the straightening.
    Confirm,
    /// ⌘O: the Open dialog.
    OpenFile,
    /// C: the screenshot window.
    Screenshot,
    /// ⌘P: print.
    Print,
    /// Menu: save the icons of the shown EXE / DLL / ICL file.
    ExtractIcons,
    /// W: the slideshow window.
    Slideshow,
    /// ⇧W: start the slideshow at once with the last options.
    SlideshowNow,
    /// Space during a slideshow: pause / continue (instead of paging).
    SlideshowPause,
    /// Editor: an effect that applies at once (⌘G grayscale, ⇧U auto levels).
    Instant(InstantEffect),
    /// Editor: open an effect tool (⇧G colour corrections, ⇧S sharpen).
    EffectTool(EffectKind),
    /// The editor's guide grid on / off (G).
    ToggleGuideGrid,
}

/// Seconds for Shift + Left / Right and Shift + Up / Down.
const SEEK_SHORT: f64 = 5.0;
const SEEK_LONG: f64 = 30.0;
/// Volume step for Up / Down.
const VOLUME_STEP: f64 = 5.0;

/// Time of the last Esc press seen (egui's clock, seconds).
static LAST_ESC: std::sync::Mutex<f64> = std::sync::Mutex::new(f64::NEG_INFINITY);

/// Whether an Esc press counts. egui marks a press as a repeat while it thinks the key is
/// still down; macOS sometimes loses the key-up while the window leaves full screen, and
/// then the next real Esc would be ignored. So a "repeat" more than half a second after the
/// previous press is a new press (real key repeats come much faster).
pub fn esc_counts(repeat: bool, now: f64) -> bool {
    let Ok(mut last) = LAST_ESC.lock() else {
        return !repeat;
    };
    let gap = now - *last;
    *last = now;
    !repeat || gap > 0.5
}

/// Input state that lives across frames.
#[derive(Default)]
pub struct InputState {
    /// Space is held. Space alone pages forward on release; Space + left drag pans.
    space_held: bool,
    space_used_for_pan: bool,
    /// Horizontal trackpad swipe distance in the current gesture (for paging fitted images).
    swipe: f32,
    swipe_fired: bool,
    pub panning: bool,
    /// A slideshow is running: Space pauses it instead of paging (the app sets this).
    pub slideshow: bool,
}

impl InputState {
    /// Space is held (Space + left drag pans, also in the editor).
    pub fn space_held(&self) -> bool {
        self.space_held
    }
}

/// Swipe distance (points) that turns into next / previous.
const SWIPE_THRESHOLD: f32 = 80.0;
/// Zoom step for one wheel notch or one + / - key press.
const ZOOM_STEP: f32 = 1.25;

/// ⌘ / Ctrl shortcuts of the viewer.
fn command_shortcut(key: Key, modifiers: egui::Modifiers) -> Option<Action> {
    match key {
        Key::C if modifiers.shift => Some(Action::CopyPath),
        Key::R if !modifiers.shift => Some(Action::Reveal),
        Key::Z if !modifiers.shift => Some(Action::Undo),
        Key::Z => Some(Action::Redo),
        Key::S if modifiers.shift => Some(Action::SaveAs),
        Key::S => Some(Action::Save),
        Key::Backspace | Key::Delete => Some(Action::Trash),
        _ => None,
    }
}

/// The zoom factor of a scroll event with ⌘ (Ctrl elsewhere) held; None without it.
/// Lines are whole steps, pixels (smooth scrolling, trackpad) count 50 per step.
fn command_scroll_zoom(command: bool, unit: MouseWheelUnit, delta_y: f32) -> Option<f32> {
    if !command {
        return None;
    }
    let steps = match unit {
        MouseWheelUnit::Point => delta_y / 50.0,
        _ => delta_y,
    };
    Some(ZOOM_STEP.powf(steps))
}

/// Applies the input of this frame to `view` (if an image is shown) and returns app actions.
/// `wheel_pages`: the mouse wheel pages instead of zooming (setting).
/// `keyboard`: false while a window (e.g. settings) has the keyboard; Esc still works.
/// `video`: a video or audio file is shown (Space pauses, arrows with Shift seek).
/// `editing`: the editor is open (Enter confirms instead of full screen).
#[allow(clippy::too_many_arguments)]
pub fn handle(
    ctx: &egui::Context,
    response: &Response,
    view: &mut View,
    frame: Option<Frame>,
    state: &mut InputState,
    wheel_pages: bool,
    keyboard: bool,
    video: bool,
    editing: bool,
) -> Vec<Action> {
    let mut actions = Vec::new();
    let events = ctx.input(|i| i.events.clone());
    let anchor = ctx
        .input(|i| i.pointer.hover_pos())
        .filter(|p| response.rect.contains(*p))
        .unwrap_or(response.rect.center());
    let over_image = response.container_contains_pointer();

    for event in &events {
        match *event {
            Event::Key {
                key,
                pressed,
                repeat,
                modifiers,
                ..
            } => {
                if !keyboard && key != Key::Escape {
                    continue;
                }
                if modifiers.command && pressed && !repeat {
                    if editing && key == Key::G && !modifiers.shift {
                        actions.push(Action::Instant(InstantEffect::Grayscale));
                    } else if key == Key::P && !modifiers.shift {
                        actions.push(Action::Print);
                    } else if key == Key::O && !modifiers.shift && !editing {
                        actions.push(Action::OpenFile);
                    } else if key == Key::F && !modifiers.shift && !editing {
                        actions.push(Action::Search);
                    } else if let Some(action) = command_shortcut(key, modifiers) {
                        actions.push(action);
                    }
                    continue;
                }
                if modifiers.command || modifiers.alt {
                    continue; // other menu shortcuts are handled elsewhere
                }
                if key == Key::Space {
                    if pressed && !repeat {
                        state.space_held = true;
                        state.space_used_for_pan = false;
                    } else if !pressed {
                        if state.space_held && !state.space_used_for_pan {
                            actions.push(if state.slideshow {
                                Action::SlideshowPause
                            } else if video {
                                Action::TogglePause
                            } else {
                                Action::Next
                            });
                        }
                        state.space_held = false;
                    }
                    continue;
                }
                if !pressed {
                    continue;
                }
                if video {
                    let action = match key {
                        Key::ArrowRight if modifiers.shift => Some(Action::Seek(SEEK_SHORT)),
                        Key::ArrowLeft if modifiers.shift => Some(Action::Seek(-SEEK_SHORT)),
                        Key::ArrowUp if modifiers.shift => Some(Action::Seek(SEEK_LONG)),
                        Key::ArrowDown if modifiers.shift => Some(Action::Seek(-SEEK_LONG)),
                        Key::ArrowUp => Some(Action::Volume(VOLUME_STEP)),
                        Key::ArrowDown => Some(Action::Volume(-VOLUME_STEP)),
                        Key::M if !repeat => Some(Action::ToggleMute),
                        _ => None,
                    };
                    if let Some(action) = action {
                        actions.push(action);
                        continue;
                    }
                }
                match key {
                    Key::ArrowRight | Key::PageDown => actions.push(Action::Next),
                    Key::ArrowLeft | Key::PageUp | Key::Backspace => actions.push(Action::Prev),
                    Key::Home if !repeat => actions.push(Action::First),
                    Key::End if !repeat => actions.push(Action::Last),
                    Key::Enter if editing && !repeat => actions.push(Action::Confirm),
                    Key::Enter | Key::F if !repeat => actions.push(Action::ToggleFullscreen),
                    Key::U if editing && modifiers.shift && !repeat => {
                        actions.push(Action::Instant(InstantEffect::AutoLevels))
                    }
                    Key::G if editing && modifiers.shift && !repeat => {
                        actions.push(Action::EffectTool(EffectKind::Adjust))
                    }
                    Key::G if editing && !repeat => actions.push(Action::ToggleGuideGrid),
                    Key::S if editing && modifiers.shift && !repeat => {
                        actions.push(Action::EffectTool(EffectKind::Sharpen))
                    }
                    Key::E if !repeat && !video => actions.push(Action::ToggleEdit),
                    Key::W if !repeat && !editing => actions.push(if modifiers.shift {
                        Action::SlideshowNow
                    } else {
                        Action::Slideshow
                    }),
                    Key::C if !repeat && !editing => actions.push(Action::Screenshot),
                    Key::T if !repeat && !editing => actions.push(Action::ToggleGrid),
                    Key::I if !repeat && !editing => actions.push(Action::ToggleInfo),
                    Key::B if !repeat && !editing => actions.push(Action::Batch),
                    Key::Escape if esc_counts(repeat, ctx.input(|i| i.time)) => {
                        actions.push(Action::Escape)
                    }
                    Key::P if !repeat => actions.push(Action::TogglePause),
                    Key::Period => actions.push(Action::StepFrame(1)),
                    Key::Comma => actions.push(Action::StepFrame(-1)),
                    Key::Plus | Key::Equals => {
                        if let Some(f) = &frame {
                            view.zoom_at(ZOOM_STEP, response.rect.center(), f);
                        }
                    }
                    Key::Minus => {
                        if let Some(f) = &frame {
                            view.zoom_at(1.0 / ZOOM_STEP, response.rect.center(), f);
                        }
                    }
                    Key::Delete if !repeat => actions.push(Action::Trash),
                    Key::F2 if !repeat => actions.push(Action::Rename),
                    Key::F7 if !repeat => actions.push(Action::MoveToFolder),
                    Key::F8 if !repeat => actions.push(Action::CopyToFolder),
                    Key::R if !repeat => actions.push(Action::Turn(Orientation::Rotate90)),
                    Key::L if !repeat => actions.push(Action::Turn(Orientation::Rotate270)),
                    Key::H if !repeat => actions.push(Action::Turn(Orientation::FlipH)),
                    Key::V if !repeat => actions.push(Action::Turn(Orientation::FlipV)),
                    Key::Num0 | Key::Slash if !repeat => {
                        if let Some(f) = &frame {
                            view.toggle_fit_one_to_one(anchor, f);
                        }
                    }
                    _ => {}
                }
            }
            Event::Copy if keyboard => actions.push(Action::CopyImage),
            Event::Zoom(_) | Event::MouseWheel { .. } if !over_image => {}
            Event::Zoom(factor) => {
                if let Some(f) = &frame {
                    view.zoom_at(factor, anchor, f);
                }
            }
            Event::MouseWheel {
                unit,
                delta,
                phase,
                source,
                modifiers,
            } => {
                if let Some(factor) = command_scroll_zoom(modifiers.command, unit, delta.y) {
                    if let Some(f) = &frame {
                        view.zoom_at(factor, anchor, f);
                    }
                    continue;
                }
                let is_wheel = match source {
                    MouseWheelSource::Wheel => true,
                    MouseWheelSource::Trackpad | MouseWheelSource::Momentum => false,
                    _ => unit != MouseWheelUnit::Point,
                };
                if is_wheel {
                    let steps = if unit == MouseWheelUnit::Point {
                        delta.y / 50.0
                    } else {
                        delta.y
                    };
                    if wheel_pages {
                        if steps < 0.0 {
                            actions.push(Action::Next);
                        } else if steps > 0.0 {
                            actions.push(Action::Prev);
                        }
                    } else if let Some(f) = &frame {
                        view.zoom_at(ZOOM_STEP.powf(steps), anchor, f);
                    }
                    continue;
                }
                // Trackpad: pan a zoomed image; swipe sideways to page a fitted one.
                let can_pan = frame.as_ref().is_some_and(|f| view.can_pan(f));
                if can_pan {
                    if let Some(f) = &frame {
                        view.pan(delta, f);
                    }
                } else if source != MouseWheelSource::Momentum {
                    if phase == TouchPhase::Start {
                        state.swipe = 0.0;
                        state.swipe_fired = false;
                    }
                    state.swipe += delta.x;
                    if !state.swipe_fired && state.swipe.abs() > SWIPE_THRESHOLD {
                        // Fingers moving left (content moves left) = next image, like Photos.
                        actions.push(if state.swipe < 0.0 {
                            Action::Next
                        } else {
                            Action::Prev
                        });
                        state.swipe_fired = true;
                    }
                    if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                        state.swipe = 0.0;
                        state.swipe_fired = false;
                    }
                }
            }
            _ => {}
        }
    }

    // Drag to pan: right or middle button, or Space + left button.
    let pan_drag = response.dragged_by(PointerButton::Secondary)
        || response.dragged_by(PointerButton::Middle)
        || (state.space_held && response.dragged_by(PointerButton::Primary));
    state.panning = false;
    if pan_drag && let Some(f) = &frame {
        if state.space_held {
            state.space_used_for_pan = true;
        }
        view.pan(response.drag_delta(), f);
        state.panning = true;
    }

    if let Some(f) = &frame
        && response.hovered()
        && view.can_pan(f)
    {
        ctx.set_cursor_icon(if state.panning {
            egui::CursorIcon::Grabbing
        } else {
            egui::CursorIcon::Grab
        });
    }
    actions
}

#[cfg(test)]
mod command_scroll_tests {
    use super::*;

    #[test]
    fn command_scroll_always_zooms() {
        assert_eq!(command_scroll_zoom(false, MouseWheelUnit::Line, 1.0), None);
        assert_eq!(
            command_scroll_zoom(false, MouseWheelUnit::Point, 30.0),
            None
        );
        let notch = command_scroll_zoom(true, MouseWheelUnit::Line, 1.0).unwrap();
        assert!((notch - ZOOM_STEP).abs() < 1e-6);
        // Smooth scrolling: 50 points are one step, small deltas are small zooms.
        let full = command_scroll_zoom(true, MouseWheelUnit::Point, 50.0).unwrap();
        assert!((full - ZOOM_STEP).abs() < 1e-6);
        let small = command_scroll_zoom(true, MouseWheelUnit::Point, 5.0).unwrap();
        assert!(small > 1.0 && small < 1.03);
        assert!(command_scroll_zoom(true, MouseWheelUnit::Point, -50.0).unwrap() < 1.0);
    }
}

#[cfg(test)]
mod esc_tests {
    use super::esc_counts;

    #[test]
    fn esc_after_a_lost_key_up_still_counts() {
        // A first press, then quick key repeats while held: only the first counts.
        assert!(esc_counts(false, 1000.0));
        assert!(!esc_counts(true, 1000.5));
        assert!(!esc_counts(true, 1000.55));
        // The key-up was lost: egui calls the next real press a repeat, seconds later.
        assert!(esc_counts(true, 1003.0));
    }
}

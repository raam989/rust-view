//! Mouse, trackpad and keyboard handling of the viewer.

use eframe::egui::{
    self, Event, Key, MouseWheelSource, MouseWheelUnit, PointerButton, Response, TouchPhase,
};

use super::view::{Frame, View};
use crate::decode::Orientation;
use crate::editor::effects::{EffectKind, InstantEffect};
use crate::marks::Mark;
use crate::settings::{Show, SortBy};

/// Something the app must do in response to input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    /// Show all pictures, or only the ones with a certain mark.
    Filter(crate::folder::Filter),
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
    /// Animation: the next faster (+1) or slower (-1) speed.
    Speed(i32),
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
    /// Menu: save the visible frame of an animation as PNG.
    SaveFrame,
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
    /// Z: keep the zoom while paging, on / off.
    ToggleKeepZoom,
    /// D: two pictures side by side, on / off.
    ToggleCompare,
    /// Tab: the other side of the comparison becomes the active one.
    CompareSwitch,
    /// The chain button: the two sides move together or not.
    CompareLink,
    /// Menu: keep the window above the others, on / off.
    ToggleAlwaysOnTop,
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
    /// Menu: the "Open folder" dialog.
    OpenFolder,
    /// ⌘V: open the picture (or file) on the clipboard.
    PasteClipboard,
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
    /// K / X: favourite / rejected, on or off.
    Mark(Mark),
    /// Editor: an effect that applies at once (⌘G grayscale, ⇧U auto levels).
    Instant(InstantEffect),
    /// Editor: open an effect tool (⇧G colour corrections, ⇧S sharpen).
    EffectTool(EffectKind),
    /// The editor's guide grid on / off (G).
    ToggleGuideGrid,
    /// Menu: move the pictures marked for the Trash there.
    TrashRejected,
}

/// Seconds for Shift + Left / Right and Shift + Up / Down.
const SEEK_SHORT: f64 = 5.0;
const SEEK_LONG: f64 = 30.0;
/// Volume step for Up / Down.
const VOLUME_STEP: f64 = 5.0;

thread_local! {
    /// Time of the last press seen of each key asked about (egui's clock, seconds).
    /// Only the UI thread asks; per thread also keeps parallel tests apart.
    static LAST_PRESS: std::cell::RefCell<Vec<(Key, f64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether a press of a key that changes full screen (Esc, F, Enter) counts. egui marks a
/// press as a repeat while it thinks the key is still down; macOS sometimes loses the key-up
/// while the window enters or leaves full screen, and then the next real press would be
/// ignored. So a "repeat" that comes later than a held key's first repeat could is a new press.
pub fn press_counts(key: Key, repeat: bool, now: f64) -> bool {
    let limit = (crate::platform::key_repeat_delay() + 0.1).max(0.5);
    let gap =
        LAST_PRESS.with_borrow_mut(
            |presses| match presses.iter_mut().find(|(k, _)| *k == key) {
                Some((_, last)) => now - std::mem::replace(last, now),
                None => {
                    presses.push((key, now));
                    f64::INFINITY
                }
            },
        );
    !repeat || gap > limit
}

/// Whether a paste event at `now` is a new ⌘V. The event has no repeat flag, so every one is
/// taken for a possible repeat: it counts only if it did not follow the one before closely.
pub fn paste_counts(now: f64) -> bool {
    press_counts(Key::V, true, now)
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

/// K marks a favourite, X a file for the Trash.
pub(crate) fn mark_of_key(key: Key) -> Mark {
    if key == Key::K {
        Mark::Favourite
    } else {
        Mark::Rejected
    }
}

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
    handle_sides(
        ctx,
        response,
        view,
        frame,
        None,
        state,
        wheel_pages,
        keyboard,
        video,
        editing,
    )
}

/// The other side of a comparison, while the pointer is on it.
pub type Pointed<'a> = Option<(&'a mut View, Option<Frame>)>;

/// Where the mouse and the trackpad act: the pointed side, else the main view.
fn target<'a>(
    view: &'a mut View,
    frame: Option<Frame>,
    pointed: &'a mut Pointed<'_>,
) -> (&'a mut View, Option<Frame>) {
    match pointed {
        Some((view, frame)) => (view, *frame),
        None => (view, frame),
    }
}

/// `handle` with two views: keys act on `view`, the pointer on `pointed` if given.
#[allow(clippy::too_many_arguments)]
pub fn handle_sides(
    ctx: &egui::Context,
    response: &Response,
    view: &mut View,
    frame: Option<Frame>,
    mut pointed: Pointed<'_>,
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
                    Key::ArrowUp | Key::ArrowDown
                        if !video && !editing && !state.slideshow && !modifiers.shift =>
                    {
                        actions.push(Action::Speed(if key == Key::ArrowUp { 1 } else { -1 }))
                    }
                    Key::ArrowRight | Key::PageDown => actions.push(Action::Next),
                    Key::ArrowLeft | Key::PageUp | Key::Backspace => actions.push(Action::Prev),
                    Key::Home if !repeat => actions.push(Action::First),
                    Key::End if !repeat => actions.push(Action::Last),
                    Key::Enter if editing && !repeat => actions.push(Action::Confirm),
                    Key::Enter | Key::F if press_counts(key, repeat, ctx.input(|i| i.time)) => {
                        actions.push(Action::ToggleFullscreen)
                    }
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
                    Key::K | Key::X
                        if !editing
                            && !state.slideshow
                            && modifiers.is_none()
                            && press_counts(key, repeat, ctx.input(|i| i.time)) =>
                    {
                        actions.push(Action::Mark(mark_of_key(key)))
                    }
                    Key::Z
                        if !editing
                            && !state.slideshow
                            && modifiers.is_none()
                            && press_counts(key, repeat, ctx.input(|i| i.time)) =>
                    {
                        actions.push(Action::ToggleKeepZoom)
                    }
                    Key::D
                        if !editing
                            && !state.slideshow
                            && modifiers.is_none()
                            && press_counts(key, repeat, ctx.input(|i| i.time)) =>
                    {
                        actions.push(Action::ToggleCompare)
                    }
                    Key::Tab if !repeat && !editing && !state.slideshow && modifiers.is_none() => {
                        actions.push(Action::CompareSwitch)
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
                    Key::Escape if press_counts(key, repeat, ctx.input(|i| i.time)) => {
                        actions.push(Action::Escape)
                    }
                    Key::P if !repeat => actions.push(Action::TogglePause),
                    Key::Period => actions.push(Action::StepFrame(1)),
                    Key::Comma => actions.push(Action::StepFrame(-1)),
                    Key::Plus | Key::Equals => {
                        if let Some(f) = &frame {
                            view.zoom_at(ZOOM_STEP, f.area.center(), f);
                        }
                    }
                    Key::Minus => {
                        if let Some(f) = &frame {
                            view.zoom_at(1.0 / ZOOM_STEP, f.area.center(), f);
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
                            let at = Some(anchor).filter(|p| f.area.contains(*p));
                            view.toggle_fit_one_to_one(at.unwrap_or(f.area.center()), f);
                        }
                    }
                    _ => {}
                }
            }
            Event::Copy if keyboard => actions.push(Action::CopyImage),
            Event::Paste(_) | Event::PasteImage(_)
                if keyboard && paste_counts(ctx.input(|i| i.time)) =>
            {
                actions.push(Action::PasteClipboard);
            }
            Event::Zoom(_) | Event::MouseWheel { .. } if !over_image => {}
            Event::Zoom(factor) => {
                let (view, frame) = target(view, frame, &mut pointed);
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
                let (view, frame) = target(view, frame, &mut pointed);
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
    let (view, frame) = target(view, frame, &mut pointed);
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
mod press_tests {
    use super::*;

    #[test]
    fn press_after_a_lost_key_up_still_counts() {
        // egui itself decides what a repeat is: feed it presses without any key-up.
        let ctx = egui::Context::default();
        let press = |key: Key, time: f64| {
            let input = egui::RawInput {
                time: Some(time),
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let mut counted = None;
            let mut output = ctx.run_ui(input, |ui| {
                let repeat = ui.input(|i| match i.events[0] {
                    Event::Key { repeat, .. } => repeat,
                    _ => unreachable!(),
                });
                counted = Some((repeat, press_counts(key, repeat, time)));
            });
            output.textures_delta.clear();
            counted.unwrap()
        };
        assert_eq!(press(Key::F13, 1000.0), (false, true));
        // Held: quick repeats do not count.
        assert_eq!(press(Key::F13, 1000.3), (true, false));
        assert_eq!(press(Key::F13, 1000.35), (true, false));
        // Another key has its own clock.
        assert_eq!(press(Key::F14, 1009.9), (false, true));
        // The key-up was lost: the next real press looks like a repeat, but counts.
        assert_eq!(press(Key::F13, 1010.0), (true, true));
    }
}

#[cfg(test)]
mod arrow_tests {
    use super::*;

    #[test]
    fn up_and_down_change_the_speed_only_in_the_viewer() {
        let ctx = egui::Context::default();
        let press = |key: Key, video: bool, editing: bool, slideshow: bool| {
            let input = egui::RawInput {
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let mut state = InputState {
                slideshow,
                ..Default::default()
            };
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(input, |ui| {
                let response = ui.interact(
                    ui.max_rect(),
                    ui.scope_id().with("image"),
                    egui::Sense::click(),
                );
                actions = handle(
                    ui.ctx(),
                    &response,
                    &mut View::default(),
                    None,
                    &mut state,
                    false,
                    true,
                    video,
                    editing,
                );
            });
            output.textures_delta.clear();
            actions
        };
        assert_eq!(press(Key::ArrowUp, false, false, false), [Action::Speed(1)]);
        assert_eq!(
            press(Key::ArrowDown, false, false, false),
            [Action::Speed(-1)]
        );
        // A video keeps the volume on these keys.
        assert_eq!(
            press(Key::ArrowUp, true, false, false),
            [Action::Volume(VOLUME_STEP)]
        );
        assert_eq!(press(Key::ArrowUp, false, true, false), []);
        assert_eq!(press(Key::ArrowUp, false, false, true), []);
    }
}

#[cfg(test)]
pub(crate) mod paste_tests {
    use super::*;

    /// Both events egui may give for one ⌘V (and both at once).
    pub(crate) fn paste_events() -> [Vec<Event>; 3] {
        let text = || Event::Paste("some text".to_owned());
        let image = || {
            let pixel = egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
            Event::PasteImage(std::sync::Arc::new(pixel))
        };
        [vec![text()], vec![image()], vec![text(), image()]]
    }

    #[test]
    fn paste_gives_one_action_and_only_with_the_keyboard() {
        let ctx = egui::Context::default();
        let run = |time: f64, events: Vec<Event>, keyboard: bool, editing: bool| {
            let input = egui::RawInput {
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(input, |ui| {
                let response = ui.interact(
                    ui.max_rect(),
                    ui.scope_id().with("image"),
                    egui::Sense::click(),
                );
                actions = handle(
                    ui.ctx(),
                    &response,
                    &mut View::default(),
                    None,
                    &mut InputState::default(),
                    false,
                    keyboard,
                    false,
                    editing,
                );
            });
            output.textures_delta.clear();
            actions
        };
        let mut time = 0.0;
        for events in paste_events() {
            for editing in [false, true] {
                time += 10.0;
                assert_eq!(
                    run(time, events.clone(), true, editing),
                    [Action::PasteClipboard]
                );
                assert_eq!(run(time + 5.0, events.clone(), false, editing), []);
            }
        }
        // Held: the first repeat comes after the repeat delay, the rest quickly.
        let held = |time: f64| run(time, paste_events()[0].clone(), true, false);
        let delay = crate::platform::key_repeat_delay().max(0.25);
        assert_eq!(held(100.0), [Action::PasteClipboard]);
        assert_eq!(held(100.0 + delay), []);
        assert_eq!(held(100.0 + delay + 0.03), []);
        assert_eq!(held(100.0 + delay + 0.06), []);
        // Let go and pressed again later.
        assert_eq!(held(110.0), [Action::PasteClipboard]);
    }
}

#[cfg(test)]
mod mark_key_tests {
    use super::*;

    fn event(key: Key, repeat: bool, modifiers: egui::Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers,
        }
    }

    /// The actions of one frame with `events` at `time`.
    fn frame(
        ctx: &egui::Context,
        time: f64,
        events: Vec<Event>,
        [keyboard, video, editing, slideshow]: [bool; 4],
    ) -> Vec<Action> {
        let input = egui::RawInput {
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut state = InputState {
            slideshow,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(input, |ui| {
            let response = ui.interact(ui.max_rect(), ui.scope_id(), egui::Sense::click());
            actions = handle(
                ui.ctx(),
                &response,
                &mut View::default(),
                None,
                &mut state,
                false,
                keyboard,
                video,
                editing,
            );
        });
        output.textures_delta.clear();
        actions
    }

    #[test]
    fn z_keeps_the_zoom_in_the_viewer_and_command_z_stays_undo() {
        let viewer = [true, false, false, false];
        // A new context each time: egui takes a key that was never released for held.
        let press = |modifiers, on| {
            let events = vec![event(Key::Z, false, modifiers)];
            frame(&egui::Context::default(), 1.0, events, on)
        };
        let none = egui::Modifiers::NONE;
        assert_eq!(press(none, viewer), [Action::ToggleKeepZoom]);
        for off in [
            [false, false, false, false],
            [true, false, true, false],
            [true, false, false, true],
        ] {
            assert!(press(none, off).is_empty());
        }
        for modifiers in [egui::Modifiers::SHIFT, egui::Modifiers::ALT] {
            assert!(press(modifiers, viewer).is_empty());
        }
        let command = egui::Modifiers::COMMAND;
        assert_eq!(press(command, viewer), [Action::Undo]);
        let redo = command | egui::Modifiers::SHIFT;
        assert_eq!(press(redo, viewer), [Action::Redo]);
        // Held: the repeat does not toggle back.
        let ctx = egui::Context::default();
        let held = || vec![event(Key::Z, false, none)];
        assert_eq!(frame(&ctx, 1.0, held(), viewer), [Action::ToggleKeepZoom]);
        assert!(frame(&ctx, 1.1, held(), viewer).is_empty());
    }

    #[test]
    fn d_and_tab_work_in_the_viewer_only() {
        let viewer = [true, false, false, false];
        for (key, action) in [
            (Key::D, Action::ToggleCompare),
            (Key::Tab, Action::CompareSwitch),
        ] {
            let press = |modifiers, on, time| {
                let events = vec![event(key, false, modifiers)];
                frame(&egui::Context::default(), time, events, on)
            };
            let none = egui::Modifiers::NONE;
            assert_eq!(press(none, viewer, 100.0), [action]);
            for (i, off) in [
                [false, false, false, false],
                [true, false, true, false],
                [true, false, false, true],
            ]
            .into_iter()
            .enumerate()
            {
                assert!(press(none, off, 200.0 + i as f64 * 10.0).is_empty());
            }
            assert!(press(egui::Modifiers::SHIFT, viewer, 300.0).is_empty());
        }
    }

    #[test]
    fn k_and_x_mark_in_the_viewer_only() {
        let ctx = egui::Context::default();
        let none = egui::Modifiers::NONE;
        let viewer = [true, false, false, false];
        let press = |key| vec![event(key, false, none)];
        assert_eq!(
            frame(&ctx, 1.0, press(Key::K), viewer),
            [Action::Mark(Mark::Favourite)]
        );
        assert_eq!(
            frame(&ctx, 2.0, press(Key::X), [true, true, false, false]),
            [Action::Mark(Mark::Rejected)]
        );
        // A settings window or a text field has the keyboard, the editor, a slideshow.
        for (time, off) in [
            (10.0, [false, false, false, false]),
            (20.0, [true, false, true, false]),
            (30.0, [true, false, false, true]),
        ] {
            assert!(frame(&ctx, time, press(Key::K), off).is_empty());
        }
        for modifiers in [egui::Modifiers::SHIFT, egui::Modifiers::ALT] {
            let events = vec![event(Key::X, false, modifiers)];
            assert!(frame(&ctx, 40.0, events, viewer).is_empty());
        }
    }

    #[test]
    fn a_held_mark_key_counts_once() {
        let ctx = egui::Context::default();
        let viewer = [true, false, false, false];
        let press = || vec![event(Key::X, false, egui::Modifiers::NONE)];
        assert_eq!(frame(&ctx, 100.0, press(), viewer).len(), 1);
        // egui sees the same key still down: repeats.
        assert!(frame(&ctx, 100.3, press(), viewer).is_empty());
        assert!(frame(&ctx, 100.35, press(), viewer).is_empty());
    }
}

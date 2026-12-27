//! Keys of the grid.

use eframe::egui::{self, Event, Key};

use super::layout::Move;
use crate::decode::Orientation;
use crate::marks::Mark;

/// What the user asks to do with the selected files (or the focused one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridAction {
    Trash,
    CopyTo,
    MoveTo,
    /// Turns the files on disk (not only the view).
    Turn(Orientation),
    Reveal,
    /// ⌘⇧C: the paths as text.
    CopyPaths,
    /// ⌘C: the image for one file, else the paths.
    Copy,
    /// The "Change EXIF date" window.
    ExifDate,
    /// The "Edit IPTC" window.
    Iptc,
    /// B: the batch window (convert / rename).
    Batch,
    /// ⌘F: the file search window.
    Search,
    /// ⌘O: the Open dialog.
    OpenFile,
    OpenFolder,
    /// C: the screenshot window.
    Screenshot,
    /// ⌘P: print the focused picture.
    Print,
    /// W / ⇧W: a slideshow of the selection (or the whole folder).
    Slideshow,
    SlideshowNow,
    /// Turns JPEGs upright by their EXIF orientation (on disk, lossless).
    AutoRotate,
    /// Keep the window above the others, on / off.
    AlwaysOnTop,
    /// ⌘V: open the picture (or file) on the clipboard.
    PasteClipboard,
    /// Show all pictures, or only the ones with a certain mark.
    Filter(crate::folder::Filter),
    /// K / X: favourite / rejected, on or off.
    Mark(Mark),
    /// D: two pictures side by side.
    Compare,
    /// Menu: move the pictures marked for the Trash there.
    TrashRejected,
}

/// Something the grid must do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Move(Move),
    /// ⇧ + arrow: move the focus and extend the selection.
    Extend(Move),
    /// ⌘A.
    SelectAll,
    Act(GridAction),
    /// Enter: open the focused file in the viewer.
    Open,
    /// T: back to the viewer (on the focused file).
    Close,
    /// I: the info panel on / off.
    ToggleInfo,
    /// Esc: clears a multi-selection first, else like `Close`.
    Escape,
    /// Tile size change: ⌘+ / ⌘- (a step count) or a pinch (a factor).
    Size(SizeChange),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SizeChange {
    Steps(i32),
    Factor(f32),
}

/// Reads this frame's key and gesture events. `keyboard`: false while a window has the
/// keyboard (Esc still works).
pub fn read(ctx: &egui::Context, keyboard: bool) -> Vec<Command> {
    let mut out = Vec::new();
    ctx.input(|i| {
        for event in &i.events {
            match *event {
                Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } => {
                    if key == Key::Escape {
                        if crate::viewer::input::press_counts(key, repeat, i.time) {
                            out.push(Command::Escape);
                        }
                        continue;
                    }
                    if !keyboard {
                        continue;
                    }
                    if modifiers.command {
                        match key {
                            Key::Plus | Key::Equals => {
                                out.push(Command::Size(SizeChange::Steps(1)));
                            }
                            Key::Minus => out.push(Command::Size(SizeChange::Steps(-1))),
                            Key::A if !repeat => out.push(Command::SelectAll),
                            Key::P if !modifiers.shift && !repeat => {
                                out.push(Command::Act(GridAction::Print))
                            }
                            Key::O if !modifiers.shift && !repeat => {
                                out.push(Command::Act(GridAction::OpenFile))
                            }
                            Key::F if !modifiers.shift && !repeat => {
                                out.push(Command::Act(GridAction::Search))
                            }
                            Key::Backspace | Key::Delete if !repeat => {
                                out.push(Command::Act(GridAction::Trash))
                            }
                            Key::C if modifiers.shift && !repeat => {
                                out.push(Command::Act(GridAction::CopyPaths))
                            }
                            Key::R if !modifiers.shift && !repeat => {
                                out.push(Command::Act(GridAction::Reveal))
                            }
                            _ => {}
                        }
                        continue;
                    }
                    if modifiers.alt {
                        continue;
                    }
                    let mv = match key {
                        Key::ArrowLeft => Some(Move::Left),
                        Key::ArrowRight => Some(Move::Right),
                        Key::ArrowUp => Some(Move::Up),
                        Key::ArrowDown => Some(Move::Down),
                        Key::Home => Some(Move::Home),
                        Key::End => Some(Move::End),
                        Key::PageUp => Some(Move::PageUp),
                        Key::PageDown => Some(Move::PageDown),
                        _ => None,
                    };
                    if let Some(mv) = mv {
                        out.push(if modifiers.shift {
                            Command::Extend(mv)
                        } else {
                            Command::Move(mv)
                        });
                    } else if key == Key::D {
                        if modifiers.is_none()
                            && crate::viewer::input::press_counts(key, repeat, i.time)
                        {
                            out.push(Command::Act(GridAction::Compare));
                        }
                    } else if matches!(key, Key::K | Key::X) {
                        if modifiers.is_none()
                            && crate::viewer::input::press_counts(key, repeat, i.time)
                        {
                            let mark = crate::viewer::input::mark_of_key(key);
                            out.push(Command::Act(GridAction::Mark(mark)));
                        }
                    } else if !repeat {
                        let act = match key {
                            Key::Enter => Some(Command::Open),
                            Key::T => Some(Command::Close),
                            Key::I => Some(Command::ToggleInfo),
                            Key::B => Some(Command::Act(GridAction::Batch)),
                            Key::C => Some(Command::Act(GridAction::Screenshot)),
                            Key::W => Some(Command::Act(if modifiers.shift {
                                GridAction::SlideshowNow
                            } else {
                                GridAction::Slideshow
                            })),
                            Key::Delete => Some(Command::Act(GridAction::Trash)),
                            Key::F7 => Some(Command::Act(GridAction::MoveTo)),
                            Key::F8 => Some(Command::Act(GridAction::CopyTo)),
                            Key::R => Some(Command::Act(GridAction::Turn(Orientation::Rotate90))),
                            Key::L => Some(Command::Act(GridAction::Turn(Orientation::Rotate270))),
                            Key::H => Some(Command::Act(GridAction::Turn(Orientation::FlipH))),
                            Key::V => Some(Command::Act(GridAction::Turn(Orientation::FlipV))),
                            _ => None,
                        };
                        out.extend(act);
                    }
                }
                Event::Copy if keyboard => out.push(Command::Act(GridAction::Copy)),
                Event::Paste(_) | Event::PasteImage(_)
                    if keyboard && crate::viewer::input::paste_counts(i.time) =>
                {
                    out.push(Command::Act(GridAction::PasteClipboard));
                }
                Event::Zoom(f) if keyboard && (f - 1.0).abs() > 0.001 => {
                    out.push(Command::Size(SizeChange::Factor(f)));
                }
                _ => {}
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::input::paste_tests::paste_events;

    #[test]
    fn k_and_x_mark_once_per_press_and_only_with_the_keyboard() {
        let ctx = egui::Context::default();
        let run = |time: f64, key: Key, modifiers: egui::Modifiers, keyboard: bool| {
            let input = egui::RawInput {
                time: Some(time),
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let mut out = Vec::new();
            let mut output = ctx.run_ui(input, |ui| out = read(ui.ctx(), keyboard));
            output.textures_delta.clear();
            out
        };
        let none = egui::Modifiers::NONE;
        let act = |mark| [Command::Act(GridAction::Mark(mark))];
        assert_eq!(run(1.0, Key::K, none, true), act(Mark::Favourite));
        // Held: egui reports a repeat.
        assert!(run(1.3, Key::K, none, true).is_empty());
        assert_eq!(run(2.0, Key::X, none, true), act(Mark::Rejected));
        assert!(run(10.0, Key::K, none, false).is_empty());
        assert!(run(20.0, Key::K, egui::Modifiers::SHIFT, true).is_empty());
    }

    #[test]
    fn d_compares_once_per_press_and_without_modifiers() {
        let ctx = egui::Context::default();
        let run = |time: f64, modifiers: egui::Modifiers, keyboard: bool| {
            let input = egui::RawInput {
                time: Some(time),
                events: vec![Event::Key {
                    key: Key::D,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let mut out = Vec::new();
            let mut output = ctx.run_ui(input, |ui| out = read(ui.ctx(), keyboard));
            output.textures_delta.clear();
            out
        };
        let none = egui::Modifiers::NONE;
        assert_eq!(run(1.0, none, true), [Command::Act(GridAction::Compare)]);
        // Held: egui reports a repeat.
        assert!(run(1.3, none, true).is_empty());
        assert!(run(10.0, none, false).is_empty());
        assert!(run(20.0, egui::Modifiers::SHIFT, true).is_empty());
    }

    #[test]
    fn paste_gives_one_command_and_only_with_the_keyboard() {
        let ctx = egui::Context::default();
        let run = |time: f64, events: Vec<Event>, keyboard: bool| {
            let input = egui::RawInput {
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut commands = Vec::new();
            let mut output = ctx.run_ui(input, |ui| commands = read(ui.ctx(), keyboard));
            output.textures_delta.clear();
            commands
        };
        let paste = Command::Act(GridAction::PasteClipboard);
        let mut time = 0.0;
        for events in paste_events() {
            time += 10.0;
            assert_eq!(
                run(time, events.clone(), true),
                std::slice::from_ref(&paste)
            );
            // A quick repeat of a held ⌘V.
            assert_eq!(run(time + 0.3, events.clone(), true), []);
            assert_eq!(run(time + 5.0, events, false), []);
        }
    }
}

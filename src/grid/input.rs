//! Keys of the grid.

use eframe::egui::{self, Event, Key};

use super::layout::Move;
use crate::decode::Orientation;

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
    /// C: the screenshot window.
    Screenshot,
    /// ⌘P: print the focused picture.
    Print,
    /// W / ⇧W: a slideshow of the selection (or the whole folder).
    Slideshow,
    SlideshowNow,
    /// Turns JPEGs upright by their EXIF orientation (on disk, lossless).
    AutoRotate,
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
                        if crate::viewer::input::esc_counts(repeat, i.time) {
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
                Event::Zoom(f) if keyboard && (f - 1.0).abs() > 0.001 => {
                    out.push(Command::Size(SizeChange::Factor(f)));
                }
                _ => {}
            }
        }
    });
    out
}

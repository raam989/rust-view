//! The recent and favourite places as they are listed: on the start screen, in the context
//! menus and in the Mac File menu. Pure: nothing here touches the disk or draws.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::i18n::t;
use crate::recent::Recent;
use crate::viewer::info_bar::elide_middle;

/// Characters of a name, and of a parent path, shown in a menu.
const MENU_NAME: usize = 36;
const MENU_PARENT: usize = 34;

/// One listed file or folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    /// The folder it is in, in full.
    pub parent: String,
    /// Known not to be there (not answered yet counts as there).
    pub missing: bool,
}

/// Everything a list on screen shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lists {
    pub favourites: Vec<Entry>,
    pub folders: Vec<Entry>,
    pub files: Vec<Entry>,
    /// The setting "remember recent files".
    pub recent_on: bool,
    /// Whether the folder on screen is a favourite (None: there is no folder).
    pub favourite_here: Option<bool>,
}

/// What was chosen from a list, a menu or the start screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// The "Open" dialog.
    OpenDialog,
    /// The "Open folder" dialog.
    FolderDialog,
    Open(PathBuf),
    ClearRecent,
    /// Adds the folder on screen to the favourites, or takes it off.
    ToggleFavourite,
    RemoveFavourite(PathBuf),
}

fn entry(path: &Path, missing: &dyn Fn(&Path) -> bool) -> Entry {
    Entry {
        name: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
        parent: path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        missing: missing(path),
        path: path.to_path_buf(),
    }
}

/// The lists, each in its own order: favourites as added, recent ones newest first. With
/// the setting off there are no recent ones.
pub fn lists(
    recent: &Recent,
    recent_on: bool,
    favourites: &[PathBuf],
    current: Option<&Path>,
    missing: &dyn Fn(&Path) -> bool,
) -> Lists {
    let entries = |paths: &[PathBuf]| paths.iter().map(|p| entry(p, missing)).collect::<Vec<_>>();
    let recent_of = |paths: &[PathBuf]| {
        if recent_on {
            entries(paths)
        } else {
            Vec::new()
        }
    };
    Lists {
        favourites: entries(favourites),
        folders: recent_of(&recent.folders),
        files: recent_of(&recent.files),
        recent_on,
        favourite_here: current.map(|d| favourites.iter().any(|f| f == d)),
    }
}

impl Lists {
    /// Every listed path (what reachability is asked about).
    pub fn paths(&self) -> Vec<PathBuf> {
        [&self.favourites, &self.folders, &self.files]
            .into_iter()
            .flatten()
            .map(|e| e.path.clone())
            .collect()
    }
}

/// The parent paths as shown, shortened in the middle by `elide`. Entries with the same
/// name must not look alike: if shortening hides where they differ, they are shown from
/// the first folder that differs.
pub fn parents(entries: &[Entry], elide: &dyn Fn(&str) -> String) -> Vec<String> {
    let mut shown: Vec<String> = entries.iter().map(|e| elide(&e.parent)).collect();
    let mut twins: HashMap<(&str, String), Vec<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        twins
            .entry((e.name.as_str(), shown[i].clone()))
            .or_default()
            .push(i);
    }
    for group in twins.into_values().filter(|g| g.len() > 1) {
        let parts: Vec<Vec<_>> = group
            .iter()
            .map(|&i| Path::new(&entries[i].parent).components().collect())
            .collect();
        let same = (0..)
            .take_while(|&n| {
                parts[0]
                    .get(n)
                    .is_some_and(|c| parts.iter().all(|p| p.get(n) == Some(c)))
            })
            .count();
        for (&i, parts) in group.iter().zip(&parts) {
            let tail: PathBuf = parts.iter().skip(same).collect();
            if !tail.as_os_str().is_empty() {
                shown[i] = format!("…/{}", elide(&tail.to_string_lossy()));
            }
        }
    }
    shown
}

fn elide_chars(text: &str, max: usize) -> String {
    elide_middle(text, max as f32, |s| s.chars().count() as f32)
}

/// The translated texts of the menus.
#[derive(Debug, Clone, PartialEq)]
pub struct Texts {
    pub open: String,
    pub open_folder: String,
    pub recent: String,
    pub favourites: String,
    pub favourite_here: String,
    pub clear: String,
    pub unavailable: String,
}

pub fn texts() -> Texts {
    Texts {
        open: t("open_file.menu"),
        open_folder: t("open_folder.menu"),
        recent: t("places.recent"),
        favourites: t("places.favourites"),
        favourite_here: t("places.favourite_here"),
        clear: t("places.clear"),
        unavailable: t("places.unavailable"),
    }
}

/// A line of a menu; egui and AppKit only turn these into their own items.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuItem {
    Item(Line),
    Separator,
    Submenu { title: String, items: Vec<MenuItem> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub title: String,
    /// Grey text after the title: the parent folder, and "not available".
    pub detail: String,
    /// The full path, for the tooltip.
    pub tip: String,
    pub command: Command,
    pub enabled: bool,
    /// Some: a line with a check mark.
    pub checked: Option<bool>,
}

fn line(title: &str, command: Command, enabled: bool) -> MenuItem {
    MenuItem::Item(Line {
        title: title.to_owned(),
        detail: String::new(),
        tip: String::new(),
        command,
        enabled,
        checked: None,
    })
}

fn entry_lines(entries: &[Entry], texts: &Texts) -> Vec<MenuItem> {
    let shown = parents(entries, &|p| elide_chars(p, MENU_PARENT));
    entries
        .iter()
        .zip(shown)
        .map(|(e, parent)| {
            MenuItem::Item(Line {
                title: elide_chars(&e.name, MENU_NAME),
                detail: if e.missing {
                    format!("{parent} · {}", texts.unavailable)
                } else {
                    parent
                },
                tip: e.path.to_string_lossy().into_owned(),
                command: Command::Open(e.path.clone()),
                enabled: !e.missing,
                checked: None,
            })
        })
        .collect()
}

/// "Recent": folders, files, "Clear list", with separators between what is there.
pub fn recent_items(lists: &Lists, texts: &Texts) -> Vec<MenuItem> {
    let mut items = entry_lines(&lists.folders, texts);
    if !items.is_empty() && !lists.files.is_empty() {
        items.push(MenuItem::Separator);
    }
    items.extend(entry_lines(&lists.files, texts));
    let any = !items.is_empty();
    if any {
        items.push(MenuItem::Separator);
    }
    items.push(line(&texts.clear, Command::ClearRecent, any));
    items
}

/// "Favourite folders": the check for the folder on screen, then the favourites.
pub fn favourite_items(lists: &Lists, texts: &Texts) -> Vec<MenuItem> {
    let mut items = vec![MenuItem::Item(Line {
        title: texts.favourite_here.clone(),
        detail: String::new(),
        tip: String::new(),
        command: Command::ToggleFavourite,
        enabled: lists.favourite_here.is_some(),
        checked: Some(lists.favourite_here == Some(true)),
    })];
    if !lists.favourites.is_empty() {
        items.push(MenuItem::Separator);
        items.extend(entry_lines(&lists.favourites, texts));
    }
    items
}

/// The submenus for recent and favourite places; no "Recent" with the setting off.
pub fn submenus(lists: &Lists, texts: &Texts) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if lists.recent_on {
        items.push(MenuItem::Submenu {
            title: texts.recent.clone(),
            items: recent_items(lists, texts),
        });
    }
    items.push(MenuItem::Submenu {
        title: texts.favourites.clone(),
        items: favourite_items(lists, texts),
    });
    items
}

/// The content of the Mac File menu.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub fn file_menu(lists: &Lists, texts: &Texts) -> Vec<MenuItem> {
    let mut items = vec![
        line(&texts.open, Command::OpenDialog, true),
        line(&texts.open_folder, Command::FolderDialog, true),
    ];
    items.extend(submenus(lists, texts));
    items
}

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;

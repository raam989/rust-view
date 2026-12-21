//! Default app for file types: "Make Rust-View the default image viewer" (one button in
//! Settings) and the "File types" window, where each type can be ticked on its own.
//!
//! Ticking a type makes Rust-View its default and remembers the app it replaced; unticking
//! gives the type back to that app (or to the system's own viewer when none is known).
//!
//! macOS asks the user to confirm every change in its own dialog, so a change lands only
//! later: while a window is open the state is read again every second.
//!
//! The system calls go through the `System` trait, so the logic is tested without touching
//! the machine's real defaults.

use std::collections::{BTreeMap, HashMap};

use crate::decode::IMAGE_EXTENSIONS;
use crate::media::{AUDIO_EXTENSIONS, VIDEO_EXTENSIONS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Image,
    Video,
    Audio,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::Image, Group::Video, Group::Audio];

    fn extensions(self) -> &'static [&'static str] {
        match self {
            Group::Image => IMAGE_EXTENSIONS,
            Group::Video => VIDEO_EXTENSIONS,
            Group::Audio => AUDIO_EXTENSIONS,
        }
    }

    /// Who gets a type back when we do not know its earlier app.
    fn fallback(self) -> &'static str {
        match self {
            Group::Image => "com.apple.Preview",
            Group::Video | Group::Audio => "com.apple.QuickTimePlayerX",
        }
    }
}

/// What the logic needs from the operating system.
pub trait System {
    /// The system type of an extension ("jpg" → "public.jpeg").
    fn content_type(&self, ext: &str) -> Option<String>;
    /// The bundle id of the default app for a type.
    fn handler(&self, kind: &str) -> Option<String>;
    /// Makes `app` the default for a type. True on success.
    fn set(&self, kind: &str, app: &str) -> bool;
}

/// The real system (platform module).
pub struct Real;

impl System for Real {
    fn content_type(&self, ext: &str) -> Option<String> {
        crate::platform::content_type(ext)
    }
    fn handler(&self, kind: &str) -> Option<String> {
        crate::platform::default_handler(kind)
    }
    fn set(&self, kind: &str, app: &str) -> bool {
        crate::platform::set_default_handler(kind, app)
    }
}

/// One file type: a system type with the extensions that belong to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub group: Group,
    pub kind: String,
    pub extensions: Vec<&'static str>,
    pub handler: Option<String>,
}

/// The system types of all extensions the app opens, each once. The made-up "dyn." types
/// are left out: the system does not know them, so nothing opens them by default anyway.
pub fn rows(sys: &impl System) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    for group in Group::ALL {
        for &ext in group.extensions() {
            let Some(kind) = sys.content_type(ext) else {
                continue;
            };
            if kind.starts_with("dyn.") {
                continue;
            }
            match out.iter_mut().find(|r| r.kind == kind) {
                Some(row) => row.extensions.push(ext),
                None => out.push(Row {
                    group,
                    handler: sys.handler(&kind),
                    kind,
                    extensions: vec![ext],
                }),
            }
        }
    }
    out
}

pub fn is_me(handler: Option<&str>, me: &str) -> bool {
    handler.is_some_and(|h| h.eq_ignore_ascii_case(me))
}

/// Makes `me` the default for the row's type, and remembers the app it replaced.
pub fn take(
    sys: &impl System,
    row: &Row,
    me: &str,
    earlier: &mut BTreeMap<String, String>,
) -> bool {
    match sys.handler(&row.kind) {
        Some(h) if is_me(Some(&h), me) => return true,
        Some(h) => {
            earlier.insert(row.kind.clone(), h);
        }
        None => {}
    }
    sys.set(&row.kind, me)
}

/// Gives the row's type back to the app it had before us (or the system's own viewer).
pub fn give_back(
    sys: &impl System,
    row: &Row,
    me: &str,
    earlier: &mut BTreeMap<String, String>,
) -> bool {
    if !is_me(sys.handler(&row.kind).as_deref(), me) {
        return true;
    }
    let to = earlier
        .get(&row.kind)
        .cloned()
        .filter(|h| !is_me(Some(h), me))
        .unwrap_or_else(|| row.group.fallback().to_owned());
    sys.set(&row.kind, &to)
}

/// The result of the Settings button, shown under it: requests sent, requests that could
/// not be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub changed: usize,
    pub failed: usize,
}

/// Makes `me` the default for every image type where it is not yet.
pub fn make_default_viewer(
    sys: &impl System,
    rows: &[Row],
    me: &str,
    earlier: &mut BTreeMap<String, String>,
) -> Outcome {
    let mut outcome = Outcome {
        changed: 0,
        failed: 0,
    };
    for row in rows
        .iter()
        .filter(|r| r.group == Group::Image && !is_me(r.handler.as_deref(), me))
    {
        if take(sys, row, me, earlier) {
            outcome.changed += 1;
        } else {
            outcome.failed += 1;
        }
    }
    outcome
}

/// The state the Settings window and the File types window show.
#[derive(Default)]
pub struct DefaultApps {
    /// The app's own bundle id; None when it cannot do this (not run from an installed
    /// .app bundle, or not macOS). Then nothing is shown.
    pub me: Option<String>,
    pub rows: Vec<Row>,
    pub outcome: Option<Outcome>,
    /// The File types window is open (it closes with the Settings window).
    pub window_open: bool,
    names: HashMap<String, String>,
    read_at: Option<std::time::Instant>,
}

impl DefaultApps {
    /// Reads the current state (when a window opens and after a change).
    pub fn refresh(&mut self) {
        self.me = crate::platform::default_apps_supported()
            .then(crate::platform::own_bundle_id)
            .flatten();
        let started = std::time::Instant::now();
        self.rows = if self.me.is_some() {
            rows(&Real)
        } else {
            Vec::new()
        };
        if started.elapsed() > std::time::Duration::from_millis(20) {
            log::info!("default apps: reading took {:?}", started.elapsed());
        }
        self.read_at = Some(std::time::Instant::now());
    }

    /// While a window shows the state: reads it again every second (the user may have just
    /// answered macOS's dialog, or changed a default in Finder).
    pub fn keep_fresh(&mut self, ctx: &eframe::egui::Context) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(1);
        if self.me.is_none() {
            return;
        }
        if self.read_at.is_none_or(|at| at.elapsed() >= EVERY) {
            self.refresh();
        }
        ctx.request_repaint_after(EVERY);
    }

    /// (image types where we are the default, all image types)
    pub fn image_status(&self) -> (usize, usize) {
        let me = self.me.as_deref().unwrap_or_default();
        let images = self.rows.iter().filter(|r| r.group == Group::Image);
        let total = images.clone().count();
        (
            images.filter(|r| is_me(r.handler.as_deref(), me)).count(),
            total,
        )
    }

    /// The Settings button.
    pub fn make_default_viewer(&mut self, earlier: &mut BTreeMap<String, String>) {
        let Some(me) = self.me.clone() else { return };
        let outcome = make_default_viewer(&Real, &self.rows, &me, earlier);
        log::info!("default viewer: {outcome:?}");
        self.outcome = Some(outcome);
    }

    /// A tick in the File types window: on makes us the default, off gives the type back.
    pub fn toggle(&mut self, index: usize, on: bool, earlier: &mut BTreeMap<String, String>) {
        let (Some(me), Some(row)) = (self.me.clone(), self.rows.get(index).cloned()) else {
            return;
        };
        let ok = if on {
            take(&Real, &row, &me, earlier)
        } else {
            give_back(&Real, &row, &me, earlier)
        };
        if !ok {
            log::warn!("default app for {} could not be changed", row.kind);
        }
    }

    /// The display name of an app ("com.apple.Preview" → "Preview"), cached.
    pub fn app_name(&mut self, bundle_id: &str) -> String {
        self.names
            .entry(bundle_id.to_owned())
            .or_insert_with(|| {
                crate::platform::app_name(bundle_id).unwrap_or_else(|| bundle_id.to_owned())
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const ME: &str = "com.2six.rustview";

    struct Fake {
        defaults: RefCell<HashMap<String, String>>,
        refuse: &'static str,
    }

    impl Fake {
        fn new(pairs: &[(&str, &str)]) -> Self {
            Fake {
                defaults: RefCell::new(
                    pairs
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                ),
                refuse: "",
            }
        }
    }

    impl System for Fake {
        fn content_type(&self, ext: &str) -> Option<String> {
            match ext {
                "jpg" | "jpeg" | "jpe" | "jfif" => Some("public.jpeg".into()),
                "png" => Some("public.png".into()),
                "heic" => Some("public.heic".into()),
                "mp4" => Some("public.mpeg-4".into()),
                "qoi" => Some("dyn.ah62d4rv4ge81".into()),
                _ => None,
            }
        }
        fn handler(&self, kind: &str) -> Option<String> {
            self.defaults.borrow().get(kind).cloned()
        }
        fn set(&self, kind: &str, app: &str) -> bool {
            if kind == self.refuse {
                return false;
            }
            self.defaults.borrow_mut().insert(kind.into(), app.into());
            true
        }
    }

    #[test]
    fn rows_group_extensions_and_skip_unknown_types() {
        let sys = Fake::new(&[("public.png", "com.apple.Preview")]);
        let r = rows(&sys);
        let jpeg = r.iter().find(|r| r.kind == "public.jpeg").unwrap();
        assert_eq!(jpeg.extensions, vec!["jpg", "jpeg", "jpe", "jfif"]);
        assert_eq!(jpeg.group, Group::Image);
        let png = r.iter().find(|r| r.kind == "public.png").unwrap();
        assert_eq!(png.handler.as_deref(), Some("com.apple.Preview"));
        assert!(
            r.iter()
                .any(|r| r.kind == "public.mpeg-4" && r.group == Group::Video)
        );
        assert!(!r.iter().any(|r| r.kind.starts_with("dyn.")));
    }

    #[test]
    fn take_then_give_back_restores_the_earlier_app() {
        let sys = Fake::new(&[("public.png", "com.pixelmator.pro")]);
        let row = rows(&sys)
            .into_iter()
            .find(|r| r.kind == "public.png")
            .unwrap();
        let mut earlier = BTreeMap::new();
        assert!(take(&sys, &row, ME, &mut earlier));
        assert_eq!(sys.handler("public.png").as_deref(), Some(ME));
        assert_eq!(
            earlier.get("public.png").map(String::as_str),
            Some("com.pixelmator.pro")
        );
        assert!(give_back(&sys, &row, ME, &mut earlier));
        assert_eq!(
            sys.handler("public.png").as_deref(),
            Some("com.pixelmator.pro")
        );
    }

    #[test]
    fn give_back_without_earlier_app_uses_the_system_viewer() {
        let sys = Fake::new(&[("public.heic", ME), ("public.mpeg-4", ME)]);
        let r = rows(&sys);
        let mut earlier = BTreeMap::new();
        for row in &r {
            give_back(&sys, row, ME, &mut earlier);
        }
        assert_eq!(
            sys.handler("public.heic").as_deref(),
            Some("com.apple.Preview")
        );
        assert_eq!(
            sys.handler("public.mpeg-4").as_deref(),
            Some("com.apple.QuickTimePlayerX")
        );
    }

    #[test]
    fn default_viewer_sets_only_images_where_needed_and_counts_failures() {
        let mut sys = Fake::new(&[("public.jpeg", "COM.2six.RustView")]);
        sys.refuse = "public.heic";
        let r = rows(&sys);
        let mut earlier = BTreeMap::new();
        let outcome = make_default_viewer(&sys, &r, ME, &mut earlier);
        assert_eq!(
            outcome,
            Outcome {
                changed: 1,
                failed: 1
            }
        );
        assert_eq!(sys.handler("public.png").as_deref(), Some(ME));
        assert_eq!(sys.handler("public.mpeg-4"), None, "videos are left alone");
    }
}

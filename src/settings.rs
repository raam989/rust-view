//! User settings, stored as versioned JSON (`settings.json` in the platform config folder).

use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Current file format version. Older files are read with defaults for new fields.
const VERSION: u32 = 1;

/// Memory budget for cached images, in MB.
pub const CACHE_MB: RangeInclusive<u32> = 128..=4096;
/// Disk budget of the thumbnail cache, in MB.
pub const THUMB_CACHE_MB: RangeInclusive<u32> = 100..=5000;
/// Memory for the editor's undo steps, in MB.
pub const EDIT_MEMORY_MB: RangeInclusive<u32> = 256..=8192;
pub const JPEG_QUALITY: RangeInclusive<u8> = 50..=100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    Theme,
    Black,
    Gray,
    White,
}

/// Where the editor's tool panel sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PanelPosition {
    #[default]
    Left,
    /// Two rows across the top of the window.
    Top,
}

impl PanelPosition {
    /// The position the panel switch button moves to.
    pub fn other(self) -> Self {
        match self {
            Self::Left => Self::Top,
            Self::Top => Self::Left,
        }
    }
}

/// Paging order of the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    /// Natural order ("kep2" before "kep10"), like the Finder.
    #[default]
    Name,
    /// Modification date.
    Date,
    Size,
    /// Extension, then name.
    Type,
}

/// Which files are paged through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    /// Images, videos and audio.
    #[default]
    All,
    ImagesOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    /// "system" or a language code ("en", "hu", "de").
    pub language: String,
    /// "VD" (default), "PH" (orange), "YT" (red), "TV" (purple).
    pub theme_style: String,
    /// "system", "dark" or "light".
    pub theme_mode: String,
    pub background: Background,
    /// After the last image, continue with the first.
    pub wrap: bool,
    /// The mouse wheel pages instead of zooming.
    pub wheel_pages: bool,
    /// In full screen, Esc first leaves full screen (and closes on the second press).
    pub esc_leaves_fullscreen_first: bool,
    /// Memory budget for cached images, in MB.
    pub cache_mb: u32,
    pub sort_by: SortBy,
    pub sort_descending: bool,
    pub show: Show,
    /// The folder last used for "copy / move to folder".
    pub last_target_dir: Option<PathBuf>,
    /// Lossless rotation keeps the file's modification date.
    pub keep_date_on_rotate: bool,
    /// Favourite / rejected marks go into JPEG files (else into a `.xmp` file next to them).
    pub mark_in_jpeg: bool,
    /// The viewer steps to the next file after a mark was put on.
    pub mark_advance: bool,
    /// Editing IPTC keeps the file's modification date (M8.5).
    pub iptc_keep_date: bool,
    /// ⌘S asks before overwriting the original (until "don't ask again").
    pub confirm_overwrite: bool,
    /// Copy the original to "name.orig.ext" before the first overwrite.
    pub save_backup: bool,
    /// Carry the EXIF data over when saving a JPEG.
    pub keep_exif: bool,
    /// JPEG quality for files that were not JPEG before (else the original's is used).
    pub jpeg_quality: u8,
    /// Memory for the editor's undo steps, in MB.
    pub edit_memory_mb: u32,
    /// Crop JPEGs on the block grid, so they can be saved without quality loss.
    pub lossless_crop: bool,
    /// The drawing tools: colour, width, font... (M6).
    pub draw: crate::editor::draw_tool::DrawSettings,
    /// The effect tools: colour corrections, sharpen, blur... (M7).
    pub effects: crate::editor::effect_tool::EffectSettings,
    /// The batch window's last choices (M9).
    pub batch: crate::batch::options::BatchSettings,
    /// The search window's last query (M9.5).
    pub search: crate::search::options::SearchSettings,
    /// The slideshow window's last choices (M10.2).
    pub slideshow: crate::slideshow::SlideshowOptions,
    /// The screenshot window's last choices (M10.4).
    pub screenshot: crate::capture::ScreenshotOptions,
    /// The print window's last choices (M10.5).
    pub print: crate::print::layout::PrintOptions,
    /// Thumbnail grid: tile size in points (M8).
    pub grid_tile: u32,
    /// Disk budget of the thumbnail cache, in MB.
    pub thumb_cache_mb: u32,
    /// The info panel (I) is open (M8).
    pub info_panel: bool,
    /// Width of the info panel, in points.
    pub info_width: f32,
    /// The editor's tool panel is on the left or across the top.
    pub edit_panel_position: PanelPosition,
    /// Width of the editor's left panel, in points (M8.7).
    pub edit_panel_width: f32,
    /// The editor panel is collapsed to the strip of tool icons.
    pub edit_panel_collapsed: bool,
    /// Open the editor again at the next start if it was open at quit.
    pub edit_reopen: bool,
    /// The info bar always shows, with an Edit (E) button on the right. Off: the bar fades
    /// out as before and there is no button (for those who know the E key).
    pub edit_button: bool,
    /// The editor was open the last time (paging keeps it; closing it by hand clears it).
    pub edit_open: bool,
    /// File type → the app that opened it before Rust-View was made its default, so unticking
    /// the type in the File types window gives it back.
    pub earlier_apps: std::collections::BTreeMap<String, String>,
    /// Recently opened files and folders are kept (in `recent.json`, not here).
    pub remember_recent: bool,
    /// Folders the user marked as favourite, in the order they were added.
    pub favourite_folders: Vec<PathBuf>,
    /// A developer run (`--bench`, `--screenshot`): `save` never writes the user's file.
    #[serde(skip)]
    read_only: bool,
    /// The file on disk was written by a newer version: `save` leaves it alone.
    #[serde(skip)]
    newer_file: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: VERSION,
            language: "system".into(),
            theme_style: "VD".into(),
            theme_mode: "system".into(),
            background: Background::Theme,
            wrap: true,
            wheel_pages: false,
            esc_leaves_fullscreen_first: true,
            cache_mb: 512,
            sort_by: SortBy::Name,
            sort_descending: false,
            show: Show::All,
            last_target_dir: None,
            keep_date_on_rotate: true,
            iptc_keep_date: true,
            mark_in_jpeg: true,
            mark_advance: false,
            confirm_overwrite: true,
            save_backup: true,
            keep_exif: true,
            jpeg_quality: 90,
            edit_memory_mb: 1024,
            lossless_crop: true,
            draw: Default::default(),
            effects: Default::default(),
            batch: Default::default(),
            search: Default::default(),
            slideshow: Default::default(),
            screenshot: Default::default(),
            print: Default::default(),
            grid_tile: crate::grid::layout::DEFAULT_TILE,
            thumb_cache_mb: 500,
            info_panel: false,
            info_width: 300.0,
            edit_panel_position: PanelPosition::Left,
            edit_panel_width: 240.0,
            edit_panel_collapsed: false,
            edit_reopen: true,
            edit_button: true,
            edit_open: false,
            earlier_apps: Default::default(),
            remember_recent: true,
            favourite_folders: Vec::new(),
            read_only: false,
            newer_file: false,
        }
    }
}

fn path() -> Option<PathBuf> {
    crate::platform::config_dir().map(|d| d.join("settings.json"))
}

/// What reading the text of a settings file gave.
struct Parsed {
    settings: Settings,
    /// Top-level fields whose value could not be used (the default stays).
    fallbacks: Vec<String>,
    /// The text is not a JSON object at all.
    unreadable: bool,
    newer: bool,
}

impl Settings {
    /// Reads the settings; a missing or broken file gives the defaults (never fails).
    /// `read_only` (developer runs): `save` will not write, and nothing is copied either.
    #[cfg_attr(test, allow(dead_code))]
    pub fn load(read_only: bool) -> Self {
        Self::load_from(path().as_deref(), read_only)
    }

    /// The defaults, in English and never written: what tests of the app run with.
    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self {
            language: "en".into(),
            read_only: true,
            ..Self::default()
        }
    }

    fn load_from(path: Option<&Path>, read_only: bool) -> Self {
        let mut s = match path.map(std::fs::read_to_string) {
            Some(Ok(text)) => {
                let parsed = Self::parse(&text);
                if (parsed.unreadable || !parsed.fallbacks.is_empty())
                    && !read_only
                    && let Some(path) = path
                {
                    keep_bad_copy(path);
                }
                if parsed.newer {
                    log::warn!(
                        "settings.json is from a newer version: read what fits, not saving over it"
                    );
                }
                let mut s = parsed.settings;
                s.newer_file = parsed.newer;
                s
            }
            _ => Self::default(),
        };
        s.read_only = read_only;
        s.sanitize();
        s
    }

    /// Reads the text field by field: a field that does not fit its type keeps its default
    /// and the others stay, so one bad value never resets everything.
    fn parse(text: &str) -> Parsed {
        use serde_json::Value;
        let default = || Parsed {
            settings: Settings::default(),
            fallbacks: Vec::new(),
            unreadable: true,
            newer: false,
        };
        let Ok(Value::Object(input)) = serde_json::from_str::<Value>(text) else {
            log::warn!("settings.json is not a JSON object, using defaults");
            return default();
        };
        let newer = input
            .get("version")
            .and_then(Value::as_u64)
            .is_some_and(|v| v > u64::from(VERSION));
        if let Ok(settings) = serde_json::from_value::<Settings>(Value::Object(input.clone())) {
            return Parsed {
                settings,
                fallbacks: Vec::new(),
                unreadable: false,
                newer,
            };
        }
        let Ok(Value::Object(mut merged)) = serde_json::to_value(Settings::default()) else {
            return default();
        };
        let mut fallbacks = Vec::new();
        for (key, value) in input {
            let before = merged.insert(key.clone(), value);
            if serde_json::from_value::<Settings>(Value::Object(merged.clone())).is_err() {
                log::warn!("settings.json: field `{key}` is not usable, using its default");
                fallbacks.push(key.clone());
                match before {
                    Some(old) => merged.insert(key, old),
                    None => merged.remove(&key),
                };
            }
        }
        let settings = serde_json::from_value(Value::Object(merged)).unwrap_or_default();
        Parsed {
            settings,
            fallbacks,
            unreadable: false,
            newer,
        }
    }

    /// A developer run or a test: nothing of the user's is written.
    pub fn read_only(&self) -> bool {
        self.read_only
    }

    /// Brings the values into the ranges of the settings window and the tools.
    fn sanitize(&mut self) {
        self.draw = std::mem::take(&mut self.draw).sanitized();
        self.effects = std::mem::take(&mut self.effects).sanitized();
        self.batch = std::mem::take(&mut self.batch).sanitized();
        let mut seen = std::collections::HashSet::new();
        self.favourite_folders.retain(|p| seen.insert(p.clone()));
        self.grid_tile = crate::grid::layout::clamp_tile(self.grid_tile);
        self.info_width = self.info_width.clamp(220.0, 600.0);
        self.edit_panel_width = self.edit_panel_width.clamp(200.0, 360.0);
        self.cache_mb = self.cache_mb.clamp(*CACHE_MB.start(), *CACHE_MB.end());
        self.thumb_cache_mb = self
            .thumb_cache_mb
            .clamp(*THUMB_CACHE_MB.start(), *THUMB_CACHE_MB.end());
        self.edit_memory_mb = self
            .edit_memory_mb
            .clamp(*EDIT_MEMORY_MB.start(), *EDIT_MEMORY_MB.end());
        self.jpeg_quality = self
            .jpeg_quality
            .clamp(*JPEG_QUALITY.start(), *JPEG_QUALITY.end());
    }

    /// Writes the settings: to a temporary file first, then renamed over the old one.
    /// Does nothing in a developer run or when the file on disk is from a newer version.
    pub fn save(&self) {
        if let Some(path) = path() {
            self.save_to(&path);
        }
    }

    fn save_to(&self, path: &Path) {
        if self.read_only || self.newer_file {
            return;
        }
        let result = (|| -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut to_save = self.clone();
            to_save.version = VERSION;
            let text = serde_json::to_string_pretty(&to_save).map_err(std::io::Error::other)?;
            crate::files::write_atomic_bytes(
                path,
                text.as_bytes(),
                &crate::files::WriteOptions::new(crate::files::WriteMode::Replace),
            )
        })();
        if let Err(e) = result {
            log::warn!("saving settings failed: {e}");
        }
    }
}

/// Copies a settings file that could not be used completely to `settings.json.bad`, so
/// the next save does not destroy what the user had written.
fn keep_bad_copy(path: &Path) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    match std::fs::copy(path, &bad) {
        Ok(_) => log::warn!("kept a copy of the unusable settings in {bad:?}"),
        Err(e) => log::warn!("could not keep a copy of the settings: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::effect_tool::EffectSettings;

    #[test]
    fn old_or_partial_file_gets_defaults_for_missing_fields() {
        let s: Settings = serde_json::from_str(r#"{"version": 1, "wrap": false}"#).unwrap();
        assert!(!s.wrap);
        assert_eq!(s.cache_mb, 512);
        assert_eq!(s.language, "system");
        assert_eq!((s.grid_tile, s.thumb_cache_mb), (160, 500));
    }

    fn temp_file(name: &str) -> PathBuf {
        let dir = crate::files::tests::test_dir(name);
        dir.join("settings.json")
    }

    #[test]
    fn one_bad_field_keeps_the_others() {
        let path = temp_file("settings-fields");
        std::fs::write(
            &path,
            r#"{"version": 1, "wrap": false, "sort_by": "bogus", "cache_mb": "lots", "jpeg_quality": 70}"#,
        )
        .unwrap();
        let s = Settings::load_from(Some(&path), false);
        assert!(!s.wrap && s.jpeg_quality == 70, "good fields stay");
        assert_eq!(s.sort_by, SortBy::Name, "bad enum -> default");
        assert_eq!(s.cache_mb, 512, "bad type -> default");
        let bad = path.with_file_name("settings.json.bad");
        assert!(std::fs::read_to_string(bad).unwrap().contains("bogus"));
    }

    #[test]
    fn unreadable_file_is_copied_before_it_can_be_saved_over() {
        let path = temp_file("settings-bad");
        std::fs::write(&path, "{ not json").unwrap();
        let s = Settings::load_from(Some(&path), false);
        assert_eq!(s.cache_mb, 512);
        let bad = path.with_file_name("settings.json.bad");
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{ not json");
        s.save_to(&path);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("\"version\"")
        );
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{ not json");
    }

    #[test]
    fn a_newer_file_is_read_but_never_saved_over() {
        let path = temp_file("settings-newer");
        let text = r#"{"version": 99, "wrap": false, "future_field": {"x": 1}}"#;
        std::fs::write(&path, text).unwrap();
        let s = Settings::load_from(Some(&path), false);
        assert!(!s.wrap);
        s.save_to(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn panel_position_defaults_to_left_and_a_bad_value_loses_nothing_else() {
        let missing: Settings = serde_json::from_str(r#"{"version": 1}"#).unwrap();
        assert_eq!(missing.edit_panel_position, PanelPosition::Left);

        let path = temp_file("settings-panel");
        std::fs::write(
            &path,
            r#"{"edit_panel_position": "bottom", "wrap": false, "edit_panel_width": 300.0, "edit_panel_collapsed": true}"#,
        )
        .unwrap();
        let s = Settings::load_from(Some(&path), false);
        assert_eq!(s.edit_panel_position, PanelPosition::Left);
        assert!(!s.wrap && s.edit_panel_collapsed);
        assert_eq!(s.edit_panel_width, 300.0);

        std::fs::write(&path, r#"{"edit_panel_position": "top"}"#).unwrap();
        let mut s = Settings::load_from(Some(&path), false);
        assert_eq!(s.edit_panel_position, PanelPosition::Top);
        s.wrap = false;
        s.save_to(&path);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""edit_panel_position": "top""#), "{text}");
        assert_eq!(Settings::load_from(Some(&path), false), s);
    }

    #[test]
    fn read_only_runs_never_write() {
        let path = temp_file("settings-readonly");
        std::fs::write(&path, "{ not json").unwrap();
        let s = Settings::load_from(Some(&path), true);
        s.save_to(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
        assert!(!path.with_file_name("settings.json.bad").exists());
        // Without a file, nothing is created either.
        let none = temp_file("settings-readonly-none");
        Settings::load_from(Some(&none), true).save_to(&none);
        assert!(!none.exists());
    }

    #[test]
    fn numbers_are_clamped_to_the_slider_ranges() {
        let path = temp_file("settings-clamp");
        std::fs::write(
            &path,
            r#"{"cache_mb": 0, "thumb_cache_mb": 99999, "edit_memory_mb": 1, "jpeg_quality": 5}"#,
        )
        .unwrap();
        let s = Settings::load_from(Some(&path), false);
        assert_eq!(
            (
                s.cache_mb,
                s.thumb_cache_mb,
                s.edit_memory_mb,
                s.jpeg_quality
            ),
            (128, 5000, 256, 50)
        );
        let high: Settings = serde_json::from_str(r#"{"cache_mb": 99999}"#).unwrap();
        assert_eq!(high.cache_mb, 99999, "only load clamps");
    }

    #[test]
    fn drawing_settings_round_trip_and_bad_values_are_fixed() {
        let mut s = Settings::default();
        s.draw.color = [1, 2, 3];
        s.draw.font = "Georgia".into();
        s.draw.remember_color([9, 9, 9]);
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.draw, s.draw);
        let odd: Settings =
            serde_json::from_str(r#"{"draw": {"width": -5, "opacity": 7, "block": 0}}"#).unwrap();
        let d = odd.draw.sanitized();
        assert_eq!((d.width, d.opacity, d.block), (1.0, 1.0, 2));
        assert_eq!(d.font_size, 64.0, "missing fields get defaults");
    }

    #[test]
    fn effect_settings_round_trip_and_bad_values_are_fixed() {
        let mut s = Settings::default();
        s.effects.brightness = 30;
        s.effects.gamma = 1.8;
        s.effects.blur_radius = 7.5;
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.effects, s.effects);
        let odd: Settings = serde_json::from_str(
            r#"{"effects": {"brightness": 900, "gamma": 0, "sharpen_amount": 99999, "blur_radius": -3}}"#,
        )
        .unwrap();
        let e = odd.effects.sanitized();
        assert_eq!((e.brightness, e.sharpen_amount), (100, 500));
        assert_eq!((e.gamma, e.blur_radius), (0.1, 0.5));
        assert_eq!(e.sharpen_radius, 1.0, "missing fields get defaults");
    }

    #[test]
    fn watermark_settings_round_trip_and_bad_values_are_fixed() {
        use crate::editor::effects::watermark::Placement;
        let mut s = Settings::default();
        s.effects.wm_text = "© me".into();
        s.effects.wm_bold = true;
        s.effects.wm_color = [1, 2, 3];
        s.effects.wm_image_path = "/tmp/logo.png".into();
        s.effects.wm_placement = Placement::Custom { x: 0.25, y: 0.75 };
        s.effects.wm_rotation = -30.0;
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.effects, s.effects);
        let odd: Settings = serde_json::from_str(
            r#"{"effects": {"wm_placement": {"Custom": {"x": 7.0, "y": -2.0}}, "wm_opacity": 0, "wm_text_size": 900.0, "wm_margin": -4.0}}"#,
        )
        .unwrap();
        let e = odd.effects.sanitized();
        assert_eq!(e.wm_placement, Placement::Custom { x: 1.0, y: 0.0 });
        assert_eq!((e.wm_opacity, e.wm_text_size, e.wm_margin), (1, 50.0, 0.0));
        assert_eq!(back.effects.wm_rotation, -30.0);
        let turned: Settings =
            serde_json::from_str(r#"{"effects": {"wm_rotation": 450.0}}"#).unwrap();
        assert_eq!(turned.effects.sanitized().wm_rotation, 90.0);
        let nan = EffectSettings {
            wm_rotation: f32::NAN,
            ..Default::default()
        };
        assert_eq!(nan.sanitized().wm_rotation, 0.0);
        let anchor: Settings =
            serde_json::from_str(r#"{"effects": {"wm_placement": {"Anchor": 40}}}"#).unwrap();
        assert_eq!(
            anchor.effects.sanitized().wm_placement,
            Placement::Anchor(8)
        );
    }
}

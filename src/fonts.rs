//! The system fonts, loaded once and shared: SVG text (viewer) and the editor's text tool.

use std::sync::{Arc, LazyLock};

use resvg::usvg::{self, fontdb};

static DATABASE: LazyLock<Arc<fontdb::Database>> = LazyLock::new(|| {
    let start = std::time::Instant::now();
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    log::info!(
        "system fonts: {} faces in {:.0} ms",
        db.len(),
        start.elapsed().as_secs_f64() * 1000.0
    );
    Arc::new(db)
});

/// Finds fonts for usvg (SVG text, the text tool).
pub static RESOLVER: LazyLock<usvg::FontdbResolver> =
    LazyLock::new(|| usvg::FontdbResolver::new(|| Arc::clone(&DATABASE)));

static FAMILIES: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut names: Vec<String> = DATABASE
        .faces()
        .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
        .filter(|n| !n.starts_with('.') && !n.is_empty())
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
});

/// Font family names, sorted (for the font menu).
pub fn families() -> &'static [String] {
    &FAMILIES
}

/// Loads the fonts on a background thread, so the first use does not wait.
pub fn preload() {
    std::thread::spawn(|| {
        LazyLock::force(&FAMILIES);
    });
}

/// A family that exists on this system, for the text tool's default.
pub fn default_family() -> String {
    const PREFERRED: [&str; 5] = [
        "Helvetica Neue",
        "Helvetica",
        "Arial",
        "DejaVu Sans",
        "Segoe UI",
    ];
    PREFERRED
        .iter()
        .find(|p| families().iter().any(|f| f == *p))
        .map_or_else(
            || {
                families()
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "sans-serif".into())
            },
            |p| (*p).to_owned(),
        )
}

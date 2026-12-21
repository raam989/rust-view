//! The search window's choices (stored in settings.json as `search`).

use serde::{Deserialize, Serialize};

use super::{Day, Kinds};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum KindChoice {
    #[default]
    Images,
    ImagesVideos,
    All,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SizeUnit {
    #[default]
    Kb,
    Mb,
}

impl SizeUnit {
    fn bytes(self) -> f64 {
        match self {
            SizeUnit::Kb => 1024.0,
            SizeUnit::Mb => 1024.0 * 1024.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchSettings {
    pub subfolders: bool,
    pub name: String,
    pub kind: KindChoice,
    /// For `KindChoice::Custom`: "jpg, png, heic".
    pub extensions: String,
    /// "YYYY-MM-DD" or empty.
    pub date_from: String,
    pub date_to: String,
    pub size_min: String,
    pub size_max: String,
    pub size_unit: SizeUnit,
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            subfolders: true,
            name: String::new(),
            kind: KindChoice::Images,
            extensions: String::new(),
            date_from: String::new(),
            date_to: String::new(),
            size_min: String::new(),
            size_max: String::new(),
            size_unit: SizeUnit::Kb,
        }
    }
}

/// "2024-05-01" (also with "." or "/"); empty is fine (`Ok(None)`), nonsense is `Err`.
pub fn parse_day(text: &str) -> Result<Option<Day>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let c = crate::meta::dates::Civil::parse_loose(text, "00:00").ok_or(())?;
    Ok(Some((c.year, c.month, c.day)))
}

/// A size number in the unit, as bytes; empty is fine, nonsense or negative is `Err`.
pub fn parse_size(text: &str, unit: SizeUnit) -> Result<Option<u64>, ()> {
    let text = text.trim().replace(',', ".");
    if text.is_empty() {
        return Ok(None);
    }
    let n: f64 = text.parse().map_err(|_| ())?;
    if !n.is_finite() || n < 0.0 {
        return Err(());
    }
    Ok(Some((n * unit.bytes()) as u64))
}

impl SearchSettings {
    pub fn extension_list(&self) -> Vec<String> {
        self.extensions
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .map(|e| e.trim().trim_start_matches(['.', '*']).to_lowercase())
            .filter(|e| !e.is_empty())
            .collect()
    }

    pub fn kinds(&self) -> Kinds {
        match self.kind {
            KindChoice::Images => Kinds::Images,
            KindChoice::ImagesVideos => Kinds::ImagesVideos,
            KindChoice::All => Kinds::All,
            KindChoice::Custom => Kinds::Custom(self.extension_list()),
        }
    }

    /// The query for `root`, or None if some field is invalid.
    pub fn query(&self, root: std::path::PathBuf) -> Option<super::Query> {
        let mut q = super::Query::new(root);
        q.subfolders = self.subfolders;
        q.name_pattern = self.name.clone();
        q.kinds = self.kinds();
        q.modified_from = parse_day(&self.date_from).ok()?;
        q.modified_to = parse_day(&self.date_to).ok()?;
        q.size_min = parse_size(&self.size_min, self.size_unit).ok()?;
        q.size_max = parse_size(&self.size_max, self.size_unit).ok()?;
        if let (Some(a), Some(b)) = (q.modified_from, q.modified_to)
            && a > b
        {
            return None;
        }
        if let (Some(a), Some(b)) = (q.size_min, q.size_max)
            && a > b
        {
            return None;
        }
        if self.kind == KindChoice::Custom && q.kinds == Kinds::Custom(Vec::new()) {
            return None;
        }
        Some(q)
    }
}

//! Pure grid math: columns, rows, which cells are visible, focus movement, thumbnail tiers.

use std::ops::Range;

/// Space between tiles and the margin around the grid (points).
pub const GAP: f32 = 8.0;
/// Height of the file name under a tile (points).
pub const LABEL_H: f32 = 22.0;
/// Smallest and largest tile (points).
pub const MIN_TILE: u32 = 96;
pub const MAX_TILE: u32 = 384;
pub const DEFAULT_TILE: u32 = 160;
/// One ⌘+ / ⌘- step (points).
pub const TILE_STEP: u32 = 16;

/// Shortens `name` in the middle with "…" until `fits` says it is short enough, keeping the
/// start and the end (the extension stays visible): "very-long-na…0123.jpg".
pub fn elide_middle(name: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(name) {
        return name.to_owned();
    }
    let chars: Vec<char> = name.chars().collect();
    let n = chars.len();
    // The tail: the extension plus a few characters before it.
    let ext = name
        .rfind('.')
        .map(|i| name[i..].chars().count())
        .filter(|&e| e <= 6)
        .unwrap_or(0);
    let build = |keep: usize| -> String {
        let tail = (ext + 4).min(keep / 2 + keep % 2).max(1).min(keep);
        let head = keep - tail;
        let mut s: String = chars[..head].iter().collect();
        s.push('…');
        s.extend(&chars[n - tail..]);
        s
    };
    let (mut lo, mut hi) = (1usize, n.saturating_sub(1).max(1));
    // the largest `keep` that fits (at least 1)
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&build(mid)) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    build(lo)
}

/// The thumbnail sizes kept on disk (long side, pixels).
pub const TIERS: [u32; 3] = [192, 384, 768];

pub fn clamp_tile(tile: u32) -> u32 {
    tile.clamp(MIN_TILE, MAX_TILE)
}

/// The smallest tier that covers a tile of `tile` points on a screen with `ppp` pixels per
/// point; the largest if none does (it is then enlarged a little on the GPU).
pub fn tier_for(tile: u32, ppp: f32) -> u32 {
    let wanted = tile as f32 * ppp;
    TIERS
        .into_iter()
        .find(|&t| t as f32 >= wanted)
        .unwrap_or(TIERS[TIERS.len() - 1])
}

/// Index of `tier` in `TIERS` (0 for an unknown value).
pub fn tier_index(tier: u32) -> usize {
    TIERS.iter().position(|&t| t == tier).unwrap_or(0)
}

/// How many tiles fit next to each other in `width` points (at least one).
pub fn columns(width: f32, tile: f32) -> usize {
    (((width - GAP) / (tile + GAP)).floor().max(1.0)) as usize
}

/// Number of rows for `len` items.
pub fn rows(len: usize, cols: usize) -> usize {
    len.div_ceil(cols.max(1))
}

/// Size of one cell (tile + name + gap): the extra width is shared between the columns.
pub fn cell_size(width: f32, cols: usize, tile: f32) -> [f32; 2] {
    [width / cols.max(1) as f32, tile + LABEL_H + GAP]
}

pub fn row_of(index: usize, cols: usize) -> usize {
    index / cols.max(1)
}

/// Top left corner of the cell of `index`, relative to the content.
pub fn cell_origin(index: usize, cols: usize, cell: [f32; 2]) -> [f32; 2] {
    let cols = cols.max(1);
    [
        (index % cols) as f32 * cell[0],
        (index / cols) as f32 * cell[1],
    ]
}

/// The rows that show in the window: `scroll_y` is the content point at the top edge of the
/// window, `view_h` the window height.
pub fn visible_rows(scroll_y: f32, view_h: f32, cell_h: f32, total_rows: usize) -> Range<usize> {
    if total_rows == 0 || cell_h <= 0.0 {
        return 0..0;
    }
    let first = (scroll_y.max(0.0) / cell_h).floor() as usize;
    let last = ((scroll_y + view_h).max(0.0) / cell_h).ceil() as usize;
    first.min(total_rows)..last.clamp(first.min(total_rows), total_rows)
}

/// The same rows plus `spare` more on both sides.
pub fn with_spare(rows: Range<usize>, spare: usize, total_rows: usize) -> Range<usize> {
    rows.start.saturating_sub(spare)..(rows.end + spare).min(total_rows)
}

/// The items in the rows `rows`.
pub fn items_of_rows(rows: Range<usize>, cols: usize, len: usize) -> Range<usize> {
    (rows.start * cols).min(len)..(rows.end * cols).min(len)
}

/// Focus movements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

/// Where the focus goes. Up / Down stay put at the first / last row (Down from a row above
/// a shorter last row goes to its last item, like the Finder).
pub fn move_focus(index: usize, mv: Move, cols: usize, page_rows: usize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let cols = cols.max(1);
    let last = len - 1;
    let index = index.min(last);
    let down = |n: usize| {
        if row_of(index, cols) == row_of(last, cols) {
            index
        } else {
            (index + n * cols).min(last)
        }
    };
    match mv {
        Move::Left => index.saturating_sub(1),
        Move::Right => (index + 1).min(last),
        Move::Up => {
            if index >= cols {
                index - cols
            } else {
                index
            }
        }
        Move::Down => down(1),
        Move::Home => 0,
        Move::End => last,
        Move::PageUp => {
            let n = page_rows.max(1) * cols;
            if index >= n { index - n } else { index % cols }
        }
        Move::PageDown => down(page_rows.max(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fit_and_never_zero() {
        // 1000 wide, 160 tiles + 8 gaps: (1000 - 8) / 168 = 5.9 -> 5
        assert_eq!(columns(1000.0, 160.0), 5);
        assert_eq!(columns(100.0, 384.0), 1);
        assert_eq!(columns(0.0, 96.0), 1);
        assert_eq!(rows(11, 5), 3);
        assert_eq!(rows(0, 5), 0);
        assert_eq!(rows(10, 5), 2);
    }

    #[test]
    fn cells_and_rows() {
        let cell = cell_size(1000.0, 5, 160.0);
        assert_eq!(cell[0], 200.0);
        assert_eq!(cell[1], 160.0 + LABEL_H + GAP);
        assert_eq!(row_of(7, 5), 1);
        assert_eq!(cell_origin(7, 5, cell), [400.0, cell[1]]);
    }

    #[test]
    fn visible_range_follows_the_scroll() {
        // cells 100 high, window 250 high
        assert_eq!(visible_rows(0.0, 250.0, 100.0, 50), 0..3);
        assert_eq!(visible_rows(120.0, 250.0, 100.0, 50), 1..4);
        assert_eq!(visible_rows(100.0, 250.0, 100.0, 50), 1..4);
        // scrolled past the end (rubber band): clamped
        assert_eq!(visible_rows(9999.0, 250.0, 100.0, 5), 5..5);
        assert_eq!(visible_rows(0.0, 250.0, 100.0, 0), 0..0);
        assert_eq!(with_spare(1..4, 1, 50), 0..5);
        assert_eq!(with_spare(0..3, 1, 3), 0..3);
        // 5 columns, 12 items: rows 2..3 are items 10..12
        assert_eq!(items_of_rows(2..3, 5, 12), 10..12);
        assert_eq!(items_of_rows(0..9, 5, 12), 0..12);
    }

    #[test]
    fn focus_moves_stay_inside() {
        // 12 items, 5 columns: rows 0-4, 5-9, 10-11
        assert_eq!(move_focus(0, Move::Left, 5, 3, 12), 0);
        assert_eq!(move_focus(11, Move::Right, 5, 3, 12), 11);
        assert_eq!(move_focus(7, Move::Up, 5, 3, 12), 2);
        assert_eq!(move_focus(2, Move::Up, 5, 3, 12), 2);
        assert_eq!(move_focus(7, Move::Down, 5, 3, 12), 11, "short last row");
        assert_eq!(move_focus(3, Move::Down, 5, 3, 12), 8);
        assert_eq!(move_focus(11, Move::Down, 5, 3, 12), 11);
        assert_eq!(move_focus(5, Move::Home, 5, 3, 12), 0);
        assert_eq!(move_focus(5, Move::End, 5, 3, 12), 11);
        assert_eq!(move_focus(11, Move::PageUp, 5, 1, 12), 6);
        assert_eq!(move_focus(3, Move::PageUp, 5, 1, 12), 3);
        assert_eq!(move_focus(1, Move::PageDown, 5, 1, 12), 6);
        assert_eq!(move_focus(1, Move::PageDown, 5, 9, 12), 11);
        assert_eq!(move_focus(0, Move::End, 5, 3, 0), 0);
    }

    #[test]
    fn long_names_are_shortened_in_the_middle_keeping_the_extension() {
        let fits = |max: usize| move |s: &str| s.chars().count() <= max;
        assert_eq!(elide_middle("kep.jpg", fits(20)), "kep.jpg");
        let short = elide_middle("very-long-name-with-0123.jpg", fits(16));
        assert!(short.chars().count() <= 16, "{short}");
        assert!(short.contains('…') && short.ends_with(".jpg"), "{short}");
        assert!(short.starts_with("very"), "{short}");
        // no extension, and a width that fits almost nothing
        let tiny = elide_middle("abcdefghijklmnop", fits(5));
        assert!(tiny.chars().count() <= 5 && tiny.contains('…'), "{tiny}");
        assert!(elide_middle("abc", fits(1)).chars().count() <= 3);
    }

    #[test]
    fn tier_is_the_smallest_that_covers_the_tile() {
        assert_eq!(tier_for(96, 1.0), 192);
        assert_eq!(tier_for(96, 2.0), 192);
        assert_eq!(tier_for(100, 2.0), 384);
        assert_eq!(tier_for(160, 2.0), 384);
        assert_eq!(tier_for(384, 1.0), 384);
        assert_eq!(tier_for(192, 2.0), 384);
        assert_eq!(tier_for(193, 2.0), 768);
        assert_eq!(tier_for(384, 2.0), 768, "384 pt on a Retina screen");
        assert_eq!(tier_for(384, 3.0), 768, "nothing bigger: the largest tier");
        assert_eq!(tier_index(192), 0);
        assert_eq!(tier_index(384), 1);
        assert_eq!(tier_index(768), 2);
        assert_eq!(clamp_tile(10), MIN_TILE);
        assert_eq!(clamp_tile(999), MAX_TILE);
    }
}

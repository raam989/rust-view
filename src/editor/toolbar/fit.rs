//! Which controls fit into one row: a pure function of measured widths and priorities.

/// One control that wants a place in the row.
#[derive(Debug, Clone, Copy)]
pub(super) struct Item {
    pub width: f32,
    /// Higher stays longer.
    pub priority: u8,
}

/// The answer of [`fit`].
#[derive(Debug, PartialEq)]
pub(super) struct Fit {
    /// For each item: it is in the row (the others go to the More window).
    pub shown: Vec<bool>,
    /// The More button is needed.
    pub more: bool,
}

/// Chooses the items for `room` points with `gap` between them. If one has to be left out,
/// or `extra` is set (there is something that never fits a row), the More button of
/// `more_width` takes its place too. Items leave strictly by priority, the lowest first (of
/// equal ones the later), so a wider window only ever adds controls.
pub(super) fn fit(items: &[Item], room: f32, gap: f32, more_width: f32, extra: bool) -> Fit {
    let mut used: f32 = items.iter().map(|i| i.width + gap).sum();
    let mut shown = vec![true; items.len()];
    if !extra && used <= room {
        return Fit { shown, more: false };
    }
    let room = room - more_width - gap;
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| (items[i].priority, std::cmp::Reverse(i)));
    for i in order {
        if used <= room {
            break;
        }
        shown[i] = false;
        used -= items[i].width + gap;
    }
    Fit { shown, more: true }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> [Item; 4] {
        [(100.0, 9), (80.0, 2), (60.0, 5), (40.0, 2)]
            .map(|(width, priority)| Item { width, priority })
    }

    #[test]
    fn everything_fits_without_a_more_button() {
        // 280 of items and 4 gaps.
        let all = fit(&items(), 300.0, 5.0, 50.0, false);
        assert_eq!(all.shown, [true; 4]);
        assert!(!all.more);
    }

    #[test]
    fn the_lowest_priority_goes_first_and_the_later_of_equals() {
        let f = fit(&items(), 299.0, 5.0, 30.0, false);
        assert!(f.more);
        // 264 left for items: leaving out the last one (priority 2) is enough.
        assert_eq!(f.shown, [true, true, true, false]);
        assert_eq!(
            fit(&items(), 240.0, 5.0, 50.0, false).shown,
            [true, false, true, false]
        );
        assert_eq!(fit(&items(), 10.0, 5.0, 50.0, false).shown, [false; 4]);
    }

    #[test]
    fn something_extra_reserves_the_button_even_if_the_rest_fits() {
        let f = fit(&items(), 400.0, 5.0, 50.0, true);
        assert!(f.more && f.shown == [true; 4]);
        assert!(fit(&items(), 320.0, 5.0, 50.0, true).shown != [true; 4]);
    }

    #[test]
    fn a_wider_row_never_takes_a_control_away() {
        let mut before = 0;
        for room in 0..400 {
            let shown = fit(&items(), room as f32, 5.0, 50.0, false).shown;
            let count = shown.iter().filter(|&&s| s).count();
            assert!(count >= before, "{room}");
            before = count;
        }
        assert_eq!(before, 4);
    }
}

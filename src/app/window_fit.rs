//! Makes room for the editor: a small window grows when the editor opens, and goes back to
//! its old size when the editor closes (unless the user resized it meanwhile).

/// The editor needs at least this much (points) to show its tool panel expanded.
pub const EDITOR_SIZE: [f32; 2] = [1000.0, 700.0];
/// Free space left around a grown window (points); the top one covers the menu bar.
const MARGIN: f32 = 30.0;
const MARGIN_TOP: f32 = 40.0;

/// Wanted window geometry (inner size, outer top left corner).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub size: [f32; 2],
    pub pos: Option<[f32; 2]>,
}

/// The size and position the window should get for the editor, or None if it is fine.
/// `chrome` is outer minus inner size (title bar), `monitor` the screen size. The window
/// never shrinks, never grows past the screen, and is moved to stay fully on it. The
/// position is only touched when the window lies on the screen's own area (we know the
/// size of the monitor, not where it is, so other monitors are left alone).
pub fn fit_for_editor(
    inner: [f32; 2],
    pos: Option<[f32; 2]>,
    chrome: [f32; 2],
    monitor: [f32; 2],
) -> Option<Fit> {
    let room = [
        monitor[0] - 2.0 * MARGIN - chrome[0],
        monitor[1] - MARGIN - MARGIN_TOP - chrome[1],
    ];
    let size = [
        inner[0].max(EDITOR_SIZE[0].min(room[0])),
        inner[1].max(EDITOR_SIZE[1].min(room[1])),
    ];
    if size == inner {
        return None;
    }
    let pos = pos
        .filter(|p| p[0] >= -1.0 && p[1] >= -1.0 && p[0] < monitor[0] && p[1] < monitor[1])
        .map(|p| {
            let place = |v: f32, low: f32, outer: f32, screen: f32| {
                let high = (screen - outer - MARGIN).max(low);
                v.clamp(low, high)
            };
            [
                place(p[0], MARGIN, size[0] + chrome[0], monitor[0]),
                place(p[1], MARGIN_TOP, size[1] + chrome[1], monitor[1]),
            ]
        });
    Some(Fit { size, pos })
}

/// What to restore when the editor closes.
#[derive(Debug, Clone, Copy)]
pub struct Grown {
    pub before_size: [f32; 2],
    pub before_pos: Option<[f32; 2]>,
    /// The size the window really got (the system may adjust what we asked for).
    pub settled: Option<[f32; 2]>,
    pub last_seen: [f32; 2],
}

/// Restore only if the window still has the size the editor gave it.
pub fn untouched(now: [f32; 2], settled: Option<[f32; 2]>) -> bool {
    settled.is_some_and(|s| (now[0] - s[0]).abs() < 1.5 && (now[1] - s[1]).abs() < 1.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME: [f32; 2] = [0.0, 28.0];

    #[test]
    fn small_window_grows_to_the_editor_size_and_stays_on_screen() {
        let fit = fit_for_editor(
            [380.0, 430.0],
            Some([900.0, 600.0]),
            CHROME,
            [1920.0, 1080.0],
        )
        .unwrap();
        assert_eq!(fit.size, EDITOR_SIZE);
        let [x, y] = fit.pos.unwrap();
        assert!(
            x + 1000.0 <= 1920.0 && y + 700.0 + 28.0 <= 1080.0,
            "{fit:?}"
        );
        assert!(x >= 0.0 && y >= MARGIN_TOP);
    }

    #[test]
    fn big_enough_windows_are_left_alone_and_never_shrink() {
        assert_eq!(
            fit_for_editor([1100.0, 750.0], None, CHROME, [1920.0, 1080.0]),
            None
        );
        // wider than the editor wants, only too low: keeps the width
        let fit = fit_for_editor([1500.0, 400.0], None, CHROME, [1920.0, 1080.0]).unwrap();
        assert_eq!(fit.size, [1500.0, 700.0]);
        assert_eq!(fit.pos, None);
    }

    #[test]
    fn a_tiny_monitor_limits_the_growth() {
        let fit = fit_for_editor([380.0, 430.0], Some([0.0, 0.0]), CHROME, [800.0, 600.0]).unwrap();
        assert_eq!(fit.size, [740.0, 502.0]);
        let [x, y] = fit.pos.unwrap();
        assert!(x + 740.0 <= 800.0 && y + 530.0 <= 600.0, "{fit:?}");
    }

    #[test]
    fn restore_only_when_the_size_is_still_ours() {
        assert!(untouched([1000.0, 700.0], Some([1000.0, 700.5])));
        assert!(!untouched([1010.0, 700.0], Some([1000.0, 700.0])));
        assert!(!untouched([1000.0, 700.0], None));
    }
}

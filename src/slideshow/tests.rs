use std::time::Duration;

use super::playlist::{XorShift, shuffle};
use super::*;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn collect_round(p: &mut Playlist, n: usize) -> Vec<usize> {
    let mut v = vec![p.current().unwrap()];
    for _ in 1..n {
        v.push(p.next().unwrap());
    }
    v
}

#[test]
fn shuffle_keeps_every_item_once() {
    let mut rng = XorShift::new(42);
    let mut v: Vec<usize> = (0..100).collect();
    shuffle(&mut v, &mut rng);
    let mut sorted = v.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..100).collect::<Vec<_>>());
    assert_ne!(v, sorted);
}

#[test]
fn zero_seed_still_works() {
    let mut rng = XorShift::new(0);
    assert_ne!(rng.next_u64(), 0);
}

#[test]
fn sorted_forward_and_back() {
    let mut p = Playlist::new(4, 1, false, false, 1);
    assert_eq!(p.current(), Some(1));
    assert_eq!(p.peek_next(), Some(2));
    assert_eq!(p.next(), Some(2));
    assert_eq!(p.next(), Some(3));
    assert_eq!(p.peek_next(), None);
    assert_eq!(p.next(), None);
    assert_eq!(p.current(), Some(3));
    assert_eq!(p.prev(), Some(2));
    assert_eq!(p.prev(), Some(1));
    assert_eq!(p.prev(), Some(0));
    assert_eq!(p.prev(), None);
    assert_eq!(p.current(), Some(0));
}

#[test]
fn sorted_loops() {
    let mut p = Playlist::new(3, 2, false, true, 1);
    assert_eq!(p.peek_next(), Some(0));
    assert_eq!(p.next(), Some(0));
    assert_eq!(p.next(), Some(1));
    assert_eq!(p.prev(), Some(0));
    assert_eq!(p.prev(), Some(2));
}

#[test]
fn random_round_has_each_item_once_and_starts_at_start() {
    let mut p = Playlist::new(20, 7, true, false, 99);
    let round = collect_round(&mut p, 20);
    assert_eq!(round[0], 7);
    let mut sorted = round.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..20).collect::<Vec<_>>());
    assert_eq!(p.next(), None);
}

#[test]
fn random_rounds_do_not_repeat_at_the_boundary() {
    for seed in 1..200u64 {
        let mut p = Playlist::new(3, 0, true, true, seed);
        let mut last = collect_round(&mut p, 3);
        for _ in 0..5 {
            let peek = p.peek_next();
            let first = p.next().unwrap();
            assert_eq!(Some(first), peek, "peek must match next");
            assert_ne!(first, *last.last().unwrap(), "seed {seed}");
            let mut round = vec![first];
            round.push(p.next().unwrap());
            round.push(p.next().unwrap());
            let mut s = round.clone();
            s.sort_unstable();
            assert_eq!(s, vec![0, 1, 2]);
            last = round;
        }
    }
}

#[test]
fn single_item_playlist() {
    let mut p = Playlist::new(1, 0, true, true, 5);
    assert_eq!(p.next(), Some(0));
    let mut q = Playlist::new(1, 0, false, false, 5);
    assert_eq!(q.next(), None);
    let e = Playlist::new(0, 0, false, true, 5);
    assert_eq!(e.current(), None);
    assert_eq!(e.peek_next(), None);
}

#[test]
fn timer_counts_from_when_shown() {
    let mut t = Timer::new(ms(3000));
    assert!(t.is_waiting());
    assert!(!t.due(ms(100_000)));
    // Requested at 0, but the decode took 800 ms: counts from 800.
    t.image_shown(ms(800));
    assert_eq!(t.remaining(ms(800)), Some(ms(3000)));
    assert!(!t.due(ms(3799)));
    assert!(t.due(ms(3800)));
}

#[test]
fn timer_pause_resume_keeps_remaining() {
    let mut t = Timer::new(ms(3000));
    t.image_shown(ms(0));
    t.pause(ms(1000));
    assert!(t.is_paused());
    assert_eq!(t.remaining(ms(5000)), None);
    assert!(!t.due(ms(50_000)));
    t.resume(ms(10_000));
    assert_eq!(t.remaining(ms(10_000)), Some(ms(2000)));
    assert!(!t.due(ms(11_999)));
    assert!(t.due(ms(12_000)));
}

#[test]
fn timer_manual_step_while_paused_resets_but_stays_paused() {
    let mut t = Timer::new(ms(3000));
    t.image_shown(ms(0));
    t.pause(ms(2500));
    t.wait_for_image();
    // Waiting overrides the pause marker, so a step during a pause must re-pause:
    t.image_shown(ms(4000));
    t.pause(ms(4000));
    t.resume(ms(5000));
    assert_eq!(t.remaining(ms(5000)), Some(ms(3000)));
}

#[test]
fn timer_pause_while_waiting_is_ignored() {
    let mut t = Timer::new(ms(1000));
    t.pause(ms(10));
    assert!(t.is_waiting());
}

#[test]
fn options_sanitize() {
    let o = SlideshowOptions {
        interval: 1000.0,
        ..Default::default()
    };
    assert_eq!(o.sanitized().interval, 60.0);
    let o = SlideshowOptions {
        interval: f32::NAN,
        ..Default::default()
    };
    assert_eq!(o.sanitized().interval, 3.0);
    let o = SlideshowOptions {
        interval: 0.0,
        ..Default::default()
    };
    assert_eq!(o.interval_duration(), ms(500));
}

#[test]
fn options_defaults_roundtrip() {
    let o = SlideshowOptions::default();
    let s = serde_json::to_string(&o).unwrap();
    let back: SlideshowOptions = serde_json::from_str(&s).unwrap();
    assert_eq!(o, back);
    let partial: SlideshowOptions = serde_json::from_str(r#"{"interval":5.0}"#).unwrap();
    assert!(partial.looping && partial.fullscreen);
}

#[test]
fn pause_while_waiting_is_kept() {
    use super::timer::Timer;
    use std::time::Duration;
    let s = Duration::from_secs;
    let mut t = Timer::new(s(3));
    t.wait_for_image();
    t.pause(s(0));
    assert!(t.is_paused() && t.is_waiting());
    t.image_shown(s(1));
    assert!(t.is_paused() && !t.is_waiting());
    assert!(!t.due(s(10)));
    t.resume(s(10));
    assert!(!t.due(s(12)));
    assert!(t.due(s(13)));
    // Resume while still waiting: counts normally once shown.
    t.wait_for_image();
    t.pause(s(20));
    t.resume(s(21));
    assert!(!t.is_paused());
    t.image_shown(s(22));
    assert!(t.due(s(25)));
}

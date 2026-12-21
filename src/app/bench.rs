//! `--bench` (startup) and `--bench-paging N`: the measurement driver.

use std::path::PathBuf;
use std::time::Instant;

use eframe::egui;

use super::RustViewApp;
use crate::bench::Bench;
use crate::cache::Entry;

// ---------------------------------------------------------------------------
// --bench: startup and paging measurement
// ---------------------------------------------------------------------------

/// Measurement driver for `--bench` (startup) and `--bench-paging N`.
pub(super) struct BenchRun {
    bench: Bench,
    first_image_frame: Option<u32>,
    /// Paging: next page starts at this time; or a page is running since `started`.
    next_page_at: Option<Instant>,
    page: Option<(PathBuf, Instant, Option<u32>)>,
    pages_ms: Vec<f64>,
}

/// Pause between pages, like a user looking at the image (prefetching runs meanwhile).
const BENCH_PAGE_PAUSE_MS: u64 = 300;

impl BenchRun {
    pub(super) fn new(bench: Bench) -> Self {
        Self {
            bench,
            first_image_frame: None,
            next_page_at: None,
            page: None,
            pages_ms: Vec::new(),
        }
    }
}

impl RustViewApp {
    pub(super) fn bench_step(&mut self, ctx: &egui::Context, painted: Option<PathBuf>) {
        let frames = self.frames;
        let has_file = self.wanted.is_some();
        let failed = matches!(
            self.wanted.as_ref().and_then(|p| self.cache.get(p)),
            Some(Entry::Failed(_))
        );
        let Some(run) = self.bench.as_mut() else {
            return;
        };
        ctx.request_repaint();
        if frames == 1 {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }
        if frames == 1 {
            run.bench.mark("first_ui");
        }
        if frames == 2 {
            run.bench.mark("first_frame");
        }
        if !has_file || failed {
            if frames >= 2 {
                run.bench.report();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }

        // Startup: the frame after the first image was painted has it on screen.
        match run.first_image_frame {
            None => {
                if painted.is_some() {
                    run.first_image_frame = Some(frames);
                }
                return;
            }
            Some(f) if frames == f + 1 => {
                run.bench.mark("first_image_frame");
                if run.bench.paging == 0 {
                    run.bench.report();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                run.next_page_at =
                    Some(Instant::now() + std::time::Duration::from_millis(BENCH_PAGE_PAUSE_MS));
                return;
            }
            _ => {}
        }

        // Paging: measure from the key "press" until the frame after the new image was painted.
        if let Some((target, started, painted_frame)) = run.page.as_mut() {
            match painted_frame {
                None if painted.as_ref() == Some(target) => *painted_frame = Some(frames),
                Some(pf) if frames > *pf => {
                    run.pages_ms.push(started.elapsed().as_secs_f64() * 1000.0);
                    run.page = None;
                    if run.pages_ms.len() >= run.bench.paging {
                        let mut sorted = run.pages_ms.clone();
                        sorted.sort_by(f64::total_cmp);
                        run.bench.extra("paging_median", sorted[sorted.len() / 2]);
                        run.bench
                            .extra("paging_max", *sorted.last().unwrap_or(&0.0));
                        run.bench.report();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        run.next_page_at = Some(
                            Instant::now() + std::time::Duration::from_millis(BENCH_PAGE_PAUSE_MS),
                        );
                    }
                }
                _ => {}
            }
            return;
        }
        if run.next_page_at.is_some_and(|t| Instant::now() >= t) {
            run.next_page_at = None;
            let started = Instant::now();
            self.go(1, None);
            if let (Some(run), Some(target)) = (self.bench.as_mut(), self.wanted.clone()) {
                run.page = Some((target, started, None));
            }
        }
    }
}

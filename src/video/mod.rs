//! Video and audio playback with libmpv, drawn into the viewer like an image.
//!
//! libmpv is loaded on a background thread when the first video comes near (it takes
//! 30-300 ms), so images never wait for it.

pub mod controls;
pub mod mpv;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Rect};
use eframe::egui_glow;
use eframe::glow::{self, HasContext};

use mpv::{Event, Mpv, Renderer};

/// Largest side of the offscreen video frame (pixels).
const MAX_FRAME_SIDE: f32 = 8192.0;

/// What the player knows about the current file (from mpv's property events).
#[derive(Debug, Clone)]
pub struct Props {
    /// Playback position, seconds.
    pub time: f64,
    pub duration: Option<f64>,
    pub paused: bool,
    /// 0-100 (mpv allows more).
    pub volume: f64,
    pub muted: bool,
    /// Playback speed, 1.0 is normal. Every newly opened file starts at 1.0.
    pub speed: f64,
    /// Displayed video size (after rotation metadata); None for audio.
    pub size: Option<[usize; 2]>,
    /// The file is open and playing (or paused).
    pub loaded: bool,
    /// mpv could not play the file.
    pub error: Option<String>,
}

impl Default for Props {
    fn default() -> Self {
        Self {
            time: 0.0,
            duration: None,
            paused: false,
            volume: 0.0,
            muted: false,
            speed: 1.0,
            size: None,
            loaded: false,
            error: None,
        }
    }
}

/// GL objects of the player, used only on the GL thread (inside the paint callback).
struct GlState {
    renderer: Option<Renderer>,
    mpv: Arc<Mpv>,
    /// Creating the renderer failed: do not retry every frame.
    renderer_failed: bool,
    fbo: Option<glow::Framebuffer>,
    texture: Option<glow::Texture>,
    fbo_size: [i32; 2],
    /// A frame of the current file has been rendered (for `--screenshot`).
    has_frame: bool,
    /// A video to load as soon as the renderer exists.
    pending_load: Option<String>,
}

pub struct Player {
    mpv: Arc<Mpv>,
    gl: Arc<Mutex<GlState>>,
    pub props: Props,
    pub path: Option<PathBuf>,
    /// Video size before rotation (mpv's dwidth / dheight) and the rotation in degrees.
    raw_size: [usize; 2],
    rotate: i64,
}

enum State {
    NotLoaded,
    Loading(Receiver<Result<Mpv, String>>),
    Ready(Player),
    /// libmpv is missing or broken: show the install hint.
    Unavailable(String),
}

/// The video side of the app: loads mpv on demand and plays one file at a time.
pub struct Video {
    state: State,
    /// File asked for while mpv was still loading.
    pending: Option<PathBuf>,
}

impl Default for Video {
    fn default() -> Self {
        Self {
            state: State::NotLoaded,
            pending: None,
        }
    }
}

extern "C" fn wake_ui(_: *mut std::ffi::c_void) {
    crate::wake::wake();
}

impl Video {
    /// Starts loading libmpv in the background (does nothing if already done or started).
    pub fn ensure_loading(&mut self) {
        if !matches!(self.state, State::NotLoaded) {
            return;
        }
        let candidates = crate::platform::libmpv_candidates();
        if candidates.is_empty() || crate::platform::gl_proc_address().is_none() {
            self.state = State::Unavailable("video not supported on this system yet".into());
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let result = Mpv::load(&candidates, &OPTIONS);
            match &result {
                Ok(_) => log::info!(
                    "libmpv ready in {:.0} ms",
                    start.elapsed().as_secs_f64() * 1000.0
                ),
                Err(e) => log::warn!("libmpv not available: {e}"),
            }
            let _ = tx.send(result);
            crate::wake::wake();
        });
        self.state = State::Loading(rx);
    }

    /// Plays `path` (as soon as mpv is ready).
    pub fn play(&mut self, path: &Path) {
        self.ensure_loading();
        match &mut self.state {
            State::Ready(player) => player.open(path),
            _ => self.pending = Some(path.to_owned()),
        }
    }

    /// Stops playback (paging to an image): no sound keeps playing in the background.
    pub fn stop(&mut self) {
        self.pending = None;
        if let State::Ready(player) = &mut self.state
            && player.path.take().is_some()
        {
            let _ = player.mpv.command(&["stop"]);
            player.props = Props {
                volume: player.props.volume,
                muted: player.props.muted,
                ..Props::default()
            };
        }
    }

    /// Takes the loaded library and mpv's events. Call every frame.
    pub fn update(&mut self) {
        if let State::Loading(rx) = &self.state
            && let Ok(result) = rx.try_recv()
        {
            self.state = match result {
                Ok(mpv) => State::Ready(Player::new(mpv)),
                Err(e) => State::Unavailable(e),
            };
            if let (State::Ready(player), Some(path)) = (&mut self.state, self.pending.take()) {
                player.open(&path);
            }
        }
        if let State::Ready(player) = &mut self.state {
            player.handle_events();
        }
    }

    pub fn player(&self) -> Option<&Player> {
        match &self.state {
            State::Ready(p) => Some(p),
            _ => None,
        }
    }

    /// Why videos cannot be played, if they cannot.
    pub fn unavailable(&self) -> Option<&str> {
        match &self.state {
            State::Unavailable(e) => Some(e),
            _ => None,
        }
    }

    /// Frees the GL objects. Call with the GL context current (eframe's `on_exit`).
    pub fn shutdown(&mut self, gl: Option<&glow::Context>) {
        if let State::Ready(player) = &mut self.state {
            let mut st = player.gl.lock().unwrap_or_else(|e| e.into_inner());
            st.renderer = None;
            if let Some(gl) = gl {
                unsafe {
                    if let Some(f) = st.fbo.take() {
                        gl.delete_framebuffer(f);
                    }
                    if let Some(t) = st.texture.take() {
                        gl.delete_texture(t);
                    }
                }
            }
        }
        self.state = State::NotLoaded;
    }
}

/// mpv options, set before initialization.
const OPTIONS: [(&str, &str); 10] = [
    ("vo", "libmpv"),
    ("hwdec", "auto-safe"),
    // Stay on the last frame at the end instead of closing the file.
    ("keep-open", "yes"),
    ("idle", "yes"),
    ("config", "no"),
    ("input-default-bindings", "no"),
    ("osc", "no"),
    ("terminal", "no"),
    ("video-timing-offset", "0"),
    ("video-latency-hacks", "yes"),
];

/// What describes the file itself; reported again for every file.
const FILE_PROPERTIES: [(&str, std::ffi::c_int); 4] = [
    ("duration", mpv::FORMAT_DOUBLE),
    ("dwidth", mpv::FORMAT_INT64),
    ("dheight", mpv::FORMAT_INT64),
    ("video-params/rotate", mpv::FORMAT_INT64),
];

impl Player {
    fn new(mpv: Mpv) -> Self {
        let mpv = Arc::new(mpv);
        mpv.set_wakeup_callback(wake_ui);
        for (name, format) in [
            ("time-pos", mpv::FORMAT_DOUBLE),
            ("pause", mpv::FORMAT_FLAG),
            ("volume", mpv::FORMAT_DOUBLE),
            ("mute", mpv::FORMAT_FLAG),
            ("speed", mpv::FORMAT_DOUBLE),
        ] {
            mpv.observe(name, format);
        }
        mpv.observe_again(&FILE_PROPERTIES);
        let gl = Arc::new(Mutex::new(GlState {
            mpv: Arc::clone(&mpv),
            renderer: None,
            renderer_failed: false,
            fbo: None,
            texture: None,
            fbo_size: [0, 0],
            has_frame: false,
            pending_load: None,
        }));
        Self {
            mpv,
            gl,
            props: Props {
                volume: 100.0,
                ..Props::default()
            },
            path: None,
            raw_size: [0, 0],
            rotate: 0,
        }
    }

    fn open(&mut self, path: &Path) {
        log::info!("video: open {}", path.display());
        self.props = Props {
            volume: self.props.volume,
            muted: self.props.muted,
            ..Props::default()
        };
        self.gl.lock().unwrap_or_else(|e| e.into_inner()).has_frame = false;
        self.raw_size = [0, 0];
        self.rotate = 0;
        self.path = Some(path.to_owned());
        let path_str = path.to_string_lossy().into_owned();
        let audio = crate::media::kind(path) == Some(crate::media::Kind::Audio);
        let mut st = self.gl.lock().unwrap_or_else(|e| e.into_inner());
        if audio || st.renderer.is_some() || st.renderer_failed {
            st.pending_load = None;
            drop(st);
            if let Err(e) = load(&self.mpv, &path_str) {
                self.props.error = Some(e);
            }
        } else {
            st.pending_load = Some(path_str);
        }
    }

    fn handle_events(&mut self) {
        let mut size_changed = false;
        while let Some(event) = self.mpv.poll_event() {
            let p = &mut self.props;
            match event {
                Event::FileLoaded => {
                    p.loaded = true;
                    self.mpv.observe_again(&FILE_PROPERTIES);
                }
                Event::EndFile { error: Some(e) } => {
                    log::warn!("video: cannot play: {e}");
                    p.error = Some(e);
                }
                Event::EndFile { error: None } | Event::Shutdown => {}
                Event::Double(name, v) => match name.as_str() {
                    "time-pos" => p.time = v,
                    "duration" => p.duration = Some(v),
                    "volume" => p.volume = v,
                    "speed" => p.speed = v,
                    _ => {}
                },
                Event::Flag(name, v) => match name.as_str() {
                    "pause" => p.paused = v,
                    "mute" => p.muted = v,
                    _ => {}
                },
                Event::Int(name, v) => {
                    match name.as_str() {
                        "dwidth" => self.raw_size[0] = v.max(0) as usize,
                        "dheight" => self.raw_size[1] = v.max(0) as usize,
                        "video-params/rotate" => self.rotate = v,
                        _ => continue,
                    }
                    size_changed = true;
                }
                Event::Unset(name) => match name.as_str() {
                    "duration" => p.duration = None,
                    "dwidth" | "dheight" => {
                        self.raw_size = [0, 0];
                        size_changed = true;
                    }
                    _ => {}
                },
            }
        }
        if size_changed {
            self.props.size = upright_size(self.raw_size, self.rotate);
            log::info!("video: size {:?} (rotate {})", self.props.size, self.rotate);
        }
    }

    /// A frame of the current file has been drawn (the screenshot can be taken).
    pub fn has_frame(&self) -> bool {
        self.gl.lock().unwrap_or_else(|e| e.into_inner()).has_frame
    }

    pub fn toggle_pause(&self) {
        if self.props.paused
            && let Some(d) = self.props.duration
            && self.props.time >= d - 0.1
        {
            self.seek_to(0.0, true);
        }
        self.mpv.set_flag("pause", !self.props.paused);
    }

    /// Jumps by `seconds` (negative: back).
    pub fn seek_by(&self, seconds: f64) {
        let _ = self
            .mpv
            .command(&["seek", &seconds.to_string(), "relative"]);
    }

    /// Jumps to `seconds`. `exact`: frame exact (slower); else to the nearest keyframe.
    pub fn seek_to(&self, seconds: f64, exact: bool) {
        let mode = if exact {
            "absolute+exact"
        } else {
            "absolute+keyframes"
        };
        let _ = self.mpv.command(&["seek", &seconds.to_string(), mode]);
    }

    /// One frame forward (+1) or back (-1); pauses.
    pub fn step_frame(&self, delta: isize) {
        let cmd = if delta < 0 {
            "frame-back-step"
        } else {
            "frame-step"
        };
        let _ = self.mpv.command(&[cmd]);
    }

    pub fn set_volume(&self, volume: f64) {
        self.mpv.set_double("volume", volume.clamp(0.0, 100.0));
        if self.props.muted {
            self.mpv.set_flag("mute", false);
        }
    }

    pub fn toggle_mute(&self) {
        self.mpv.set_flag("mute", !self.props.muted);
    }

    /// Changes the tempo (mpv keeps the pitch of the sound).
    pub fn set_speed(&self, speed: f64) {
        self.mpv.set_double("speed", speed);
    }

    /// Draws the current video frame into `rect` (screen points), clipped to the painter.
    /// Without a known video size it only prepares mpv's renderer: mpv reports the size
    /// (and starts playing) only once it can render.
    pub fn paint(&self, painter: &egui::Painter, rect: Rect) {
        let size = self.props.size.map(|[w, h]| [w as f32, h as f32]);
        let gl_state = Arc::clone(&self.gl);
        let callback = egui_glow::CallbackFn::new(move |info, painter| {
            let mut st = gl_state.lock().unwrap_or_else(|e| e.into_inner());
            // SAFETY: called by egui_glow on the GL thread with the context current.
            unsafe { st.draw(painter, &info, size) };
        });
        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(callback),
        });
    }
}

/// Starts playing `path` (replacing the current file).
fn load(mpv: &Mpv, path: &str) -> Result<(), String> {
    log::info!("video: loadfile");
    mpv.set_double("speed", 1.0);
    mpv.command(&["loadfile", path, "replace"])?;
    mpv.set_flag("pause", false);
    Ok(())
}

/// The displayed size: mpv's dwidth / dheight are before rotation, so a phone video held
/// upright (rotate 90 or 270) swaps them. None while unknown.
fn upright_size([w, h]: [usize; 2], rotate: i64) -> Option<[usize; 2]> {
    if w == 0 || h == 0 {
        return None;
    }
    Some(if rotate.rem_euclid(180) == 90 {
        [h, w]
    } else {
        [w, h]
    })
}

impl GlState {
    /// Renders a new mpv frame if there is one, then copies it into the callback's rect.
    unsafe fn draw(
        &mut self,
        painter: &egui_glow::Painter,
        info: &egui::PaintCallbackInfo,
        video: Option<[f32; 2]>,
    ) {
        let gl = painter.gl();
        if self.renderer.is_none() && !self.renderer_failed {
            let Some(proc_address) = crate::platform::gl_proc_address() else {
                return;
            };
            match self.mpv.create_render_context(proc_address, wake_ui) {
                Ok(r) => {
                    log::info!("video: renderer ready");
                    self.renderer = Some(r);
                }
                Err(e) => {
                    log::warn!("video: {e}");
                    self.renderer_failed = true;
                }
            }
            if let Some(path) = self.pending_load.take()
                && let Err(e) = load(&self.mpv, &path)
            {
                log::warn!("video: {e}");
            }
        }
        let (Some(_), Some(video)) = (&self.renderer, video) else {
            return;
        };

        let target = info.viewport_in_pixels();
        let screen = info.screen_size_px.map(|v| v as f32);
        let scale = (target.width_px as f32 / video[0])
            .min(screen[0].max(screen[1]) / video[0].max(video[1]))
            .min(MAX_FRAME_SIDE / video[0].max(video[1]));
        let size = [
            (video[0] * scale).round().max(1.0) as i32,
            (video[1] * scale).round().max(1.0) as i32,
        ];

        let resized = size != self.fbo_size || self.fbo.is_none();
        if resized {
            unsafe { self.resize(gl, size) };
        }
        let Some(fbo) = self.fbo else {
            return;
        };
        if let Some(renderer) = &self.renderer
            && (renderer.has_new_frame() || resized)
        {
            renderer.render(fbo.0.get(), size[0], size[1]);
            if !self.has_frame {
                log::info!("video: first frame {}x{}", size[0], size[1]);
            }
            self.has_frame = true;
        }

        unsafe {
            let screen_fbo = painter.intermediate_fbo();
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, screen_fbo);
            let clip = info.clip_rect_in_pixels();
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(
                clip.left_px,
                clip.from_bottom_px,
                clip.width_px,
                clip.height_px,
            );
            gl.blit_framebuffer(
                0,
                0,
                size[0],
                size[1],
                target.left_px,
                target.from_bottom_px,
                target.left_px + target.width_px,
                target.from_bottom_px + target.height_px,
                glow::COLOR_BUFFER_BIT,
                glow::LINEAR,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, screen_fbo);
        }
    }

    /// (Re)creates the offscreen texture + framebuffer mpv renders into.
    unsafe fn resize(&mut self, gl: &glow::Context, size: [i32; 2]) {
        unsafe {
            if let Some(f) = self.fbo.take() {
                gl.delete_framebuffer(f);
            }
            if let Some(t) = self.texture.take() {
                gl.delete_texture(t);
            }
            let Ok(texture) = gl.create_texture() else {
                return;
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                size[0],
                size[1],
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            let Ok(fbo) = gl.create_framebuffer() else {
                gl.delete_texture(texture);
                return;
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.fbo = Some(fbo);
            self.texture = Some(texture);
            self.fbo_size = size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mpv::{Event, Mpv};
    use super::upright_size;
    use std::time::{Duration, Instant};

    /// Waits (up to 5 s) for an event matching `want`, returning it.
    fn wait_for(mpv: &Mpv, want: impl Fn(&Event) -> bool) -> Option<Event> {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            while let Some(e) = mpv.poll_event() {
                if want(&e) {
                    return Some(e);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn mpv_plays_seeks_and_pauses() {
        let candidates = crate::platform::libmpv_candidates();
        let options = [
            ("vo", "null"),
            ("ao", "null"),
            ("config", "no"),
            ("idle", "yes"),
            ("keep-open", "yes"),
        ];
        let Ok(mpv) = Mpv::load(&candidates, &options) else {
            eprintln!("libmpv not installed: test skipped");
            return;
        };
        let clip = crate::test_data().join("videok/klip.mp4");
        if !clip.exists() {
            eprintln!("missing {clip:?}: run make_test_images.py --only videok");
            return;
        }
        mpv.observe("duration", super::mpv::FORMAT_DOUBLE);
        mpv.observe("time-pos", super::mpv::FORMAT_DOUBLE);
        mpv.observe("pause", super::mpv::FORMAT_FLAG);
        mpv.observe("volume", super::mpv::FORMAT_DOUBLE);
        mpv.command(&["loadfile", &clip.to_string_lossy()]).unwrap();
        assert!(wait_for(&mpv, |e| *e == Event::FileLoaded).is_some());
        let duration = wait_for(
            &mpv,
            |e| matches!(e, Event::Double(n, _) if n == "duration"),
        );
        let Some(Event::Double(_, d)) = duration else {
            panic!("no duration")
        };
        assert!((d - 12.0).abs() < 0.2, "duration {d}");

        mpv.set_flag("pause", true);
        assert!(wait_for(&mpv, |e| *e == Event::Flag("pause".into(), true)).is_some());
        mpv.command(&["seek", "5", "absolute+exact"]).unwrap();
        let near_five = |e: &Event| matches!(e, Event::Double(n, t) if n == "time-pos" && (t - 5.0).abs() < 0.1);
        assert!(wait_for(&mpv, near_five).is_some(), "seek to 5 s");

        mpv.set_double("volume", 40.0);
        assert!(wait_for(&mpv, |e| *e == Event::Double("volume".into(), 40.0)).is_some());
    }

    /// Handles the player's events until `speed` is reported (up to 5 s).
    fn wait_for_speed(player: &mut super::Player, speed: f64) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            player.handle_events();
            if player.props.loaded && player.props.speed == speed {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn every_opened_file_starts_at_normal_speed() {
        let candidates = crate::platform::libmpv_candidates();
        let options = [
            ("vo", "null"),
            ("ao", "null"),
            ("config", "no"),
            ("idle", "yes"),
            ("keep-open", "yes"),
        ];
        let Ok(mpv) = Mpv::load(&candidates, &options) else {
            eprintln!("libmpv not installed: test skipped");
            return;
        };
        // An audio file loads without the video renderer (there is none in a test).
        let tone = crate::test_data().join("videok/hang.wav");
        if !tone.exists() {
            eprintln!("missing {tone:?}: run make_test_images.py --only videok");
            return;
        }
        let mut player = super::Player::new(mpv);
        assert_eq!(player.props.speed, 1.0);
        player.open(&tone);
        assert!(wait_for_speed(&mut player, 1.0), "first open");
        player.set_speed(2.0);
        assert!(wait_for_speed(&mut player, 2.0), "set");
        // The same file again: mpv would keep the 2x.
        player.open(&tone);
        assert_eq!(player.props.speed, 1.0);
        assert!(wait_for_speed(&mut player, 1.0), "reopen");
        // And mpv really is at 1x: a change is reported again.
        player.set_speed(0.5);
        assert!(wait_for_speed(&mut player, 0.5));
    }

    #[test]
    fn the_same_size_and_length_are_reported_for_every_file() {
        let options = [
            ("vo", "null"),
            ("ao", "null"),
            ("config", "no"),
            ("idle", "yes"),
            ("keep-open", "yes"),
        ];
        let Ok(mpv) = Mpv::load(&crate::platform::libmpv_candidates(), &options) else {
            eprintln!("libmpv not installed: test skipped");
            return;
        };
        let clip = crate::test_data().join("videok/klip.mp4");
        if !clip.exists() {
            eprintln!("missing {clip:?}: run make_test_images.py --only videok");
            return;
        }
        let mut player = super::Player::new(mpv);
        // There is no renderer here: open at once instead of waiting for one.
        player.gl.lock().unwrap().renderer_failed = true;
        for round in 1..=3 {
            player.open(&clip);
            assert_eq!(player.props.size, None);
            let end = Instant::now() + Duration::from_secs(5);
            while player.props.size.is_none() || player.props.duration.is_none() {
                assert!(
                    Instant::now() < end,
                    "round {round}: size {:?}, duration {:?}",
                    player.props.size,
                    player.props.duration
                );
                player.handle_events();
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn rotated_phone_video_stands_upright() {
        assert_eq!(upright_size([1920, 1080], 0), Some([1920, 1080]));
        assert_eq!(upright_size([1920, 1080], 90), Some([1080, 1920]));
        assert_eq!(upright_size([1920, 1080], 270), Some([1080, 1920]));
        assert_eq!(upright_size([1920, 1080], 180), Some([1920, 1080]));
        assert_eq!(upright_size([0, 1080], 0), None);
    }
}

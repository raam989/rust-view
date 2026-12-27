//! The drawing tools in use: mouse input, the live preview and the text box.
//!
//! While the mouse is down only the preview changes (drawn with the same code as the
//! final step, at screen resolution); on release the step goes to the editor.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, ColorImage, PointerButton, Pos2, Rect, Response, RichText, Stroke,
    TextureHandle, TextureOptions, pos2, vec2,
};
use resvg::tiny_skia::{self, Pixmap, Transform};

use super::Editor;
use super::icons::Icon;
use super::ops::Op;
use super::overlay::Mapping;
use super::paint::{PaintOp, Point, ShapeKind, Style};
use super::text::TextSpec;
use crate::i18n::t;
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintTool {
    Brush,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Text,
    Pixelate,
    Blur,
    Clone,
    Heal,
    Erase,
}

impl PaintTool {
    pub const ALL: [PaintTool; 11] = [
        PaintTool::Brush,
        PaintTool::Line,
        PaintTool::Arrow,
        PaintTool::Rect,
        PaintTool::Ellipse,
        PaintTool::Text,
        PaintTool::Pixelate,
        PaintTool::Blur,
        PaintTool::Clone,
        PaintTool::Heal,
        PaintTool::Erase,
    ];

    pub fn icon(self) -> Icon {
        match self {
            PaintTool::Brush => Icon::Brush,
            PaintTool::Line => Icon::Line,
            PaintTool::Arrow => Icon::Arrow,
            PaintTool::Rect => Icon::Rect,
            PaintTool::Ellipse => Icon::Ellipse,
            PaintTool::Text => Icon::Text,
            PaintTool::Pixelate => Icon::Pixelate,
            PaintTool::Blur => Icon::Blur,
            PaintTool::Clone => Icon::Clone,
            PaintTool::Heal => Icon::Heal,
            PaintTool::Erase => Icon::Erase,
        }
    }

    pub fn name_key(self) -> &'static str {
        match self {
            PaintTool::Brush => "edit.tool_brush",
            PaintTool::Line => "edit.tool_line",
            PaintTool::Arrow => "edit.tool_arrow",
            PaintTool::Rect => "edit.tool_rect",
            PaintTool::Ellipse => "edit.tool_ellipse",
            PaintTool::Text => "edit.tool_text",
            PaintTool::Pixelate => "edit.tool_pixelate",
            PaintTool::Blur => "edit.tool_blur",
            PaintTool::Clone => "edit.tool_clone",
            PaintTool::Heal => "edit.tool_heal",
            PaintTool::Erase => "edit.tool_erase",
        }
    }

    /// Paints along the mouse with a round brush (its size is shown as a circle).
    pub fn is_brush(self) -> bool {
        matches!(
            self,
            PaintTool::Brush | PaintTool::Clone | PaintTool::Heal | PaintTool::Erase
        )
    }

    /// Tools with a colour of their own: ⌥-click on the image picks it from there.
    pub fn has_color(self) -> bool {
        matches!(
            self,
            PaintTool::Brush
                | PaintTool::Line
                | PaintTool::Arrow
                | PaintTool::Rect
                | PaintTool::Ellipse
                | PaintTool::Text
        )
    }

    fn shape(self) -> Option<ShapeKind> {
        Some(match self {
            PaintTool::Line => ShapeKind::Line,
            PaintTool::Arrow => ShapeKind::Arrow,
            PaintTool::Rect => ShapeKind::Rect,
            PaintTool::Ellipse => ShapeKind::Ellipse,
            _ => return None,
        })
    }
}

/// The drawing tools' settings, for every image; saved in settings.json.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DrawSettings {
    pub color: [u8; 3],
    /// 0..1
    pub opacity: f32,
    /// Brush and line width, image pixels.
    pub width: f32,
    pub fill: bool,
    /// Brush size of clone stamp, healing and eraser.
    pub retouch_width: f32,
    /// Empty until the fonts are loaded (then the system's default).
    pub font: String,
    pub font_size: f32,
    pub bold: bool,
    pub text_background: bool,
    pub background: [u8; 3],
    /// Pixelate: square size; blur: radius (pixels).
    pub block: usize,
    pub blur: usize,
    /// Pixelate and blur act on a rectangle or on the ellipse inside it.
    pub region_shape: super::retouch::RegionShape,
    /// Recently used colours, newest first.
    pub recent: Vec<[u8; 3]>,
    /// The guide grid over the edited image (G); only on screen, never saved into the image.
    pub guide_grid: bool,
    /// The guide grid divides the image into this many parts each way (3, 4, 6 or 8).
    pub guide_parts: u8,
    /// The eyedropper is armed: the next click on the image picks a colour (not saved).
    #[serde(skip)]
    pub picking: bool,
}

impl Default for DrawSettings {
    fn default() -> Self {
        Self {
            color: [230, 40, 40],
            opacity: 1.0,
            width: 8.0,
            fill: false,
            retouch_width: 30.0,
            font: String::new(),
            font_size: 64.0,
            bold: false,
            text_background: false,
            background: [0, 0, 0],
            block: 16,
            blur: 12,
            region_shape: Default::default(),
            recent: Vec::new(),
            guide_grid: false,
            guide_parts: 4,
            picking: false,
        }
    }
}

impl DrawSettings {
    pub fn style(&self) -> Style {
        Style {
            color: self.color,
            opacity: self.opacity,
            width: self.width,
            fill: self.fill,
        }
    }

    pub fn text_spec(&self, text: &str) -> TextSpec {
        TextSpec {
            text: text.to_owned(),
            family: if self.font.is_empty() {
                crate::fonts::default_family()
            } else {
                self.font.clone()
            },
            size: self.font_size,
            bold: self.bold,
            color: self.color,
            opacity: self.opacity,
            background: self.text_background.then_some(self.background),
        }
    }

    /// Values from settings.json brought into their allowed ranges (the file may have
    /// been edited by hand).
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        let ok =
            |v: f32, lo: f32, hi: f32, def: f32| if v.is_finite() { v.clamp(lo, hi) } else { def };
        self.opacity = ok(self.opacity, 0.01, 1.0, d.opacity);
        self.width = ok(self.width, 1.0, 400.0, d.width);
        self.retouch_width = ok(self.retouch_width, 1.0, 400.0, d.retouch_width);
        self.font_size = ok(self.font_size, 4.0, 2000.0, d.font_size);
        self.block = self.block.clamp(2, 200);
        self.blur = self.blur.clamp(1, 200);
        self.recent.truncate(8);
        self
    }

    /// Puts `color` first in the recent list (at most 8).
    pub fn remember_color(&mut self, color: [u8; 3]) {
        self.recent.retain(|c| *c != color);
        self.recent.insert(0, color);
        self.recent.truncate(8);
    }

    /// Changes in these redraw the preview.
    fn fingerprint(&self) -> String {
        format!(
            "{:?}{}{}{}{}{}{}{}{:?}{}",
            self.color,
            self.opacity,
            self.width,
            self.fill,
            self.retouch_width,
            self.font,
            self.font_size,
            self.bold,
            self.background,
            self.text_background
        )
    }
}

/// Text being typed (not yet in the image).
pub struct TextDraft {
    /// Top left corner, image pixels.
    pub at: Point,
    pub text: String,
    /// Degrees clockwise around the middle of the frame.
    pub angle: f32,
    focus: bool,
    drag: Option<TextDrag>,
}

/// Moving or resizing the text frame with the mouse.
#[derive(Debug, Clone, Copy)]
enum TextDrag {
    /// `grab`: from the mouse to the text's corner.
    Move { grab: Point },
    /// The opposite corner stays put; the font size follows the distance to it.
    Resize {
        anchor: Point,
        start_at: Point,
        start_size: f32,
        start_dist: f32,
    },
    /// The rotation handle: the angle follows the pointer around the frame's middle.
    Rotate,
}

impl TextDraft {
    pub fn new(at: Point, text: &str) -> Self {
        Self {
            at,
            text: text.to_owned(),
            angle: 0.0,
            focus: true,
            drag: None,
        }
    }
}

/// Where the mouse is on the text frame.
enum TextHit {
    /// The rotation handle above the frame.
    Rotate,
    /// A corner handle; the opposite corner.
    Corner(Point),
    Inside,
    Outside,
}

/// Corner handle size on screen (points).
const HANDLE: f32 = 8.0;

fn text_hit(frame: Rect, p: Pos2, tolerance: f32) -> TextHit {
    for (corner, opposite) in [
        (frame.left_top(), frame.right_bottom()),
        (frame.right_top(), frame.left_bottom()),
        (frame.left_bottom(), frame.right_top()),
        (frame.right_bottom(), frame.left_top()),
    ] {
        if corner.distance(p) <= tolerance {
            return TextHit::Corner([opposite.x, opposite.y]);
        }
    }
    if frame.expand(tolerance * 0.5).contains(p) {
        TextHit::Inside
    } else {
        TextHit::Outside
    }
}

/// The point `p` (image pixels) as seen in the unturned frame: turned back by `angle`
/// around the frame's middle.
fn unturn(frame: Rect, angle: f32, p: Pos2) -> Pos2 {
    let c = frame.center();
    let [x, y] = super::effects::watermark::rotate_vec([p.x - c.x, p.y - c.y], -angle);
    pos2(c.x + x, c.y + y)
}

/// The rotation handle's place (image pixels): `gap` above the middle of the turned top edge.
fn rotate_handle(frame: Rect, angle: f32, gap: f32) -> Pos2 {
    let c = frame.center();
    let [x, y] = super::effects::watermark::rotate_vec([0.0, -(frame.height() / 2.0 + gap)], angle);
    pos2(c.x + x, c.y + y)
}

/// What is under `p` (image pixels) on the turned frame. `scale`: screen points per pixel.
fn turned_hit(frame: Rect, angle: f32, p: Pos2, scale: f32) -> TextHit {
    use super::effect_tool::{HANDLE_GAP, HANDLE_RADIUS};
    let handle = rotate_handle(frame, angle, HANDLE_GAP / scale);
    if handle.distance(p) * scale <= HANDLE_RADIUS + 4.0 {
        return TextHit::Rotate;
    }
    text_hit(frame, unturn(frame, angle, p), HANDLE / scale)
}

fn distance(a: Point, b: Point) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The preview texture and where it goes on screen.
struct Preview {
    texture: TextureHandle,
    rect: Rect,
    key: String,
}

/// Drawing in progress.
#[derive(Default)]
pub struct DrawState {
    stroke: Option<Vec<Point>>,
    shape: Option<(Point, Point)>,
    pub text: Option<TextDraft>,
    /// Clone stamp: the source picked with ⌥-click...
    clone_source: Option<Point>,
    /// ...and, from the first stroke on, the distance to it (the source moves along).
    clone_offset: Option<Point>,
    /// Changes with every draft change (redraws the preview).
    revision: u64,
    preview: Option<Preview>,
    /// The text frame (image pixels) and what it was computed from.
    text_frame: Option<(String, Rect)>,
}

impl DrawState {
    /// The frame around the text being typed, in image pixels (computed when the text,
    /// its place or the settings change).
    fn refresh_text_frame(&mut self, s: &DrawSettings) -> Option<Rect> {
        let Some(draft) = &self.text else {
            self.text_frame = None;
            return None;
        };
        let key = format!("{}|{:?}|{}", draft.text, draft.at, s.fingerprint());
        if let Some((k, r)) = &self.text_frame
            && *k == key
        {
            return Some(*r);
        }
        let [x, y] = draft.at;
        let frame = super::text::layout(&s.text_spec(&draft.text))
            .map(|l| {
                Rect::from_min_max(
                    pos2(x + l.bounds.left(), y + l.bounds.top()),
                    pos2(x + l.bounds.right(), y + l.bounds.bottom()),
                )
            })
            .unwrap_or_else(|| {
                Rect::from_min_size(pos2(x, y), vec2(s.font_size * 0.6, s.font_size * 1.15))
            });
        self.text_frame = Some((key, frame));
        Some(frame)
    }
}

impl DrawState {
    /// A stroke or shape is being dragged.
    pub fn dragging(&self) -> bool {
        self.stroke.is_some() || self.shape.is_some()
    }

    #[cfg(test)]
    pub fn set_clone_source(&mut self, at: Point) {
        self.clone_source = Some(at);
    }

    pub fn has_clone_source(&self) -> bool {
        self.clone_source.is_some()
    }

    /// Drops what is being drawn (Esc, tool change).
    pub fn cancel(&mut self) {
        self.stroke = None;
        self.shape = None;
        self.text = None;
        self.revision += 1;
    }

    /// The image got another size or geometry: everything tied to image positions goes
    /// (the draft, the clone source and its distance).
    pub fn reset_geometry(&mut self) {
        self.cancel();
        self.clone_source = None;
        self.clone_offset = None;
    }
}

/// Something the app should do or tell.
pub enum DrawEvent {
    Apply(Op),
    /// Clone stamp without a source: tell how to pick one.
    NoCloneSource,
}

fn point(p: Pos2) -> Point {
    [p.x, p.y]
}

/// Shift: lines at 45° steps, squares and circles.
fn constrain(kind: ShapeKind, from: Point, to: Point) -> Point {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    match kind {
        ShapeKind::Line | ShapeKind::Arrow => {
            let len = (dx * dx + dy * dy).sqrt();
            let step = std::f32::consts::FRAC_PI_4;
            let angle = (dy.atan2(dx) / step).round() * step;
            [from[0] + len * angle.cos(), from[1] + len * angle.sin()]
        }
        ShapeKind::Rect | ShapeKind::Ellipse => {
            let side = dx.abs().max(dy.abs());
            [from[0] + side * dx.signum(), from[1] + side * dy.signum()]
        }
    }
}

/// The step for the current drag, if any.
fn draft_op(state: &DrawState, tool: PaintTool, s: &DrawSettings) -> Option<PaintOp> {
    if let Some(points) = &state.stroke {
        let points = points.clone();
        let width = s.retouch_width;
        return Some(match tool {
            PaintTool::Brush => PaintOp::Brush {
                points,
                style: s.style(),
            },
            PaintTool::Clone => PaintOp::Clone {
                points,
                offset: state.clone_offset?,
                width,
            },
            PaintTool::Heal => PaintOp::Heal { points, width },
            PaintTool::Erase => PaintOp::Erase { points, width },
            _ => return None,
        });
    }
    if let (Some((from, to)), Some(kind)) = (state.shape, tool.shape()) {
        return Some(PaintOp::Shape {
            kind,
            from,
            to,
            style: s.style(),
        });
    }
    let draft = state.text.as_ref()?;
    (tool == PaintTool::Text).then(|| PaintOp::Text {
        at: draft.at,
        spec: s.text_spec(&draft.text),
        angle: draft.angle,
    })
}

/// The finished text as a step (None if empty).
pub fn take_text(editor: &mut Editor, s: &DrawSettings) -> Option<Op> {
    let draft = editor.draw.text.take()?;
    editor.draw.revision += 1;
    (!draft.text.trim().is_empty()).then(|| {
        Op::Paint(Arc::new(PaintOp::Text {
            at: draft.at,
            spec: s.text_spec(&draft.text),
            angle: draft.angle,
        }))
    })
}

/// What a click does with the text being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextClick {
    /// On the frame: keep typing.
    Focus,
    /// Outside, and nothing typed yet: the empty draft moves there.
    Move,
    /// Outside, with typed text: the text goes onto the image, a new draft starts.
    CommitAndNew,
    /// No draft yet: start one.
    New,
}

/// `typed`: Some(true) if a draft with text exists, Some(false) if it is empty, None
/// without a draft. Typed text is never thrown away: it is committed.
fn text_click(hit: TextHit, typed: Option<bool>) -> TextClick {
    match (hit, typed) {
        (_, None) => TextClick::New,
        (TextHit::Inside | TextHit::Corner(_) | TextHit::Rotate, Some(_)) => TextClick::Focus,
        (TextHit::Outside, Some(false)) => TextClick::Move,
        (TextHit::Outside, Some(true)) => TextClick::CommitAndNew,
    }
}

/// Left button on the image with a drawing tool.
pub fn input(
    ctx: &egui::Context,
    response: &Response,
    map: Mapping,
    editor: &mut Editor,
    tool: PaintTool,
    s: &mut DrawSettings,
    pan: bool,
) -> Vec<DrawEvent> {
    let mut events = Vec::new();
    if !editor.accepts_drawing() {
        return events;
    }
    let st = &mut editor.draw;
    let (pointer, origin, alt, shift, down) = ctx.input(|i| {
        (
            i.pointer.interact_pos(),
            i.pointer.press_origin(),
            i.modifiers.alt,
            i.modifiers.shift,
            i.pointer.primary_down(),
        )
    });
    let to_image = |p: Pos2| point(map.to_image(p));
    let started = !pan && response.drag_started_by(PointerButton::Primary);
    let clicked = !pan && response.clicked_by(PointerButton::Primary);
    let finished = response.drag_stopped() || !down;

    if tool == PaintTool::Text {
        let frame = st.refresh_text_frame(s);
        let angle = st.text.as_ref().map_or(0.0, |d| d.angle);
        let hit = |p: Pos2| match frame {
            Some(f) => turned_hit(f, angle, map.to_image(p), map.scale),
            None => TextHit::Outside,
        };
        if started
            && let Some(o) = origin
            && let Some(draft) = st.text.as_mut()
        {
            let press = to_image(o);
            draft.drag = match hit(o) {
                TextHit::Rotate => Some(TextDrag::Rotate),
                TextHit::Corner(anchor) => Some(TextDrag::Resize {
                    anchor: match frame {
                        Some(f) if draft.angle != 0.0 => [f.center().x, f.center().y],
                        _ => anchor,
                    },
                    start_at: draft.at,
                    start_size: s.font_size,
                    start_dist: distance(anchor, press).max(1.0),
                }),
                TextHit::Inside => Some(TextDrag::Move {
                    grab: [draft.at[0] - press[0], draft.at[1] - press[1]],
                }),
                TextHit::Outside => None,
            };
        }
        if let Some(draft) = st.text.as_mut()
            && let Some(drag) = draft.drag
        {
            if let Some(p) = pointer {
                let p = to_image(p);
                match drag {
                    TextDrag::Move { grab } => draft.at = [p[0] + grab[0], p[1] + grab[1]],
                    TextDrag::Resize {
                        anchor,
                        start_at,
                        start_size,
                        start_dist,
                    } => {
                        let k = (distance(anchor, p) / start_dist).max(0.01);
                        let size = (start_size * k).clamp(4.0, 2000.0);
                        let k = size / start_size;
                        s.font_size = size.round();
                        draft.at = [
                            anchor[0] + (start_at[0] - anchor[0]) * k,
                            anchor[1] + (start_at[1] - anchor[1]) * k,
                        ];
                    }
                    TextDrag::Rotate => {
                        if let Some(f) = frame {
                            let c = f.center();
                            let a = super::effects::watermark::angle_towards([c.x, c.y], p);
                            let step = if shift { 15.0 } else { 1.0 };
                            draft.angle =
                                super::effects::watermark::wrap_degrees((a / step).round() * step);
                        }
                    }
                }
                st.revision += 1;
            }
            if finished {
                draft.drag = None;
                draft.focus = true;
            }
            return events;
        }
        if clicked && let Some(p) = pointer {
            let at = to_image(p);
            let draft_text = st.text.as_ref().map(|d| !d.text.trim().is_empty());
            match (text_click(hit(p), draft_text), st.text.as_mut()) {
                (TextClick::Focus, Some(draft)) => draft.focus = true,
                (TextClick::Move, Some(draft)) => {
                    draft.at = at;
                    draft.focus = true;
                }
                (TextClick::CommitAndNew, Some(draft)) => {
                    events.push(DrawEvent::Apply(Op::Paint(Arc::new(PaintOp::Text {
                        at: draft.at,
                        spec: s.text_spec(&draft.text),
                        angle: draft.angle,
                    }))));
                    st.text = Some(TextDraft::new(at, ""));
                }
                _ => st.text = Some(TextDraft::new(at, "")),
            }
            st.revision += 1;
        }
        return events;
    }

    if let Some(kind) = tool.shape() {
        if started && let Some(o) = origin {
            let p = to_image(o);
            st.shape = Some((p, p));
        }
        if let Some((from, to)) = st.shape.as_mut()
            && let Some(p) = pointer
        {
            let target = to_image(p);
            let target = if shift {
                constrain(kind, *from, target)
            } else {
                target
            };
            if *to != target {
                *to = target;
                st.revision += 1;
            }
        }
        if st.shape.is_some() && finished {
            let (from, to) = st.shape.take().unwrap_or_default();
            st.revision += 1;
            let far = (to[0] - from[0]).abs().max((to[1] - from[1]).abs()) * map.scale >= 2.0;
            if far {
                events.push(DrawEvent::Apply(Op::Paint(Arc::new(PaintOp::Shape {
                    kind,
                    from,
                    to,
                    style: s.style(),
                }))));
            }
        }
        return events;
    }

    // Brush-like tools.
    if tool == PaintTool::Clone && alt && (clicked || started) {
        if let Some(p) = origin.or(pointer) {
            st.clone_source = Some(to_image(p));
            st.clone_offset = None;
            st.revision += 1;
        }
        return events;
    }
    let begin = |st: &mut DrawState, at: Point, events: &mut Vec<DrawEvent>| -> bool {
        if tool == PaintTool::Clone {
            let Some(source) = st.clone_source else {
                events.push(DrawEvent::NoCloneSource);
                return false;
            };
            if st.clone_offset.is_none() {
                st.clone_offset = Some([source[0] - at[0], source[1] - at[1]]);
            }
        }
        true
    };
    if started && let Some(o) = origin {
        let at = to_image(o);
        if begin(st, at, &mut events) {
            st.stroke = Some(vec![at]);
        }
    }
    if let Some(points) = st.stroke.as_mut()
        && let Some(p) = pointer
    {
        let at = to_image(p);
        let last = points.last().copied().unwrap_or(at);
        let moved = ((at[0] - last[0]).powi(2) + (at[1] - last[1]).powi(2)).sqrt() * map.scale;
        if moved >= 1.0 {
            points.push(at);
            st.revision += 1;
        }
    }
    let single = clicked && st.stroke.is_none();
    if single && let Some(p) = pointer {
        let at = to_image(p);
        if begin(st, at, &mut events) {
            st.stroke = Some(vec![at]);
        }
    }
    if st.stroke.is_some() && (finished || single) {
        if let Some(op) = draft_op(st, tool, s) {
            events.push(DrawEvent::Apply(Op::Paint(Arc::new(op))));
        }
        st.stroke = None;
        st.revision += 1;
    }
    events
}

/// Renders the preview of the drag and of the steps not yet in the image. Call once per
/// frame before painting.
pub fn update_preview(
    ctx: &egui::Context,
    editor: &mut Editor,
    map: Mapping,
    area: Rect,
    tool: PaintTool,
    s: &DrawSettings,
) {
    let mut ops: Vec<PaintOp> = editor
        .pending()
        .filter_map(|op| match op {
            Op::Paint(p) => Some((**p).clone()),
            _ => None,
        })
        .collect();
    ops.extend(draft_op(&editor.draw, tool, s));
    let st = &mut editor.draw;
    // The text may have changed in the text box: its frame follows.
    st.refresh_text_frame(s);
    if ops.is_empty() {
        st.preview = None;
        return;
    }
    let key = format!(
        "{}|{}|{:?}|{}|{}",
        st.revision,
        ops.len(),
        map.image_rect,
        map.scale,
        s.fingerprint()
    );
    if st.preview.as_ref().is_some_and(|p| p.key == key) {
        return;
    }
    let bounds = ops
        .iter()
        .filter_map(PaintOp::bounds)
        .map(|b| Rect::from_min_max(pos2(b.left(), b.top()), pos2(b.right(), b.bottom())))
        .reduce(|a, b| a.union(b));
    let screen = bounds
        .map(|b| map.to_screen(b).intersect(area).intersect(map.image_rect))
        .filter(|r| r.is_positive());
    let Some(screen) = screen else {
        st.preview = None;
        return;
    };
    let ppp = ctx.pixels_per_point();
    let (pw, ph) = (
        (screen.width() * ppp).ceil().max(1.0) as u32,
        (screen.height() * ppp).ceil().max(1.0) as u32,
    );
    let Some(mut pixmap) = Pixmap::new(pw, ph) else {
        return;
    };
    let k = map.scale * ppp;
    let t = Transform::from_row(
        k,
        0.0,
        0.0,
        k,
        (map.image_rect.min.x - screen.min.x) * ppp,
        (map.image_rect.min.y - screen.min.y) * ppp,
    );
    let mut tint = tiny_skia::Paint::default();
    tint.set_color_rgba8(255, 255, 255, 110);
    for op in &ops {
        match op {
            PaintOp::Brush { .. } | PaintOp::Shape { .. } | PaintOp::Text { .. } => {
                op.draw(&mut pixmap.as_mut(), t);
            }
            _ => {
                if let Some(mask) = op.mask(pw, ph, t) {
                    let full = tiny_skia::Rect::from_xywh(0.0, 0.0, pw as f32, ph as f32);
                    if let Some(full) = full {
                        pixmap.fill_rect(full, &tint, Transform::identity(), Some(&mask));
                    }
                }
            }
        }
    }
    let image = ColorImage::from_rgba_premultiplied([pw as usize, ph as usize], pixmap.data());
    let options = TextureOptions::LINEAR;
    match st.preview.as_mut() {
        Some(p) => {
            p.texture.set(image, options);
            p.rect = screen;
            p.key = key;
        }
        None => {
            st.preview = Some(Preview {
                texture: ctx.load_texture("draw-preview", image, options),
                rect: screen,
                key,
            });
        }
    }
}

/// Draws the preview, the brush circle and the clone source mark.
pub fn paint(
    ctx: &egui::Context,
    painter: &egui::Painter,
    editor: &Editor,
    map: Mapping,
    tool: PaintTool,
    s: &DrawSettings,
) {
    let st = &editor.draw;
    if let Some(p) = &st.preview {
        painter.image(
            p.texture.id(),
            p.rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    // The frame of the text being typed, with corner handles.
    if tool == PaintTool::Text
        && let Some(draft) = &st.text
        && let Some((_, frame)) = &st.text_frame
    {
        use super::effect_tool::{HANDLE_GAP, HANDLE_RADIUS};
        let angle = draft.angle;
        let to_screen = |p: Point| map.image_rect.min + vec2(p[0], p[1]) * map.scale;
        let r =
            tiny_skia::Rect::from_ltrb(frame.left(), frame.top(), frame.right(), frame.bottom());
        let corners: Vec<Pos2> = match r {
            Some(r) => super::paint::rotated_corners(r, angle)
                .map(to_screen)
                .to_vec(),
            None => Vec::new(),
        };
        let handle = rotate_handle(*frame, angle, HANDLE_GAP / map.scale);
        let handle = map.image_rect.min + handle.to_vec2() * map.scale;
        if corners.len() == 4 {
            let top_middle = corners[0].lerp(corners[1], 0.5);
            for (width, color) in [(3.0, Color32::from_black_alpha(120)), (1.0, Color32::WHITE)] {
                let stroke = Stroke::new(width, color);
                painter.add(egui::Shape::closed_line(corners.clone(), stroke));
                painter.line_segment([top_middle, handle], stroke);
            }
        }
        painter.circle(
            handle,
            HANDLE_RADIUS,
            Color32::WHITE,
            Stroke::new(1.5, Color32::from_black_alpha(160)),
        );
        for c in corners {
            let h = Rect::from_center_size(c, vec2(HANDLE, HANDLE));
            painter.rect_filled(h, 1.0, Color32::WHITE);
            painter.rect_stroke(
                h,
                1.0,
                Stroke::new(1.0, Color32::from_black_alpha(160)),
                egui::StrokeKind::Outside,
            );
        }
    }
    let hover = ctx.input(|i| i.pointer.hover_pos());
    let outline = |c: Pos2, r: f32| {
        painter.circle_stroke(c, r, Stroke::new(2.5, Color32::from_black_alpha(140)));
        painter.circle_stroke(c, r, Stroke::new(1.0, Color32::WHITE));
    };
    if let Some(h) = hover.filter(|h| painter.clip_rect().contains(*h)) {
        if tool.is_brush() {
            let width = if tool == PaintTool::Brush {
                s.width
            } else {
                s.retouch_width
            };
            outline(h, (width * map.scale / 2.0).max(2.0));
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        } else if tool == PaintTool::Text {
            let angle = st.text.as_ref().map_or(0.0, |d| d.angle);
            let icon = match st
                .text_frame
                .as_ref()
                .map(|(_, f)| (f, turned_hit(*f, angle, map.to_image(h), map.scale)))
            {
                Some((_, TextHit::Rotate)) => egui::CursorIcon::Grab,
                Some((f, TextHit::Corner(o))) => {
                    let p = unturn(*f, angle, map.to_image(h));
                    if (p.x < o[0]) == (p.y < o[1]) {
                        egui::CursorIcon::ResizeNwSe
                    } else {
                        egui::CursorIcon::ResizeNeSw
                    }
                }
                Some((_, TextHit::Inside)) => egui::CursorIcon::Move,
                _ => egui::CursorIcon::Text,
            };
            ctx.set_cursor_icon(icon);
        } else {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        // Clone stamp: where it copies from.
        if tool == PaintTool::Clone {
            let source = match (st.clone_offset, st.clone_source) {
                (Some(o), _) => {
                    let p = map.to_image(h);
                    Some(pos2(p.x + o[0], p.y + o[1]))
                }
                (None, Some(src)) => Some(pos2(src[0], src[1])),
                _ => None,
            };
            if let Some(src) = source {
                let c = map.image_rect.min + src.to_vec2() * map.scale;
                let arm = 7.0;
                for (a, b) in [
                    (c - vec2(arm, 0.0), c + vec2(arm, 0.0)),
                    (c - vec2(0.0, arm), c + vec2(0.0, arm)),
                ] {
                    painter.line_segment([a, b], Stroke::new(3.0, Color32::from_black_alpha(140)));
                    painter.line_segment([a, b], Stroke::new(1.0, Color32::WHITE));
                }
                outline(c, (s.retouch_width * map.scale / 2.0).max(2.0));
            }
        }
    }
}

/// What happened in the text box.
pub enum TextAnswer {
    Typing,
    Apply,
    Cancel,
}

/// The box where the text is typed, next to where it goes.
pub fn text_ui(
    ctx: &egui::Context,
    editor: &mut Editor,
    map: Mapping,
    area: Rect,
    s: &DrawSettings,
    palette: &Palette,
) -> TextAnswer {
    let st = &mut editor.draw;
    let Some(draft) = st.text.as_mut() else {
        return TextAnswer::Typing;
    };
    let mut answer = TextAnswer::Typing;
    let mut corner = map.image_rect.min + vec2(draft.at[0], draft.at[1]) * map.scale;
    let lines = draft.text.lines().count().max(1) as f32;
    let mut below = corner.y + s.font_size * 1.25 * lines * map.scale + 12.0;
    if let Some((_, frame)) = &st.text_frame
        && let Some(r) =
            tiny_skia::Rect::from_ltrb(frame.left(), frame.top(), frame.right(), frame.bottom())
    {
        let corners = super::paint::rotated_corners(r, draft.angle);
        let left = corners.iter().map(|c| c[0]).fold(f32::INFINITY, f32::min);
        let bottom = corners
            .iter()
            .map(|c| c[1])
            .fold(f32::NEG_INFINITY, f32::max);
        corner.x = map.image_rect.min.x + left * map.scale;
        below = map.image_rect.min.y + bottom * map.scale + 12.0;
    }
    let pos = pos2(
        corner.x.clamp(
            area.left() + 4.0,
            (area.right() - 300.0).max(area.left() + 4.0),
        ),
        below.clamp(
            area.top() + 4.0,
            (area.bottom() - 120.0).max(area.top() + 4.0),
        ),
    );
    let mut changed = false;
    egui::Area::new(egui::Id::unique("text_draft"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                let edit = egui::TextEdit::multiline(&mut draft.text)
                    .desired_rows(2)
                    .desired_width(280.0)
                    .hint_text(t("edit.text_placeholder"));
                let response = ui.add(edit);
                if draft.focus {
                    response.request_focus();
                    draft.focus = false;
                }
                changed |= response.changed();
                let apply_key =
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
                ui.horizontal(|ui| {
                    let apply =
                        egui::Button::new(RichText::new(t("edit.apply")).color(palette.accent_fg))
                            .fill(palette.accent);
                    let shortcut = ctx.format_shortcut(&egui::KeyboardShortcut::new(
                        egui::Modifiers::COMMAND,
                        egui::Key::Enter,
                    ));
                    if ui.add(apply).on_hover_text(shortcut).clicked() || apply_key {
                        answer = TextAnswer::Apply;
                    }
                    if ui.button(t("files.cancel")).clicked() {
                        answer = TextAnswer::Cancel;
                    }
                });
            });
        });
    if changed {
        st.revision += 1;
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_outside_never_drops_typed_text() {
        assert_eq!(
            text_click(TextHit::Outside, Some(true)),
            TextClick::CommitAndNew
        );
        assert_eq!(text_click(TextHit::Outside, Some(false)), TextClick::Move);
        assert_eq!(text_click(TextHit::Inside, Some(true)), TextClick::Focus);
        assert_eq!(
            text_click(TextHit::Corner([0.0, 0.0]), Some(false)),
            TextClick::Focus
        );
        assert_eq!(text_click(TextHit::Outside, None), TextClick::New);
    }

    #[test]
    fn shift_snaps_lines_and_squares() {
        let p = constrain(ShapeKind::Line, [0.0, 0.0], [10.0, 1.0]);
        assert!((p[1]).abs() < 1e-4 && (p[0] - 101f32.sqrt()).abs() < 1e-3);
        let p = constrain(ShapeKind::Arrow, [0.0, 0.0], [10.0, 9.0]);
        assert!((p[0] - p[1]).abs() < 1e-3, "45°");
        assert_eq!(
            constrain(ShapeKind::Rect, [0.0, 0.0], [10.0, -4.0]),
            [10.0, -10.0]
        );
    }

    #[test]
    fn turned_frame_hits_the_handle_and_turned_corners() {
        let f = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 40.0));
        // Unturned: the handle is above the middle of the top edge (gap 26 at scale 1).
        assert!(matches!(
            turned_hit(f, 0.0, pos2(50.0, -26.0), 1.0),
            TextHit::Rotate
        ));
        // Turned by 90°: the handle is to the right of the middle.
        let h = rotate_handle(f, 90.0, 26.0);
        assert!((h.x - (50.0 + 20.0 + 26.0)).abs() < 1e-3 && (h.y - 20.0).abs() < 1e-3);
        assert!(matches!(turned_hit(f, 90.0, h, 1.0), TextHit::Rotate));
        // The turned top left corner (90°: right top on screen) is still a corner.
        let corner = pos2(50.0 + 20.0, 20.0 - 50.0);
        assert!(matches!(
            turned_hit(f, 90.0, corner, 1.0),
            TextHit::Corner(_)
        ));
        // The middle is inside at any angle; a point outside the turned frame is outside.
        assert!(matches!(
            turned_hit(f, 45.0, pos2(50.0, 20.0), 1.0),
            TextHit::Inside
        ));
        assert!(matches!(
            turned_hit(f, 90.0, pos2(50.0, 90.0), 1.0),
            TextHit::Outside
        ));
    }

    #[test]
    fn text_frame_hits_corners_inside_and_outside() {
        let f = Rect::from_min_max(pos2(10.0, 10.0), pos2(110.0, 50.0));
        assert!(matches!(
            text_hit(f, pos2(111.0, 51.0), 4.0),
            TextHit::Corner([10.0, 10.0])
        ));
        assert!(matches!(
            text_hit(f, pos2(9.0, 50.0), 4.0),
            TextHit::Corner([110.0, 10.0])
        ));
        assert!(matches!(
            text_hit(f, pos2(60.0, 30.0), 4.0),
            TextHit::Inside
        ));
        assert!(matches!(
            text_hit(f, pos2(200.0, 30.0), 4.0),
            TextHit::Outside
        ));
    }

    #[test]
    fn recent_colours_are_unique_newest_first() {
        let mut s = DrawSettings::default();
        for c in [[1, 0, 0], [2, 0, 0], [1, 0, 0]] {
            s.remember_color(c);
        }
        assert_eq!(s.recent, vec![[1, 0, 0], [2, 0, 0]]);
    }
}

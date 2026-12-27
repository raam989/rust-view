//! The editor's icons, drawn in code with one colour: no font glyphs or emoji, so they look
//! the same everywhere and follow the theme.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// Side of the square an icon is designed for, in points.
pub const SIZE: f32 = 16.0;

/// Line width, in points.
const LINE: f32 = 1.5;

/// Everything that can be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Crop,
    Brush,
    Line,
    Arrow,
    /// Also the landscape crop direction and the rectangular selection shape.
    Rect,
    /// The portrait crop direction.
    Portrait,
    Ellipse,
    Text,
    Pixelate,
    Blur,
    Clone,
    Heal,
    Erase,
    Undo,
    Redo,
    TurnLeft,
    TurnRight,
    FlipH,
    FlipV,
    Settings,
    Help,
    Collapse,
    Expand,
    Eyedropper,
    /// Set the sliders of an effect back.
    Reset,
    /// Move the tool panel to the top.
    PanelTop,
    /// Move the tool panel to the left.
    PanelLeft,
    /// The arrow that opens a small menu.
    ChevronDown,
    /// The straighten tool: a tilted picture and the level.
    Straighten,
    /// The resize window: a small picture growing.
    Resize,
    /// The guide grid.
    Grid,
    /// A funnel: the pictures are filtered.
    Filter,
    /// A closed chain: the two compared sides move together.
    Link,
    /// The chain apart: they move separately.
    Unlink,
    /// The menu of what a narrow row has no room for.
    More,
    /// A favourite.
    Star,
    /// Marked for the Trash.
    Trash,
}

/// Draws `icon` in the middle of `rect`, scaled to its shorter side.
pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    painter.extend(shapes(rect, icon, color, painter.pixels_per_point()));
}

/// Collects the shapes of one icon. Coordinates are in the `SIZE` square around its centre,
/// snapped to the screen's pixels so that straight lines stay sharp.
struct Pen {
    center: Pos2,
    scale: f32,
    pixels_per_point: f32,
    /// Line width in whole pixels.
    width_px: f32,
    color: Color32,
    shapes: Vec<Shape>,
}

impl Pen {
    fn at(&self, [x, y]: [f32; 2]) -> Pos2 {
        let p = self.center + vec2(x, y) * self.scale;
        let snap = |v: f32| {
            let px = v * self.pixels_per_point;
            let px = if self.width_px % 2.0 == 1.0 {
                px.floor() + 0.5
            } else {
                px.round()
            };
            px / self.pixels_per_point
        };
        pos2(snap(p.x), snap(p.y))
    }

    /// A point of a curve: only the icon's centre is snapped, snapping every point would
    /// make the curve jagged.
    fn smooth(&self, [x, y]: [f32; 2]) -> Pos2 {
        self.at([0.0, 0.0]) + vec2(x, y) * self.scale
    }

    fn stroke(&self) -> Stroke {
        Stroke::new(self.width_px / self.pixels_per_point, self.color)
    }

    fn points(&self, points: &[[f32; 2]]) -> Vec<Pos2> {
        points.iter().map(|&p| self.at(p)).collect()
    }

    fn line(&mut self, points: &[[f32; 2]]) {
        let shape = Shape::line(self.points(points), self.stroke());
        self.shapes.push(shape);
    }

    fn outline(&mut self, points: &[[f32; 2]]) {
        let shape = Shape::closed_line(self.points(points), self.stroke());
        self.shapes.push(shape);
    }

    fn curve(&mut self, points: &[[f32; 2]]) {
        let points = points.iter().map(|&p| self.smooth(p)).collect();
        self.shapes.push(Shape::line(points, self.stroke()));
    }

    fn closed_curve(&mut self, points: &[[f32; 2]]) {
        let points = points.iter().map(|&p| self.smooth(p)).collect();
        self.shapes.push(Shape::closed_line(points, self.stroke()));
    }

    /// A filled convex polygon; its edges lie on pixel borders.
    fn solid(&mut self, points: &[[f32; 2]]) {
        let points = points
            .iter()
            .map(|&[x, y]| {
                let p = self.center + vec2(x, y) * self.scale;
                let snap = |v: f32| (v * self.pixels_per_point).round() / self.pixels_per_point;
                pos2(snap(p.x), snap(p.y))
            })
            .collect();
        let shape = Shape::convex_polygon(points, self.color, Stroke::NONE);
        self.shapes.push(shape);
    }

    /// A polygon that is filled or not, with the same line around it, so a filled and an
    /// open one look the same size.
    fn shape(&mut self, points: &[[f32; 2]], filled: bool) {
        let fill = if filled {
            self.color
        } else {
            Color32::TRANSPARENT
        };
        let shape = Shape::convex_polygon(self.points(points), fill, self.stroke());
        self.shapes.push(shape);
    }

    fn dot(&mut self, at: [f32; 2], radius: f32) {
        let shape = Shape::circle_filled(self.at(at), radius * self.scale, self.color);
        self.shapes.push(shape);
    }

    /// The filled five-pointed star: a fan of triangles around its middle (the shape is
    /// not convex), with a line around it that smooths the edges.
    fn star(&mut self, [cx, cy]: [f32; 2], outer: f32, inner: f32) {
        let tips: Vec<Pos2> = (0..10)
            .map(|i| {
                let a = -FRAC_PI_2 + i as f32 * PI / 5.0;
                let r = if i % 2 == 0 { outer } else { inner };
                self.smooth([cx + r * a.cos(), cy + r * a.sin()])
            })
            .collect();
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(self.smooth([cx, cy]), self.color);
        for &p in &tips {
            mesh.colored_vertex(p, self.color);
        }
        for i in 0..10 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 10);
        }
        self.shapes.push(Shape::mesh(mesh));
        // A thin line: a full one would spike out at the tips.
        let edge = Stroke::new(1.0 / self.pixels_per_point, self.color);
        self.shapes.push(Shape::closed_line(tips, edge));
    }

    fn ellipse(&mut self, center: [f32; 2], rx: f32, ry: f32) {
        let points = arc(center, rx, ry, 0.0, TAU);
        self.closed_curve(&points[..points.len() - 1]);
    }
}

/// The outline of one chain link: a stadium shape along the rising diagonal, its middle
/// `along` it from the icon's centre.
fn chain_link(along: f32) -> Vec<[f32; 2]> {
    const HALF: f32 = 1.8;
    const RADIUS: f32 = 2.5;
    let mut points = arc([along + HALF, 0.0], RADIUS, RADIUS, -FRAC_PI_2, FRAC_PI_2);
    points.extend(arc(
        [along - HALF, 0.0],
        RADIUS,
        RADIUS,
        FRAC_PI_2,
        3.0 * FRAC_PI_2,
    ));
    let turn = std::f32::consts::FRAC_1_SQRT_2;
    points
        .into_iter()
        .map(|[x, y]| [(x + y) * turn, (y - x) * turn])
        .collect()
}

/// Points of an elliptical arc; angles in radians, clockwise on screen from the right.
fn arc([cx, cy]: [f32; 2], rx: f32, ry: f32, from: f32, to: f32) -> Vec<[f32; 2]> {
    const STEPS: usize = 24;
    (0..=STEPS)
        .map(|i| {
            let a = from + (to - from) * i as f32 / STEPS as f32;
            [cx + rx * a.cos(), cy + ry * a.sin()]
        })
        .collect()
}

/// The shapes of `icon` in the middle of `rect`.
fn shapes(rect: Rect, icon: Icon, color: Color32, pixels_per_point: f32) -> Vec<Shape> {
    let mut p = Pen {
        center: rect.center(),
        scale: rect.width().min(rect.height()) / SIZE,
        pixels_per_point,
        width_px: (LINE * pixels_per_point).round().max(1.0),
        color,
        shapes: Vec::new(),
    };
    match icon {
        Icon::Crop => {
            p.line(&[[-4.0, -7.0], [-4.0, 4.0], [7.0, 4.0]]);
            p.line(&[[-7.0, -4.0], [4.0, -4.0], [4.0, 7.0]]);
        }
        // A pencil.
        Icon::Brush => {
            p.outline(&[
                [-6.5, 6.5],
                [-5.5, 2.0],
                [3.0, -6.5],
                [6.5, -3.0],
                [-2.0, 5.5],
            ]);
            p.line(&[[0.5, -4.0], [4.0, -0.5]]);
        }
        // Handles at both ends tell it apart from the arrow.
        Icon::Line => {
            p.line(&[[-4.5, 4.5], [4.5, -4.5]]);
            p.dot([-5.0, 5.0], 2.0);
            p.dot([5.0, -5.0], 2.0);
        }
        Icon::Arrow => {
            p.line(&[[-6.0, 6.0], [5.0, -5.0]]);
            p.line(&[[-1.0, -6.0], [6.0, -6.0], [6.0, 1.0]]);
        }
        Icon::Rect => p.outline(&[[-7.0, -5.0], [7.0, -5.0], [7.0, 5.0], [-7.0, 5.0]]),
        Icon::Portrait => p.outline(&[[-5.0, -7.0], [5.0, -7.0], [5.0, 7.0], [-5.0, 7.0]]),
        Icon::Ellipse => p.ellipse([0.0, 0.0], 7.0, 6.0),
        Icon::Text => {
            p.line(&[[-6.0, -3.5], [-6.0, -6.0], [6.0, -6.0], [6.0, -3.5]]);
            p.line(&[[0.0, -6.0], [0.0, 6.5]]);
            p.line(&[[-2.5, 6.5], [2.5, 6.5]]);
        }
        // A mosaic: a checkerboard of solid squares.
        Icon::Pixelate => {
            for (col, row) in [(0, 0), (2, 0), (1, 1), (0, 2), (2, 2)] {
                let x = -7.0 + col as f32 * 14.0 / 3.0;
                let y = -7.0 + row as f32 * 14.0 / 3.0;
                let s = 14.0 / 3.0;
                p.solid(&[[x, y], [x + s, y], [x + s, y + s], [x, y + s]]);
            }
        }
        // A drop of water.
        Icon::Blur => {
            let mut points = vec![[0.0, -7.0]];
            points.extend(arc([0.0, 1.5], 5.5, 5.5, -0.18 * PI, 1.18 * PI));
            p.closed_curve(&points);
        }
        // A rubber stamp.
        Icon::Clone => {
            p.ellipse([0.0, -4.5], 2.5, 2.5);
            p.line(&[[-1.5, -2.5], [-1.5, 1.0]]);
            p.line(&[[1.5, -2.5], [1.5, 1.0]]);
            p.outline(&[[-6.0, 1.0], [6.0, 1.0], [6.0, 4.0], [-6.0, 4.0]]);
            p.line(&[[-6.0, 7.0], [6.0, 7.0]]);
        }
        // A plaster, lying diagonally.
        Icon::Heal => {
            let tilt = |[u, v]: [f32; 2]| {
                let k = std::f32::consts::FRAC_1_SQRT_2;
                [(u + v) * k, (v - u) * k]
            };
            let (half, r) = (5.0, 3.5);
            let mut body = arc([half, 0.0], r, r, -FRAC_PI_2, FRAC_PI_2);
            body.extend(arc([-half, 0.0], r, r, FRAC_PI_2, 3.0 * FRAC_PI_2));
            let body: Vec<_> = body.into_iter().map(tilt).collect();
            p.closed_curve(&body);
            p.line(&[tilt([-3.0, -r]), tilt([-3.0, r])]);
            p.line(&[tilt([3.0, -r]), tilt([3.0, r])]);
            p.dot([0.0, 0.0], 1.2);
        }
        // An eraser block over the line it has cleared.
        Icon::Erase => {
            p.outline(&[
                [1.0, -6.5],
                [6.5, -1.0],
                [0.0, 5.5],
                [-3.5, 5.5],
                [-6.5, 2.5],
                [-6.5, 1.0],
            ]);
            p.line(&[[-3.0, -2.5], [2.5, 3.0]]);
            p.line(&[[0.0, 7.0], [7.0, 7.0]]);
        }
        Icon::Undo | Icon::Redo => {
            let m = if icon == Icon::Undo { 1.0 } else { -1.0 };
            p.line(&[[-2.5 * m, -7.0], [-6.5 * m, -3.0], [-2.5 * m, 1.0]]);
            let mut tail = vec![[-6.5 * m, -3.0]];
            let bend = arc([1.5, 1.75], 4.75, 4.75, -FRAC_PI_2, FRAC_PI_2);
            tail.extend(bend.into_iter().map(|[x, y]| [x * m, y]));
            tail.push([-3.0 * m, 6.5]);
            p.curve(&tail);
        }
        // An arrow going over a picture.
        Icon::TurnLeft | Icon::TurnRight => {
            let m = if icon == Icon::TurnRight { 1.0 } else { -1.0 };
            p.outline(&[
                [-4.0 * m, 2.0],
                [2.0 * m, 2.0],
                [2.0 * m, 7.0],
                [-4.0 * m, 7.0],
            ]);
            let over = arc([0.0, -1.5], 4.75, 4.75, PI, TAU);
            let over: Vec<_> = over.into_iter().map(|[x, y]| [x * m, y]).collect();
            p.curve(&over);
            p.solid(&[[2.0 * m, -2.0], [7.0 * m, -2.0], [4.5 * m, 2.0]]);
        }
        // Two mirrored triangles around a dashed axis.
        Icon::FlipH | Icon::FlipV => {
            let turn = |[x, y]: [f32; 2]| {
                if icon == Icon::FlipH { [x, y] } else { [y, x] }
            };
            p.shape(
                &[
                    turn([-4.25, -5.5]),
                    turn([-3.0, -5.5]),
                    turn([-3.0, 5.5]),
                    turn([-7.0, 5.5]),
                ],
                true,
            );
            p.shape(
                &[
                    turn([3.0, -5.5]),
                    turn([4.25, -5.5]),
                    turn([7.0, 5.5]),
                    turn([3.0, 5.5]),
                ],
                false,
            );
            for y in [-7.0, -1.5, 4.0] {
                p.line(&[turn([0.0, y]), turn([0.0, y + 3.0])]);
            }
        }
        // A gear: a ring with eight short, wide teeth, which stays open even at 1x.
        Icon::Settings => {
            p.ellipse([0.0, 0.0], 4.25, 4.25);
            let tooth = Stroke::new(2.75 * p.scale, color);
            for n in 0..8 {
                let (sin, cos) = (n as f32 * TAU / 8.0).sin_cos();
                let ends = [4.5, 7.0].map(|r| p.smooth([r * cos, r * sin]));
                p.shapes.push(Shape::line_segment(ends, tooth));
            }
        }
        Icon::Help => {
            p.ellipse([0.0, 0.0], 7.0, 7.0);
            let mut mark = arc([0.0, -1.8], 2.3, 2.3, PI, 2.4 * PI);
            mark.extend([[0.0, 1.0], [0.0, 1.8]]);
            p.curve(&mark);
            p.dot([0.0, 4.2], 1.0);
        }
        Icon::Collapse | Icon::Expand => {
            let m = if icon == Icon::Collapse { 1.0 } else { -1.0 };
            for x in [-2.5, 3.0] {
                p.line(&[
                    [(x + 1.5) * m, -4.0],
                    [(x - 2.5) * m, 0.0],
                    [(x + 1.5) * m, 4.0],
                ]);
            }
        }
        // An arrow running back around a circle.
        Icon::Reset => {
            let start = 1.25 * PI;
            p.curve(&arc([0.0, 0.0], 5.5, 5.5, start, start + 1.6 * PI));
            p.solid(&[[-5.6, -2.0], [-5.6, -6.8], [-1.2, -2.6]]);
        }
        // A window with its tool bar at the top or on the left.
        Icon::PanelTop | Icon::PanelLeft => {
            p.outline(&[[-7.0, -6.0], [7.0, -6.0], [7.0, 6.0], [-7.0, 6.0]]);
            let bar = if icon == Icon::PanelTop {
                [[-7.0, -6.0], [7.0, -6.0], [7.0, -2.0], [-7.0, -2.0]]
            } else {
                [[-7.0, -6.0], [-2.5, -6.0], [-2.5, 6.0], [-7.0, 6.0]]
            };
            p.solid(&bar);
        }
        Icon::ChevronDown => p.line(&[[-4.0, -2.0], [0.0, 2.0], [4.0, -2.0]]),
        Icon::Straighten => {
            let (sin, cos) = (-0.22_f32).sin_cos();
            let corners = [[-5.5, -4.0], [5.5, -4.0], [5.5, 4.0], [-5.5, 4.0]]
                .map(|[x, y]: [f32; 2]| [x * cos - y * sin, x * sin + y * cos]);
            p.closed_curve(&corners);
            p.line(&[[-7.0, 0.0], [7.0, 0.0]]);
        }
        Icon::Resize => {
            p.outline(&[[-7.0, -7.0], [7.0, -7.0], [7.0, 7.0], [-7.0, 7.0]]);
            p.solid(&[[-7.0, 1.0], [-1.0, 1.0], [-1.0, 7.0], [-7.0, 7.0]]);
            p.line(&[[0.0, 0.0], [3.5, -3.5]]);
            p.line(&[[0.5, -3.5], [3.5, -3.5], [3.5, -0.5]]);
        }
        Icon::Grid => {
            p.outline(&[[-7.0, -7.0], [7.0, -7.0], [7.0, 7.0], [-7.0, 7.0]]);
            for at in [-2.5, 2.5] {
                p.line(&[[at, -7.0], [at, 7.0]]);
                p.line(&[[-7.0, at], [7.0, at]]);
            }
        }
        Icon::Star => p.star([0.0, 0.5], 7.0, 3.1),
        Icon::Filter => p.outline(&[
            [-6.5, -6.0],
            [6.5, -6.0],
            [1.5, 0.0],
            [1.5, 6.0],
            [-1.5, 4.0],
            [-1.5, 0.0],
        ]),
        Icon::Trash => {
            // Lid and handle, the bin below it with two ribs.
            p.line(&[[-6.5, -4.0], [6.5, -4.0]]);
            p.line(&[[-2.5, -4.0], [-2.5, -6.5], [2.5, -6.5], [2.5, -4.0]]);
            p.line(&[[-5.0, -4.0], [-4.0, 6.5], [4.0, 6.5], [5.0, -4.0]]);
            p.line(&[[-1.5, -1.0], [-1.5, 3.5]]);
            p.line(&[[1.5, -1.0], [1.5, 3.5]]);
        }
        // Two chain links on a diagonal: through each other, or pulled apart with two
        // short strokes in the gap.
        Icon::Link | Icon::Unlink => {
            let apart = if icon == Icon::Unlink { 3.6 } else { 2.2 };
            for side in [-1.0, 1.0] {
                p.closed_curve(&chain_link(side * apart));
            }
            if icon == Icon::Unlink {
                for side in [-1.0, 1.0] {
                    p.line(&[[side * 3.5, side * 3.5], [side * 6.0, side * 6.0]]);
                }
            }
        }
        Icon::More => {
            for x in [-5.0, 0.0, 5.0] {
                p.dot([x, 0.0], 1.5);
            }
        }
        // The glass tube, the bulb on top and the tip.
        Icon::Eyedropper => {
            let tube = Stroke::new(3.0 * p.scale, color);
            let shape = Shape::line_segment([p.at([-4.5, 4.5]), p.at([2.5, -2.5])], tube);
            p.shapes.push(shape);
            p.ellipse([4.3, -4.3], 2.4, 2.4);
            p.line(&[[-6.5, 6.5], [-4.5, 4.5]]);
        }
    }
    p.shapes
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Icon; 37] = [
        Icon::Crop,
        Icon::Brush,
        Icon::Line,
        Icon::Arrow,
        Icon::Rect,
        Icon::Portrait,
        Icon::Ellipse,
        Icon::Text,
        Icon::Pixelate,
        Icon::Blur,
        Icon::Clone,
        Icon::Heal,
        Icon::Erase,
        Icon::Undo,
        Icon::Redo,
        Icon::TurnLeft,
        Icon::TurnRight,
        Icon::FlipH,
        Icon::FlipV,
        Icon::Settings,
        Icon::Help,
        Icon::Collapse,
        Icon::Expand,
        Icon::Eyedropper,
        Icon::Reset,
        Icon::PanelTop,
        Icon::PanelLeft,
        Icon::ChevronDown,
        Icon::Straighten,
        Icon::Resize,
        Icon::Grid,
        Icon::More,
        Icon::Star,
        Icon::Trash,
        Icon::Filter,
        Icon::Link,
        Icon::Unlink,
    ];

    /// The area the tessellated shape really covers, sharp corners included.
    fn drawn(shape: Shape, scale: f32) -> Rect {
        use eframe::egui::epaint::{Mesh, TessellationOptions, Tessellator};
        let options = TessellationOptions {
            feathering: false,
            ..Default::default()
        };
        let mut mesh = Mesh::default();
        Tessellator::new(scale, options, [1, 1], Vec::new()).tessellate_shape(shape, &mut mesh);
        mesh.calc_bounds()
    }

    #[test]
    fn the_two_halves_of_a_flip_icon_are_the_same_size() {
        for scale in [1.0, 2.0] {
            let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(SIZE, SIZE));
            for icon in [Icon::FlipH, Icon::FlipV] {
                let shapes = shapes(rect, icon, Color32::WHITE, scale);
                let [a, b] = [0, 1].map(|i| drawn(shapes[i].clone(), scale).size());
                assert!(
                    (a - b).abs().max_elem() <= 1.0 / scale + 0.01,
                    "{icon:?} at {scale}x: {a:?} {b:?}"
                );
            }
        }
    }

    #[test]
    fn every_icon_draws_inside_its_square() {
        for scale in [1.0, 1.25, 2.0] {
            // An off-grid origin, as layouts produce it.
            let rect = Rect::from_min_size(pos2(10.3, 20.7), vec2(SIZE, SIZE));
            for icon in ALL {
                let shapes = shapes(rect, icon, Color32::WHITE, scale);
                assert!(!shapes.is_empty(), "{icon:?}");
                for shape in shapes {
                    let used = drawn(shape, scale);
                    // Snapping may move a point by one pixel.
                    assert!(
                        rect.expand(1.0 / scale).contains_rect(used),
                        "{icon:?} at {scale}x: {used:?} outside {rect:?}"
                    );
                }
            }
        }
    }
}

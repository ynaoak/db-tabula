//! The canvas program that renders the Studio ER diagram and handles its
//! interactions: pan (drag empty space), zoom (wheel, around the cursor),
//! node dragging, and fit-to-viewport requests. The model it draws lives in
//! `diagram.rs`; every mutation is published as a [`diagram::Event`] and
//! applied by the Studio via [`Diagram::apply`](crate::diagram::Diagram).

use iced::mouse;
use iced::widget::canvas;
use iced::widget::text::Shaping;
use iced::{window, Color, Point, Rectangle, Renderer, Size, Theme, Vector};

use crate::diagram::{
    Area, Diagram, Edge, Event, Marker, Node, HEADER_H, MAX_SCALE, MIN_SCALE, NODE_RADIUS, PAD_X,
    ROW_H,
};
use crate::theme::{self, Tokens};

/// Arrowhead length at the target end of an edge.
const ARROW_LEN: f32 = 7.0;
/// Arrowhead half-width.
const ARROW_HALF_W: f32 = 3.5;
/// Wheel zoom sensitivity per scroll line.
const ZOOM_PER_LINE: f32 = 0.1;
/// Wheel zoom sensitivity per scroll pixel (trackpads).
const ZOOM_PER_PIXEL: f32 = 0.005;

/// What the pointer is currently doing on the canvas.
#[derive(Debug, Clone, Copy, Default)]
pub enum Interaction {
    #[default]
    Idle,
    /// Dragging empty space: pans the viewport.
    Panning {
        /// Cursor position when the pan started (window coordinates).
        start: Point,
        /// Viewport translation when the pan started.
        origin: Vector,
    },
    /// Dragging a table node.
    Dragging {
        /// Index of the dragged node.
        index: usize,
        /// Grab offset from the node's top-left corner, world coordinates.
        offset: Vector,
    },
}

/// A borrowing wrapper implementing [`canvas::Program`] over the diagram.
pub struct DiagramCanvas<'a> {
    pub diagram: &'a Diagram,
}

impl canvas::Program<Event> for DiagramCanvas<'_> {
    type State = Interaction;

    fn update(
        &self,
        state: &mut Interaction,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Event>> {
        // A pending fit needs the canvas size, which only exists here:
        // answer the flag on the next frame with the real bounds.
        if let canvas::Event::Window(window::Event::RedrawRequested(_)) = event {
            if self.diagram.wants_fit() {
                return Some(canvas::Action::publish(Event::FitRequested(bounds.size())));
            }
            return None;
        }

        let canvas::Event::Mouse(mouse_event) = event else {
            return None;
        };

        match mouse_event {
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                // Interactions start only inside the canvas.
                let local = cursor.position_in(bounds)?;
                let world = self.diagram.to_world(local);
                *state = match self.diagram.hit_test(world) {
                    Some(index) => Interaction::Dragging {
                        index,
                        offset: world - self.diagram.nodes[index].pos,
                    },
                    None => Interaction::Panning {
                        start: cursor.position()?,
                        origin: self.diagram.translation,
                    },
                };
                Some(canvas::Action::request_redraw().and_capture())
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => match state {
                Interaction::Idle => None,
                _ => {
                    *state = Interaction::Idle;
                    Some(canvas::Action::request_redraw().and_capture())
                }
            },
            mouse::Event::CursorMoved { .. } => match *state {
                Interaction::Idle => None,
                // Track through the window position so a drag survives the
                // cursor briefly leaving the canvas bounds.
                Interaction::Panning { start, origin } => {
                    let position = cursor.position()?;
                    Some(
                        canvas::Action::publish(Event::Panned(origin + (position - start)))
                            .and_capture(),
                    )
                }
                Interaction::Dragging { index, offset } => {
                    let position = cursor.position()?;
                    let local = Point::new(position.x - bounds.x, position.y - bounds.y);
                    let world = self.diagram.to_world(local);
                    Some(
                        canvas::Action::publish(Event::NodeMoved {
                            index,
                            position: world - offset,
                        })
                        .and_capture(),
                    )
                }
            },
            mouse::Event::WheelScrolled { delta } => {
                let local = cursor.position_in(bounds)?;
                let step = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => y * ZOOM_PER_LINE,
                    mouse::ScrollDelta::Pixels { y, .. } => y * ZOOM_PER_PIXEL,
                };
                let old = self.diagram.scale;
                let new = (old * (1.0 + step)).clamp(MIN_SCALE, MAX_SCALE);
                if (new - old).abs() < f32::EPSILON {
                    return Some(canvas::Action::capture());
                }
                // Zoom around the cursor: keep the world point under it fixed.
                let t = self.diagram.translation;
                let ratio = new / old;
                let translation = Vector::new(
                    local.x - (local.x - t.x) * ratio,
                    local.y - (local.y - t.y) * ratio,
                );
                Some(
                    canvas::Action::publish(Event::Zoomed {
                        scale: new,
                        translation,
                    })
                    .and_capture(),
                )
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Interaction,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let t = theme::tokens(theme);
        // Two cached layers (see `Diagram::scene` for why the viewport
        // transform must be baked in rather than applied to cached geometry):
        // the backdrop survives pan/zoom/drag untouched, while the scene
        // rebuilds only when the model or viewport actually changed.
        let backdrop = self
            .diagram
            .backdrop
            .draw(renderer, bounds.size(), |frame| {
                // Paint the background explicitly so the canvas never flashes
                // the renderer's default white in dark mode.
                frame.fill_rectangle(Point::ORIGIN, frame.size(), t.editor_bg);
            });
        let scene = self.diagram.scene.draw(renderer, bounds.size(), |frame| {
            frame.with_save(|frame| {
                frame.translate(self.diagram.translation);
                frame.scale(self.diagram.scale);
                // Areas first, so their tint sits behind edges and tables.
                for (i, area) in self.diagram.areas.iter().enumerate() {
                    if let Some(rect) = self.diagram.area_rect(i) {
                        draw_area(frame, area, rect);
                    }
                }
                for edge in &self.diagram.edges {
                    draw_edge(frame, self.diagram, edge, t);
                }
                for node in &self.diagram.nodes {
                    let accent = node.area.and_then(|a| self.diagram.areas.get(a));
                    draw_node(frame, node, accent.map(|a| a.color), t);
                }
            });
        });
        vec![backdrop, scene]
    }

    fn mouse_interaction(
        &self,
        state: &Interaction,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match state {
            Interaction::Panning { .. } | Interaction::Dragging { .. } => {
                mouse::Interaction::Grabbing
            }
            Interaction::Idle => match cursor.position_in(bounds) {
                Some(local)
                    if self
                        .diagram
                        .hit_test(self.diagram.to_world(local))
                        .is_some() =>
                {
                    mouse::Interaction::Pointer
                }
                Some(_) => mouse::Interaction::Grab,
                None => mouse::Interaction::None,
            },
        }
    }
}

// ─── Drawing ────────────────────────────────────────────────────────────────

/// Linear blend of two colors (`amount` of `over` on top of `base`),
/// producing an opaque color so overlapping fills don't double-tint.
fn mix(base: Color, over: Color, amount: f32) -> Color {
    Color {
        r: base.r + (over.r - base.r) * amount,
        g: base.g + (over.g - base.g) * amount,
        b: base.b + (over.b - base.b) * amount,
        a: 1.0,
    }
}

/// Draw one table node: rounded card, brand-tinted header band with the table
/// name, then one line per column (marker dot, name, dim right-aligned type),
/// and a faint "+N more" line when columns were collapsed.
/// A subject area: a faint tint of its colour behind its tables, a thin
/// outline, and its name in the top-left corner.
fn draw_area(frame: &mut canvas::Frame, area: &Area, rect: Rectangle) {
    let path = canvas::Path::rounded_rectangle(rect.position(), rect.size(), 10.0.into());
    frame.fill(
        &path,
        Color {
            a: 0.08,
            ..area.color
        },
    );
    frame.stroke(
        &path,
        canvas::Stroke::default()
            .with_color(Color {
                a: 0.55,
                ..area.color
            })
            .with_width(1.0),
    );
    frame.fill_text(canvas::Text {
        content: area.name.clone(),
        position: Point::new(rect.x + 10.0, rect.y + 5.0),
        color: area.color,
        size: 12.0.into(),
        font: theme::bold_font(),
        ..canvas::Text::default()
    });
}

fn draw_node(frame: &mut canvas::Frame, node: &Node, accent: Option<Color>, t: &Tokens) {
    let body = canvas::Path::rounded_rectangle(node.pos, node.size, NODE_RADIUS.into());
    frame.fill(&body, t.card);

    // Header band: a rounded rectangle with its bottom corners squared off by
    // an overlapping plain rectangle — both in the same opaque blended color,
    // so the overlap is invisible.
    let band_color = mix(t.card, t.brand, 0.18);
    let band = canvas::Path::rounded_rectangle(
        node.pos,
        Size::new(node.size.width, HEADER_H),
        NODE_RADIUS.into(),
    );
    frame.fill(&band, band_color);
    frame.fill_rectangle(
        Point::new(node.pos.x, node.pos.y + HEADER_H - NODE_RADIUS),
        Size::new(node.size.width, NODE_RADIUS),
        band_color,
    );

    frame.stroke(
        &body,
        canvas::Stroke::default()
            .with_color(t.border)
            .with_width(1.0),
    );

    // A table in an area carries the area's colour down its left edge, so
    // membership still reads where area boxes overlap or a table was dragged
    // away from its area.
    if let Some(color) = accent {
        frame.fill_rectangle(
            Point::new(node.pos.x, node.pos.y + NODE_RADIUS),
            Size::new(3.0, node.size.height - 2.0 * NODE_RADIUS),
            color,
        );
    }

    frame.fill_text(canvas::Text {
        content: node.title.clone(),
        position: Point::new(node.pos.x + PAD_X, node.pos.y + HEADER_H / 2.0),
        color: t.text,
        size: 12.0.into(),
        font: theme::bold_font(),
        align_y: iced::alignment::Vertical::Center,
        shaping: Shaping::Advanced,
        ..canvas::Text::default()
    });

    for (i, line) in node.rows.iter().enumerate() {
        let y = node.pos.y + HEADER_H + i as f32 * ROW_H + ROW_H / 2.0;
        match line.marker {
            Marker::Pk => frame.fill(
                &canvas::Path::circle(Point::new(node.pos.x + PAD_X + 2.5, y), 2.5),
                t.gold,
            ),
            Marker::Fk => frame.fill(
                &canvas::Path::circle(Point::new(node.pos.x + PAD_X + 2.5, y), 2.5),
                t.info,
            ),
            Marker::Plain => {}
        }
        frame.fill_text(canvas::Text {
            content: line.name.clone(),
            position: Point::new(node.pos.x + PAD_X + 12.0, y),
            color: t.text,
            size: 11.0.into(),
            font: theme::mono_font(),
            align_y: iced::alignment::Vertical::Center,
            shaping: Shaping::Advanced,
            ..canvas::Text::default()
        });
        frame.fill_text(canvas::Text {
            content: line.ty.clone(),
            position: Point::new(node.pos.x + node.size.width - PAD_X, y),
            color: t.dim,
            size: 11.0.into(),
            font: theme::mono_font(),
            align_x: iced::alignment::Horizontal::Right.into(),
            align_y: iced::alignment::Vertical::Center,
            shaping: Shaping::Advanced,
            ..canvas::Text::default()
        });
    }

    if node.more > 0 {
        let y = node.pos.y + HEADER_H + node.rows.len() as f32 * ROW_H + ROW_H / 2.0;
        frame.fill_text(canvas::Text {
            content: format!("+{} more", node.more),
            position: Point::new(node.pos.x + PAD_X + 12.0, y),
            color: t.faint,
            size: 10.5.into(),
            font: theme::mono_font(),
            align_y: iced::alignment::Vertical::Center,
            shaping: Shaping::Advanced,
            ..canvas::Text::default()
        });
    }
}

/// Draw one FK edge: a 1px dim line from the FK column's row into the target's
/// header band, with a small arrowhead at the target end.
///
/// An edge the layout routed (one spanning several layers) runs through its
/// bends, and leaves and enters on the sides facing the nearest bend rather
/// than the far node — otherwise it would cut through the tables in between.
fn draw_edge(frame: &mut canvas::Frame, diagram: &Diagram, edge: &Edge, t: &Tokens) {
    let (Some(from), Some(to)) = (diagram.nodes.get(edge.from), diagram.nodes.get(edge.to)) else {
        return;
    };

    let leave_toward = edge.route.first().copied().unwrap_or_else(|| to.center());
    let enter_from = edge.route.last().copied().unwrap_or_else(|| from.center());
    let from_y = match edge.from_row {
        Some(row) => from.pos.y + HEADER_H + row as f32 * ROW_H + ROW_H / 2.0,
        None => from.pos.y + from.size.height / 2.0,
    };
    let start = if from.center().x <= leave_toward.x {
        Point::new(from.pos.x + from.size.width, from_y)
    } else {
        Point::new(from.pos.x, from_y)
    };
    let to_y = to.pos.y + HEADER_H / 2.0;
    let end = if enter_from.x <= to.center().x {
        Point::new(to.pos.x, to_y)
    } else {
        Point::new(to.pos.x + to.size.width, to_y)
    };

    let line = canvas::Path::new(|p| {
        p.move_to(start);
        for &bend in &edge.route {
            p.line_to(bend);
        }
        p.line_to(end);
    });
    frame.stroke(
        &line,
        canvas::Stroke::default().with_color(t.dim).with_width(1.0),
    );

    // Arrowhead: a small triangle whose tip sits on the target's border,
    // aligned with the last segment.
    let last_from = edge.route.last().copied().unwrap_or(start);
    let direction = end - last_from;
    let length = (direction.x * direction.x + direction.y * direction.y).sqrt();
    if length < 1.0 {
        return;
    }
    let dir = Vector::new(direction.x / length, direction.y / length);
    let perp = Vector::new(-dir.y, dir.x);
    let base = end - Vector::new(dir.x * ARROW_LEN, dir.y * ARROW_LEN);
    let head = canvas::Path::new(|p| {
        p.move_to(end);
        p.line_to(base + Vector::new(perp.x * ARROW_HALF_W, perp.y * ARROW_HALF_W));
        p.line_to(base - Vector::new(perp.x * ARROW_HALF_W, perp.y * ARROW_HALF_W));
        p.close();
    });
    frame.fill(&head, t.dim);
}

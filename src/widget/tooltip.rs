use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::text;
use iced::advanced::widget::{self, Tree};
use iced::advanced::{Shell, Widget, renderer};
use iced::time::{Duration, Instant};
use iced::widget::container;
use iced::widget::tooltip::Position;
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector, mouse, window};

const DEFAULT_GAP: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TooltipState {
    Idle,
    Hovered { at: Instant },
    Open { cursor_position: Point },
    SuppressedUntilLeave,
}

pub(crate) fn transition_tooltip_state(
    state: TooltipState,
    suppressed: bool,
    cursor_over: Option<Point>,
    pressed: bool,
    now: Instant,
    delay: Duration,
) -> (TooltipState, bool) {
    let was_open = matches!(state, TooltipState::Open { .. });

    if suppressed {
        let next = if cursor_over.is_some() {
            TooltipState::SuppressedUntilLeave
        } else {
            TooltipState::Idle
        };
        return (next, was_open);
    }

    if pressed && cursor_over.is_some() {
        return (TooltipState::SuppressedUntilLeave, was_open);
    }

    match (state, cursor_over) {
        (TooltipState::SuppressedUntilLeave, Some(_)) => {
            (TooltipState::SuppressedUntilLeave, false)
        }
        (TooltipState::SuppressedUntilLeave, None) => (TooltipState::Idle, false),
        (TooltipState::Idle, None) => (TooltipState::Idle, false),
        (TooltipState::Idle, Some(pos)) => {
            if delay.is_zero() {
                (
                    TooltipState::Open {
                        cursor_position: pos,
                    },
                    true,
                )
            } else {
                (TooltipState::Hovered { at: now }, false)
            }
        }
        (TooltipState::Hovered { .. }, None) => (TooltipState::Idle, false),
        (TooltipState::Hovered { at }, Some(pos)) => {
            if now.saturating_duration_since(at) >= delay {
                (
                    TooltipState::Open {
                        cursor_position: pos,
                    },
                    true,
                )
            } else {
                (TooltipState::Hovered { at }, false)
            }
        }
        (TooltipState::Open { .. }, None) => (TooltipState::Idle, true),
        (TooltipState::Open { .. }, Some(pos)) => (
            TooltipState::Open {
                cursor_position: pos,
            },
            false,
        ),
    }
}

pub(crate) fn place_tooltip_bounds(
    content_bounds: Rectangle,
    tooltip_size: Size,
    position: Position,
    gap: f32,
    viewport: Rectangle,
    cursor_position: Point,
    snap_within_viewport: bool,
) -> Rectangle {
    let width = tooltip_size.width;
    let height = tooltip_size.height;
    let top_y = content_bounds.y - gap - height;
    let bottom_y = content_bounds.y + content_bounds.height + gap;
    let left_x = content_bounds.x - gap - width;
    let right_x = content_bounds.x + content_bounds.width + gap;
    let viewport_right = viewport.x + viewport.width;
    let viewport_bottom = viewport.y + viewport.height;

    let position = match position {
        Position::Bottom => {
            if bottom_y + height > viewport_bottom && top_y >= viewport.y {
                Position::Top
            } else {
                Position::Bottom
            }
        }
        Position::Top => {
            if top_y < viewport.y && bottom_y + height <= viewport_bottom {
                Position::Bottom
            } else {
                Position::Top
            }
        }
        Position::Right => {
            if right_x + width > viewport_right && left_x >= viewport.x {
                Position::Left
            } else {
                Position::Right
            }
        }
        Position::Left => {
            if left_x < viewport.x && right_x + width <= viewport_right {
                Position::Right
            } else {
                Position::Left
            }
        }
        Position::FollowCursor => Position::FollowCursor,
    };

    let (mut x, mut y) = match position {
        Position::Top => (
            content_bounds.x + (content_bounds.width - width) / 2.0,
            top_y,
        ),
        Position::Bottom => (
            content_bounds.x + (content_bounds.width - width) / 2.0,
            bottom_y,
        ),
        Position::Left => (
            left_x,
            content_bounds.y + (content_bounds.height - height) / 2.0,
        ),
        Position::Right => (
            right_x,
            content_bounds.y + (content_bounds.height - height) / 2.0,
        ),
        Position::FollowCursor => (cursor_position.x, cursor_position.y - height - gap),
    };

    if snap_within_viewport {
        let max_x = (viewport_right - width).max(viewport.x);
        let max_y = (viewport_bottom - height).max(viewport.y);
        x = x.clamp(viewport.x, max_x);
        y = y.clamp(viewport.y, max_y);
    }

    Rectangle {
        x,
        y,
        width,
        height,
    }
}

pub struct SmartTooltip<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer>
where
    Theme: container::Catalog,
    Renderer: text::Renderer,
{
    content: Element<'a, Message, Theme, Renderer>,
    tooltip: Element<'a, Message, Theme, Renderer>,
    position: Position,
    gap: f32,
    delay: Duration,
    suppressed: bool,
    snap_within_viewport: bool,
}

impl<'a, Message, Theme, Renderer> SmartTooltip<'a, Message, Theme, Renderer>
where
    Theme: container::Catalog,
    Renderer: text::Renderer,
{
    pub fn new(
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
        tooltip: impl Into<Element<'a, Message, Theme, Renderer>>,
        position: Position,
    ) -> Self {
        Self {
            content: content.into(),
            tooltip: tooltip.into(),
            position,
            gap: DEFAULT_GAP,
            delay: Duration::ZERO,
            suppressed: false,
            snap_within_viewport: true,
        }
    }

    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    pub fn suppressed(mut self, suppressed: bool) -> Self {
        self.suppressed = suppressed;
        self
    }

    pub fn snap_within_viewport(mut self, snap_within_viewport: bool) -> Self {
        self.snap_within_viewport = snap_within_viewport;
        self
    }
}

struct Marker;

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for SmartTooltip<'_, Message, Theme, Renderer>
where
    Theme: container::Catalog,
    Renderer: text::Renderer,
{
    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<Marker>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(TooltipState::Idle)
    }

    fn diff(&mut self, tree: &mut Tree) {
        let mut children = vec![&mut self.content, &mut self.tooltip];
        tree.diff_children(&mut children);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        operation.container(None, layout.bounds());
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let now = match event {
            Event::Window(window::Event::RedrawRequested(now)) => *now,
            _ => Instant::now(),
        };
        let relevant = matches!(
            event,
            Event::Mouse(_) | Event::Window(window::Event::RedrawRequested(_))
        ) || self.suppressed;

        if relevant {
            let state = tree.state.downcast_mut::<TooltipState>();
            let previous = *state;
            let pressed = matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_)));
            let (next, needs_layout_invalidation) = transition_tooltip_state(
                previous,
                self.suppressed,
                cursor.position_over(layout.bounds()),
                pressed,
                now,
                self.delay,
            );
            *state = next;

            if needs_layout_invalidation {
                shell.invalidate_layout();
            }

            let was_open = matches!(previous, TooltipState::Open { .. });
            let is_open = matches!(next, TooltipState::Open { .. });
            if needs_layout_invalidation || was_open != is_open {
                shell.request_redraw();
            }

            match next {
                TooltipState::Hovered { at } => {
                    let remaining = self.delay.saturating_sub(now.saturating_duration_since(at));
                    if remaining.is_zero() {
                        shell.request_redraw();
                    } else {
                        shell.request_redraw_at(now + remaining);
                    }
                }
                TooltipState::Open { .. }
                    if previous != next && self.position == Position::FollowCursor =>
                {
                    shell.request_redraw();
                }
                _ => {}
            }
        }

        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let state = *tree.state.downcast_ref::<TooltipState>();
        let bounds = layout.bounds();
        let content_bounds = Rectangle {
            x: bounds.x + translation.x,
            y: bounds.y + translation.y,
            width: bounds.width,
            height: bounds.height,
        };

        let (content_tree, tooltip_tree) = tree.children.split_at_mut(1);
        let content = self.content.as_widget_mut().overlay(
            &mut content_tree[0],
            layout,
            renderer,
            viewport,
            translation,
        );
        let tooltip_overlay = match state {
            TooltipState::Open { cursor_position } if !self.suppressed => {
                Some(overlay::Element::new(Box::new(TooltipOverlay {
                    tooltip: &mut self.tooltip,
                    tree: &mut tooltip_tree[0],
                    content_bounds,
                    cursor_position,
                    position: self.position,
                    gap: self.gap,
                    snap_within_viewport: self.snap_within_viewport,
                })))
            }
            _ => None,
        };

        let overlays = content
            .into_iter()
            .chain(tooltip_overlay)
            .collect::<Vec<_>>();
        (!overlays.is_empty()).then(|| overlay::Group::with_children(overlays).overlay())
    }
}

struct TooltipOverlay<'a, 'b, Message, Theme, Renderer> {
    tooltip: &'b mut Element<'a, Message, Theme, Renderer>,
    tree: &'b mut Tree,
    content_bounds: Rectangle,
    cursor_position: Point,
    position: Position,
    gap: f32,
    snap_within_viewport: bool,
}

impl<Message, Theme, Renderer> overlay::Overlay<Message, Theme, Renderer>
    for TooltipOverlay<'_, '_, Message, Theme, Renderer>
where
    Theme: container::Catalog,
    Renderer: text::Renderer,
{
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        let viewport = Rectangle::with_size(bounds);
        let limits = layout::Limits::new(Size::ZERO, viewport.size());
        let node = self
            .tooltip
            .as_widget_mut()
            .layout(self.tree, renderer, &limits);
        let bounds = place_tooltip_bounds(
            self.content_bounds,
            node.size(),
            self.position,
            self.gap,
            viewport,
            self.cursor_position,
            self.snap_within_viewport,
        );

        node.translate(Vector::new(bounds.x, bounds.y))
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.tooltip.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &Rectangle::with_size(Size::INFINITE),
        );
    }

    fn update(
        &mut self,
        _event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _shell: &mut Shell<'_, Message>,
    ) {
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.tooltip
            .as_widget_mut()
            .operate(self.tree, layout, renderer, operation);
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.tooltip.as_widget().mouse_interaction(
            self.tree,
            layout,
            cursor,
            &Rectangle::with_size(Size::INFINITE),
            renderer,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<SmartTooltip<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a + container::Catalog,
    Renderer: 'a + text::Renderer,
{
    fn from(value: SmartTooltip<'a, Message, Theme, Renderer>) -> Self {
        Element::new(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{Point, Rectangle, Size};

    fn point(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    #[test]
    fn hover_delay_click_suppresses_until_leave_and_reenter() {
        let start = Instant::now();
        let delay = Duration::from_millis(500);
        let pos = point(20.0, 10.0);

        let (state, changed) =
            transition_tooltip_state(TooltipState::Idle, false, Some(pos), false, start, delay);
        assert!(matches!(state, TooltipState::Hovered { .. }));
        assert!(!changed);

        let (state, changed) =
            transition_tooltip_state(state, false, Some(pos), false, start + delay, delay);
        assert_eq!(
            state,
            TooltipState::Open {
                cursor_position: pos
            }
        );
        assert!(changed);

        let (state, changed) =
            transition_tooltip_state(state, false, Some(pos), true, start + delay, delay);
        assert_eq!(state, TooltipState::SuppressedUntilLeave);
        assert!(changed);

        let (state, changed) = transition_tooltip_state(
            state,
            false,
            Some(pos),
            false,
            start + delay + Duration::from_millis(50),
            delay,
        );
        assert_eq!(state, TooltipState::SuppressedUntilLeave);
        assert!(!changed);

        let (state, changed) = transition_tooltip_state(
            state,
            false,
            None,
            false,
            start + delay + Duration::from_millis(100),
            delay,
        );
        assert_eq!(state, TooltipState::Idle);
        assert!(!changed);

        let (state, changed) = transition_tooltip_state(
            state,
            false,
            Some(pos),
            false,
            start + delay + Duration::from_millis(150),
            delay,
        );
        assert!(matches!(state, TooltipState::Hovered { .. }));
        assert!(!changed);

        let (state, changed) = transition_tooltip_state(
            state,
            false,
            Some(pos),
            false,
            start + delay + Duration::from_millis(650),
            delay,
        );
        assert_eq!(
            state,
            TooltipState::Open {
                cursor_position: pos
            }
        );
        assert!(changed);
    }

    #[test]
    fn suppressed_dismisses_open_and_waits_for_leave_before_reenter() {
        let start = Instant::now();
        let delay = Duration::from_millis(400);
        let pos = point(15.0, 30.0);

        let (open, changed) = transition_tooltip_state(
            TooltipState::Idle,
            false,
            Some(pos),
            false,
            start,
            Duration::ZERO,
        );
        assert!(matches!(open, TooltipState::Open { .. }));
        assert!(changed);

        let (state, changed) = transition_tooltip_state(
            open,
            true,
            Some(pos),
            false,
            start + Duration::from_millis(10),
            delay,
        );
        assert_eq!(state, TooltipState::SuppressedUntilLeave);
        assert!(changed);

        let (state, changed) = transition_tooltip_state(
            state,
            true,
            Some(pos),
            false,
            start + Duration::from_millis(20),
            delay,
        );
        assert_eq!(state, TooltipState::SuppressedUntilLeave);
        assert!(!changed);

        let (state, changed) = transition_tooltip_state(
            state,
            false,
            Some(pos),
            false,
            start + Duration::from_millis(30),
            delay,
        );
        assert_eq!(state, TooltipState::SuppressedUntilLeave);
        assert!(!changed);

        let (state, changed) = transition_tooltip_state(
            state,
            false,
            None,
            false,
            start + Duration::from_millis(40),
            delay,
        );
        assert_eq!(state, TooltipState::Idle);
        assert!(!changed);

        let (state, changed) = transition_tooltip_state(
            state,
            false,
            Some(pos),
            false,
            start + Duration::from_millis(50),
            delay,
        );
        assert!(matches!(state, TooltipState::Hovered { .. }));
        assert!(!changed);

        let (state, changed) = transition_tooltip_state(
            state,
            false,
            Some(pos),
            false,
            start + Duration::from_millis(450),
            delay,
        );
        assert_eq!(
            state,
            TooltipState::Open {
                cursor_position: pos
            }
        );
        assert!(changed);
    }

    #[test]
    fn placement_flips_before_clamping_without_overlapping_trigger() {
        let viewport = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        };
        let tooltip = Size::new(120.0, 30.0);

        let bottom_content = Rectangle {
            x: 300.0,
            y: 560.0,
            width: 100.0,
            height: 24.0,
        };
        let bottom = place_tooltip_bounds(
            bottom_content,
            tooltip,
            Position::Bottom,
            6.0,
            viewport,
            point(350.0, 570.0),
            true,
        );
        assert!(bottom.y + bottom.height <= bottom_content.y);
        assert!(bottom.y >= viewport.y);
        assert!(bottom.y + bottom.height <= viewport.y + viewport.height);

        let right_content = Rectangle {
            x: 720.0,
            y: 200.0,
            width: 60.0,
            height: 24.0,
        };
        let left = place_tooltip_bounds(
            right_content,
            tooltip,
            Position::Right,
            6.0,
            viewport,
            point(780.0, 212.0),
            true,
        );
        assert!(left.x + left.width <= right_content.x);
        assert!(left.x >= viewport.x);
        assert!(left.x + left.width <= viewport.x + viewport.width);
    }
}

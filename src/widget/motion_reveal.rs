//! Lightweight gated entry reveal wrapper for decorative UI motion.
//!
//! The wrapper keeps the content layout and hitboxes unchanged, applies only a
//! short visual translation while a [`UiTransition`] is active, and snaps to
//! the settled state under disabled or reduced-motion preferences.

use std::time::Duration;

use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::renderer::Renderer as _;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Shell, Widget, mouse};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, window};

use crate::style::motion::{MotionContext, UiTransition};

const REVEAL_OFFSET: f32 = 6.0;

/// Wraps `content` in a short entry reveal that restarts when `key` changes.
pub fn reveal<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    key: u64,
    duration: Duration,
    essential: bool,
    ctx: MotionContext,
) -> Element<'a, Message> {
    Element::new(MotionReveal {
        content: content.into(),
        key,
        duration,
        essential,
        ctx,
    })
}

struct MotionRevealState {
    key: u64,
    transition: UiTransition,
}

struct MotionReveal<'a, Message> {
    content: Element<'a, Message>,
    key: u64,
    duration: Duration,
    essential: bool,
    ctx: MotionContext,
}

impl<Message> Widget<Message, Theme, Renderer> for MotionReveal<'_, Message> {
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

    fn tag(&self) -> tree::Tag {
        struct Marker;
        tree::Tag::of::<Marker>()
    }

    fn state(&self) -> tree::State {
        let mut transition = UiTransition::new(false, self.duration, self.essential);
        transition.set_target(true, &self.ctx);
        tree::State::new(MotionRevealState {
            key: self.key,
            transition,
        })
    }

    fn diff(&mut self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<MotionRevealState>();
        if state.key != self.key {
            state.key = self.key;
            state.transition = UiTransition::new(false, self.duration, self.essential);
        }
        state.transition.set_target(true, &self.ctx);

        let mut children = [&mut self.content];
        tree.diff_children(&mut children);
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
        let state = tree.state.downcast_ref::<MotionRevealState>();
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let ctx = MotionContext {
                now: (*now).max(self.ctx.now),
                ..self.ctx
            };
            if state.transition.is_animating(&ctx) {
                shell.request_redraw_at(*now + Duration::from_millis(16));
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
        let state = tree.state.downcast_ref::<MotionRevealState>();
        let progress = state.transition.progress(&self.ctx);
        let offset = (1.0 - progress) * REVEAL_OFFSET;
        if offset > 0.01 {
            renderer.with_translation(Vector::new(0.0, offset), |renderer| {
                self.content.as_widget().draw(
                    &tree.children[0],
                    renderer,
                    theme,
                    style,
                    layout,
                    cursor,
                    viewport,
                );
            });
        } else {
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
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<MotionReveal<'a, Message>> for Element<'a, Message> {
    fn from(widget: MotionReveal<'a, Message>) -> Self {
        Element::new(widget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::motion::{DURATION_CATEGORY_MS, MotionContext};
    use data::MotionPreference;

    #[test]
    fn reveal_constructs_for_visible_and_hidden_contexts() {
        for (preference, visible) in [
            (MotionPreference::Standard, true),
            (MotionPreference::Reduced, true),
            (MotionPreference::Disabled, true),
            (MotionPreference::Standard, false),
        ] {
            let ctx = MotionContext::new(preference, visible, std::time::Instant::now());
            let _element: Element<'_, ()> = reveal(
                iced::widget::text("content"),
                1,
                Duration::from_millis(DURATION_CATEGORY_MS),
                false,
                ctx,
            );
        }
    }
}

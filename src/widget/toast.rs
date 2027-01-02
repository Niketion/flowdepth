use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::renderer::Renderer as _;
use iced::advanced::widget::{self, Operation, Tree};
use iced::advanced::{Shell, Widget, shell};
use iced::time::{self, Duration, Instant};
use iced::widget::{button, column, container, row, space, text};
use iced::{
    Alignment, Center, Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme,
    Vector,
};
use iced::{Border, mouse, padding, theme, window};

use crate::style;
use crate::style::motion::{DURATION_MODAL_TOAST_MS, MotionContext, UiTransition};
use data::MotionPreference;

const DEFAULT_TIMEOUT: u64 = 8;
const MAX_TOAST_BODY_HEIGHT: f32 = 120.0;

const MIN_VISIBLE_TOAST_HEIGHT: f32 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Status {
    #[default]
    Primary,
    Secondary,
    Success,
    Danger,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Toast {
    title: String,
    body: String,
    status: Status,
}

impl Toast {
    pub fn custom(title: impl Into<String>, body: impl Into<String>, status: Status) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            status,
        }
    }

    pub fn error(body: impl Into<String>) -> Self {
        Self {
            title: "Error".to_string(),
            body: body.into(),
            status: Status::Danger,
        }
    }

    pub fn warn(body: impl Into<String>) -> Self {
        Self {
            title: "Warning".to_string(),
            body: body.into(),
            status: Status::Warning,
        }
    }

    pub fn info(body: impl Into<String>) -> Self {
        Self {
            title: "Info".to_string(),
            body: body.into(),
            status: Status::Primary,
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn status(&self) -> Status {
        self.status
    }
}

#[derive(Clone)]
struct ToastEntry {
    instant: Option<Instant>,
    transition: UiTransition,
}

pub struct Manager<'a, Message> {
    content: Element<'a, Message>,
    toasts: Vec<Element<'a, Message>>,
    timeout_secs: u64,
    on_close: Box<dyn Fn(usize) -> Message + 'a>,
    alignment: Alignment,
    motion: MotionContext,
}

impl<'a, Message> Manager<'a, Message>
where
    Message: 'a + Clone,
{
    pub fn new(
        content: impl Into<Element<'a, Message>>,
        toasts: &'a [Toast],
        alignment: Alignment,
        on_close: impl Fn(usize) -> Message + 'a,
    ) -> Self {
        let toasts = toasts
            .iter()
            .enumerate()
            .map(|(index, toast)| {
                let header = container(
                    row![
                        text(toast.title.as_str()),
                        space::horizontal(),
                        button("X")
                            .on_press((on_close)(index))
                            .style(move |theme, status| {
                                style::button::transparent(theme, status, true)
                            })
                            .padding(padding::right(6).left(6).top(2).bottom(2))
                    ]
                    .align_y(Center),
                )
                .style(|theme| toast.status.style(theme))
                .width(Fill)
                .padding(4);

                let body = container(
                    text(toast.body.as_str())
                        .wrapping(iced::widget::text::Wrapping::Word)
                        .width(Fill),
                )
                .width(Fill)
                .height(iced::Length::Fit.max(MAX_TOAST_BODY_HEIGHT))
                .clip(true)
                .padding(4);

                container(column![header, body])
                    .style(style::chart_modal)
                    .padding(4)
                    .width(iced::Length::Fit.max(200))
                    .into()
            })
            .collect();

        Self {
            content: content.into(),
            alignment,
            toasts,
            timeout_secs: DEFAULT_TIMEOUT,
            on_close: Box::new(on_close),
            motion: MotionContext::new(MotionPreference::Standard, true, Instant::now()),
        }
    }

    pub fn timeout(self, seconds: u64) -> Self {
        Self {
            timeout_secs: seconds,
            ..self
        }
    }

    pub fn motion(mut self, motion: MotionContext) -> Self {
        self.motion = motion;
        self
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Manager<'_, Message> {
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

    fn tag(&self) -> widget::tree::Tag {
        struct Marker;
        widget::tree::Tag::of::<Marker>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(Vec::<ToastEntry>::new())
    }

    fn diff(&mut self, tree: &mut Tree) {
        let entries = tree.state.downcast_mut::<Vec<ToastEntry>>();

        // Invalidating removed instants to None allows us to remove
        // them here so that diffing for removed / new toast instants
        // is accurate
        entries.retain(|entry| entry.instant.is_some());

        match (entries.len(), self.toasts.len()) {
            (old, new) if old > new => {
                entries.truncate(new);
            }
            (old, new) if old < new => {
                for _ in 0..(new - old) {
                    let mut transition = UiTransition::new(
                        false,
                        Duration::from_millis(DURATION_MODAL_TOAST_MS),
                        false,
                    );
                    transition.set_target(true, &self.motion);
                    entries.push(ToastEntry {
                        instant: Some(Instant::now()),
                        transition,
                    });
                }
            }
            _ => {}
        }

        let mut children = std::iter::once(&mut self.content)
            .chain(self.toasts.iter_mut())
            .collect::<Vec<_>>();
        tree.diff_children(&mut children);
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
        let entries = tree.state.downcast_mut::<Vec<ToastEntry>>();

        let (content_state, toasts_state) = tree.children.split_at_mut(1);

        let content = self.content.as_widget_mut().overlay(
            &mut content_state[0],
            layout,
            renderer,
            viewport,
            translation,
        );

        let toasts = (!self.toasts.is_empty()).then(|| {
            overlay::Element::new(Box::new(Overlay {
                position: layout.bounds().position() + translation,
                viewport: *viewport,
                bounds: layout.bounds(),
                alignment: self.alignment,
                toasts: &mut self.toasts,
                state: toasts_state,
                entries,
                on_close: &self.on_close,
                timeout_secs: self.timeout_secs,
                motion: self.motion,
            }))
        });
        let overlays = content.into_iter().chain(toasts).collect::<Vec<_>>();

        (!overlays.is_empty()).then(|| overlay::Group::with_children(overlays).overlay())
    }
}

struct Overlay<'a, 'b, Message> {
    position: Point,
    viewport: Rectangle,
    bounds: Rectangle,
    alignment: Alignment,
    toasts: &'b mut [Element<'a, Message>],
    state: &'b mut [Tree],
    entries: &'b mut [ToastEntry],
    on_close: &'b dyn Fn(usize) -> Message,
    timeout_secs: u64,
    motion: MotionContext,
}

impl<Message> overlay::Overlay<Message, Theme, Renderer> for Overlay<'_, '_, Message> {
    fn layout(&mut self, renderer: &Renderer, _bounds: Size) -> layout::Node {
        let limits = layout::Limits::new(Size::ZERO, self.bounds.size());

        layout::flex::resolve(
            layout::flex::Axis::Vertical,
            renderer,
            &limits,
            Fill,
            Fill,
            32.into(),
            10.0,
            self.alignment,
            self.toasts,
            self.state,
        )
        .translate(Vector::new(self.position.x, self.position.y))
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        shell: &mut Shell<'_, Message>,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = &event {
            let motion = MotionContext {
                now: (*now).max(self.motion.now),
                ..self.motion
            };
            if self
                .entries
                .iter()
                .any(|entry| entry.transition.is_animating(&motion))
            {
                shell.request_redraw_at(*now + Duration::from_millis(16));
            }
            self.entries
                .iter_mut()
                .enumerate()
                .for_each(|(index, entry)| {
                    if let Some(instant) = entry.instant.as_mut() {
                        let remaining =
                            time::seconds(self.timeout_secs).saturating_sub(instant.elapsed());

                        if remaining == Duration::ZERO {
                            entry.instant.take();
                            shell.publish((self.on_close)(index));
                        } else {
                            shell.request_redraw_at(*now + remaining);
                        }
                    }
                });
        }

        let viewport = layout.bounds();

        for (((child, state), child_layout), entry) in self
            .toasts
            .iter_mut()
            .zip(self.state.iter_mut())
            .zip(layout.children())
            .zip(self.entries.iter_mut())
        {
            if !toast_body_visible(child_layout.bounds(), viewport) {
                continue;
            }

            let mut local_messages = shell::Bus::new();
            let mut local_shell = shell.local(&mut local_messages);

            child.as_widget_mut().update(
                state,
                event,
                child_layout,
                cursor,
                renderer,
                &mut local_shell,
                &viewport,
            );

            if !local_shell.is_empty() {
                entry.instant.take();
            }

            shell.merge(local_shell, std::convert::identity);
        }
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let viewport = layout.bounds();

        for (((child, state), child_layout), entry) in self
            .toasts
            .iter()
            .zip(self.state.iter())
            .zip(layout.children())
            .zip(self.entries.iter())
        {
            if !toast_body_visible(child_layout.bounds(), viewport) {
                continue;
            }

            let progress = entry.transition.progress(&self.motion);
            let offset = (1.0 - progress) * 8.0;
            if offset > 0.01 {
                renderer.with_translation(Vector::new(0.0, offset), |renderer| {
                    child.as_widget().draw(
                        state,
                        renderer,
                        theme,
                        style,
                        child_layout,
                        cursor,
                        &viewport,
                    );
                });
            } else {
                child.as_widget().draw(
                    state,
                    renderer,
                    theme,
                    style,
                    child_layout,
                    cursor,
                    &viewport,
                );
            }
        }
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        operation.container(None, layout.bounds());

        let viewport = layout.bounds();

        for ((child, state), child_layout) in self
            .toasts
            .iter_mut()
            .zip(self.state.iter_mut())
            .zip(layout.children())
        {
            if !toast_body_visible(child_layout.bounds(), viewport) {
                continue;
            }

            child
                .as_widget_mut()
                .operate(state, child_layout, renderer, operation);
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let viewport = layout.bounds();

        self.toasts
            .iter()
            .zip(self.state.iter())
            .zip(layout.children())
            .filter_map(|((child, state), child_layout)| {
                if !toast_body_visible(child_layout.bounds(), viewport) {
                    return None;
                }

                Some(
                    child
                        .as_widget()
                        .mouse_interaction(state, child_layout, cursor, &self.viewport, renderer)
                        .max(if cursor.is_over(child_layout.bounds()) {
                            mouse::Interaction::Idle
                        } else {
                            Default::default()
                        }),
                )
            })
            .max()
            .unwrap_or_default()
    }
}

impl<'a, Message> From<Manager<'a, Message>> for Element<'a, Message>
where
    Message: 'a,
{
    fn from(manager: Manager<'a, Message>) -> Self {
        Element::new(manager)
    }
}

fn toast_body_visible(child: Rectangle, viewport: Rectangle) -> bool {
    match child.intersection(&viewport) {
        Some(visible) => visible.height >= MIN_VISIBLE_TOAST_HEIGHT,
        None => false,
    }
}

fn styled(pair: theme::palette::Pair) -> container::Style {
    container::Style {
        background: Some(pair.color.into()),
        text_color: pair.text.into(),
        border: Border {
            width: 1.0,
            color: pair.color,
            radius: 2.0.into(),
        },
        ..Default::default()
    }
}

impl Status {
    pub fn style(&self, theme: &Theme) -> container::Style {
        let palette = theme.palette();

        match self {
            Status::Primary => styled(palette.primary.weak),
            Status::Secondary => styled(palette.secondary.weak),
            Status::Success => styled(palette.success.weak),
            Status::Danger => styled(palette.danger.weak),
            Status::Warning => styled(palette.warning.weak),
        }
    }
}

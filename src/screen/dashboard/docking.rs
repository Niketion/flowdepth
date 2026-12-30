use std::collections::HashMap;

use super::{Message, pane};
use crate::{
    window::{self, Window},
    windowing::WindowingMode,
};
use data::layout::WindowSpec;
use iced::{Task, Vector, widget::pane_grid};

pub(super) enum PopoutPlacement {
    Manual(pane_grid::Pane),
    #[cfg(any(target_os = "windows", test))]
    Edge(pane_grid::Edge),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StreamUpdate {
    None,
    Reindex,
    Refresh,
}

pub(super) struct DockingOutcome {
    pub task: Task<Message>,
    pub stream_update: StreamUpdate,
}

pub(super) fn save_popout_specs(
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    specs: HashMap<window::Id, WindowSpec>,
) {
    for (window_id, new_spec) in specs {
        if let Some((_, spec)) = popout.get_mut(&window_id) {
            *spec = new_spec;
        }
    }
}

pub(super) fn open_popout_windows(
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
) -> DockingOutcome {
    let existing = popout
        .iter()
        .map(|(id, (_, specs))| (*id, *specs))
        .collect::<Vec<_>>();
    let mut open_tasks = Vec::with_capacity(existing.len());
    let mut rekeyed = Vec::with_capacity(existing.len());

    for (old_window_id, window_spec) in existing {
        let (window, task) = window::open(window::Settings {
            position: window::Position::Specific(window_spec.position()),
            size: window_spec.size(),
            exit_on_close_request: false,
            ..window::settings()
        });
        open_tasks.push(task.then(|_| Task::none()));

        if let Some((pane, specs)) = popout.remove(&old_window_id) {
            rekeyed.push((window, (pane, specs)));
        }
    }

    for (window, pane) in rekeyed {
        popout.insert(window, pane);
    }

    DockingOutcome {
        task: Task::batch(open_tasks),
        stream_update: StreamUpdate::Reindex,
    }
}

pub(super) fn popout_pane(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    focus: &mut Option<(window::Id, pane_grid::Pane)>,
    main_window: &Window,
    windowing_mode: WindowingMode,
) -> DockingOutcome {
    if !windowing_mode.allows_native_popout() {
        log::info!(
            "WINDOW NativePopoutBlocked | reason={reason}",
            reason = windowing_mode.reason()
        );
        // In embedded mode, maximize the pane instead of popping out
        if let Some((_, pane_id)) = focus {
            panes.maximize(*pane_id);
        }
        return DockingOutcome {
            task: Task::none(),
            stream_update: StreamUpdate::None,
        };
    }

    if let Some((_, id)) = focus.take()
        && let Some((pane, _)) = panes.close(id)
    {
        let (window, task) = window::open(window::Settings {
            position: main_window
                .position
                .map(|point| window::Position::Specific(point + Vector::new(20.0, 20.0)))
                .unwrap_or_default(),
            exit_on_close_request: false,
            min_size: Some(iced::Size::new(400.0, 300.0)),
            ..window::settings()
        });

        let (state, id) = pane_grid::State::new(pane);
        popout.insert(window, (state, WindowSpec::default()));

        return DockingOutcome {
            task: task.then(move |window| {
                Task::done(Message::Pane(window, pane::Message::PaneClicked(id)))
            }),
            stream_update: StreamUpdate::Refresh,
        };
    }

    DockingOutcome {
        task: Task::none(),
        stream_update: StreamUpdate::None,
    }
}

#[cfg(target_os = "windows")]
pub(super) fn dock_popout(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    focus: &mut Option<(window::Id, pane_grid::Pane)>,
    main: window::Id,
    source: window::Id,
    zone: crate::docking::Zone,
) -> DockingOutcome {
    return_popout(
        panes,
        popout,
        focus,
        main,
        source,
        PopoutPlacement::Edge(dock_edge(zone)),
    )
}

#[cfg(target_os = "windows")]
fn dock_edge(zone: crate::docking::Zone) -> pane_grid::Edge {
    match zone {
        crate::docking::Zone::Left => pane_grid::Edge::Left,
        crate::docking::Zone::Right => pane_grid::Edge::Right,
        crate::docking::Zone::Top => pane_grid::Edge::Top,
        crate::docking::Zone::Bottom => pane_grid::Edge::Bottom,
    }
}

#[cfg(target_os = "windows")]
pub(super) fn export_docking_pane(
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    source: window::Id,
) -> Option<(uuid::Uuid, data::Pane)> {
    let state = docking_pane(popout, source)?;
    Some((state.unique_id(), data::Pane::from(state)))
}

#[cfg(target_os = "windows")]
fn docking_pane(
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    source: window::Id,
) -> Option<&pane::State> {
    let (popup, _) = popout.get(&source)?;
    popup
        .iter()
        .next()
        .filter(|_| popup.len() == 1)
        .map(|(_, state)| state)
}

#[cfg(target_os = "windows")]
pub(super) fn docking_pane_id(
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    source: window::Id,
) -> Option<uuid::Uuid> {
    docking_pane(popout, source).map(pane::State::unique_id)
}

#[cfg(target_os = "windows")]
fn find_docking_pane(
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    pane: uuid::Uuid,
) -> Option<(window::Id, &pane::State)> {
    popout.keys().find_map(|&source| {
        let state = docking_pane(popout, source)?;
        (state.unique_id() == pane).then_some((source, state))
    })
}

#[cfg(target_os = "windows")]
pub(super) fn has_docking_pane(
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    pane: uuid::Uuid,
) -> bool {
    find_docking_pane(popout, pane).is_some()
}

#[cfg(target_os = "windows")]
pub(super) fn close_exported_pane(
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    focus: &mut Option<(window::Id, pane_grid::Pane)>,
    pane: uuid::Uuid,
    snapshot: &data::Pane,
) -> Option<DockingOutcome> {
    let Some((source, state)) = find_docking_pane(popout, pane) else {
        return Some(DockingOutcome {
            task: Task::none(),
            stream_update: StreamUpdate::None,
        });
    };
    let snapshot = serde_json::to_value(snapshot).ok()?;
    if serde_json::to_value(data::Pane::from(state)).ok()? != snapshot {
        return None;
    }
    popout.remove(&source);
    if focus.is_some_and(|(window, _)| window == source) {
        *focus = None;
    }
    Some(DockingOutcome {
        task: window::close(source),
        stream_update: StreamUpdate::Refresh,
    })
}

#[cfg(target_os = "windows")]
pub(super) fn import_docking_pane(
    panes: &mut pane_grid::State<pane::State>,
    focus: &mut Option<(window::Id, pane_grid::Pane)>,
    main: window::Id,
    zone: crate::docking::Zone,
    saved: data::Pane,
) -> Option<pane_grid::Pane> {
    if panes.maximized().is_some() || matches!(saved, data::Pane::Split { .. }) {
        return None;
    }
    let pane_grid::Configuration::Pane(state) = crate::layout::configuration(saved) else {
        return None;
    };
    let destination = reserve_docking_slot(panes, Some(dock_edge(zone)))?;
    *panes.get_mut(destination)? = state;
    *focus = Some((main, destination));
    Some(destination)
}

#[cfg(target_os = "windows")]
pub(super) fn docking_minimum(
    panes: &pane_grid::State<pane::State>,
) -> Option<crate::docking::Point> {
    use crate::docking::{GRID_GAP, PANE_MIN, Point};

    // Match PaneGrid's split-axis minimum calculation for the existing tree.
    fn minimum(node: &pane_grid::Node) -> Point {
        match node {
            pane_grid::Node::Pane(_) => Point(PANE_MIN, PANE_MIN),
            pane_grid::Node::Split { axis, a, b, .. } => {
                let Point(ax, ay) = minimum(a);
                let Point(bx, by) = minimum(b);
                match axis {
                    pane_grid::Axis::Horizontal => Point(ax.max(bx), ay + by + GRID_GAP),
                    pane_grid::Axis::Vertical => Point(ax + bx + GRID_GAP, ay.max(by)),
                }
            }
        }
    }

    panes.maximized().is_none().then(|| minimum(panes.layout()))
}

pub(super) fn return_popout(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    focus: &mut Option<(window::Id, pane_grid::Pane)>,
    main: window::Id,
    source: window::Id,
    placement: PopoutPlacement,
) -> DockingOutcome {
    if transfer_popout(panes, popout, focus, main, source, placement).is_none() {
        return DockingOutcome {
            task: Task::none(),
            stream_update: StreamUpdate::None,
        };
    }
    if !popout.contains_key(&source) {
        return DockingOutcome {
            task: window::close(source),
            stream_update: StreamUpdate::Refresh,
        };
    }
    #[cfg(target_os = "windows")]
    if popout[&source].0.len() == 1 {
        return DockingOutcome {
            task: window::docking::enable_popup(source),
            stream_update: StreamUpdate::Refresh,
        };
    }
    DockingOutcome {
        task: Task::none(),
        stream_update: StreamUpdate::Refresh,
    }
}

pub(super) fn transfer_popout(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    focus: &mut Option<(window::Id, pane_grid::Pane)>,
    main: window::Id,
    source: window::Id,
    placement: PopoutPlacement,
) -> Option<pane_grid::Pane> {
    if source == main {
        return None;
    }
    let (popup, _) = popout.get_mut(&source)?;
    let (source_pane, edge) = match placement {
        PopoutPlacement::Manual(pane) => (pane, None),
        #[cfg(any(target_os = "windows", test))]
        PopoutPlacement::Edge(edge) => {
            if popup.len() != 1 || panes.maximized().is_some() {
                return None;
            }
            (*popup.iter().next()?.0, Some(edge))
        }
    };
    popup.get(source_pane)?;

    // Reserve the destination before removing the original state. Moving a pane
    // to a grid edge uses iced's own root split operation.
    let destination = reserve_docking_slot(panes, edge)?;
    let destination_state = panes.get_mut(destination)?;
    if popup.len() == 1 {
        *destination_state = popup
            .panes
            .remove(&source_pane)
            .expect("validated popup pane");
        popout.remove(&source);
    } else if let Some((pane, _)) = popup.close(source_pane) {
        *destination_state = pane;
    } else {
        panes.close(destination);
        return None;
    }
    *focus = Some((main, destination));
    Some(destination)
}

fn reserve_docking_slot(
    grid: &mut pane_grid::State<pane::State>,
    edge: Option<pane_grid::Edge>,
) -> Option<pane_grid::Pane> {
    let target = grid.iter().last().map(|(&pane, _)| pane)?;
    let axis = match edge {
        Some(pane_grid::Edge::Left | pane_grid::Edge::Right) => pane_grid::Axis::Vertical,
        _ => pane_grid::Axis::Horizontal,
    };
    let (destination, _) = grid.split(axis, target, pane::State::new())?;
    if let Some(edge) = edge {
        grid.move_to_edge(destination, edge);
    }
    Some(destination)
}

#[cfg(test)]
mod redocking_tests {
    use super::*;
    use crate::{
        chart,
        connector::ResolvedStream,
        screen::dashboard::{Dashboard, pane},
        window,
    };
    use data::layout::WindowSpec;
    use exchange::{TickerInfo, adapter::StreamKind};
    use iced::widget::pane_grid::{self, Axis, Edge, Node};

    #[cfg(target_os = "windows")]
    #[test]
    fn docking_peer_import_keeps_source_until_receipt_and_preserves_configuration() {
        let main = window::Id::unique();
        let receiving_main = window::Id::unique();
        let mut source = Dashboard::empty(uuid::Uuid::new_v4());
        let mut destination = Dashboard::empty(uuid::Uuid::new_v4());
        let basis = data::chart::Basis::Time(exchange::Timeframe::M1);
        let pane = pane::State::from_config(
            pane::Content::Ladder(None),
            Vec::new(),
            data::layout::pane::Settings {
                selected_basis: Some(basis),
                ..Default::default()
            },
        );
        let unrelated = add_popout(&mut source, pane::State::new()).0;
        let (popup, _) = add_popout(&mut source, pane);

        let (pane_id, offer) = source.export_docking_pane(popup).unwrap();
        assert!(
            destination
                .import_docking_pane(receiving_main, crate::docking::Zone::Right, offer.clone())
                .is_some()
        );
        assert!(source.popout.contains_key(&popup));
        let (focused_window, focused_pane) = destination.focus.unwrap();
        assert_eq!(focused_window, receiving_main);
        assert_eq!(
            destination
                .panes
                .get(focused_pane)
                .unwrap()
                .settings
                .selected_basis,
            Some(basis)
        );
        assert!(matches!(
            destination.panes.layout(),
            Node::Split { axis: Axis::Vertical, b, .. } if matches!(**b, Node::Pane(pane) if pane == focused_pane)
        ));

        let _close = source.close_exported_pane(main, pane_id, &offer).unwrap();
        assert!(!source.popout.contains_key(&popup));
        assert!(source.popout.contains_key(&unrelated));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn docking_receipt_keeps_a_popout_edited_after_export() {
        let main = window::Id::unique();
        let mut dashboard = Dashboard::empty(uuid::Uuid::new_v4());
        let (popup, pane) = add_popout(
            &mut dashboard,
            pane::State::from_config(
                pane::Content::Ladder(None),
                Vec::new(),
                data::layout::pane::Settings::default(),
            ),
        );
        let (id, snapshot) = dashboard.export_docking_pane(popup).unwrap();
        let edited_basis = data::chart::Basis::Time(exchange::Timeframe::M1);
        dashboard
            .popout
            .get_mut(&popup)
            .unwrap()
            .0
            .get_mut(pane)
            .unwrap()
            .settings
            .selected_basis = Some(edited_basis);

        assert!(dashboard.close_exported_pane(main, id, &snapshot).is_none());
        assert_eq!(
            dashboard
                .get_pane(main, popup, pane)
                .unwrap()
                .settings
                .selected_basis,
            Some(edited_basis)
        );
    }

    fn add_popout(dashboard: &mut Dashboard, state: pane::State) -> (window::Id, pane_grid::Pane) {
        let window = window::Id::unique();
        let (grid, pane) = pane_grid::State::new(state);
        dashboard
            .popout
            .insert(window, (grid, WindowSpec::default()));
        (window, pane)
    }

    #[test]
    fn docking_moves_the_original_state_and_leaves_the_other_popout_open() {
        let main = window::Id::unique();
        let mut dashboard = Dashboard::empty(uuid::Uuid::new_v4());
        let mut pane = pane::State::new();
        let id = pane.unique_id();
        let basis = data::chart::Basis::Time(exchange::Timeframe::M1);
        pane.settings.selected_basis = Some(basis);
        let stream = StreamKind::Trades {
            ticker_info: TickerInfo::new(
                exchange::Ticker::new("BTCUSDT", exchange::adapter::Exchange::BinanceLinear),
                0.01,
                0.001,
                None,
            ),
        };
        pane.streams = ResolvedStream::Ready(vec![stream]);
        let (source, _) = add_popout(&mut dashboard, pane);
        let unrelated = pane::State::new();
        let unrelated_id = unrelated.unique_id();
        let (other, other_pane) = add_popout(&mut dashboard, unrelated);
        dashboard.focus = Some((other, other_pane));

        let placement = PopoutPlacement::Edge(Edge::Left);
        let destination = dashboard.transfer_popout(main, source, placement).unwrap();
        let docked = dashboard.panes.get(destination).unwrap();
        assert_eq!(docked.unique_id(), id);
        assert_eq!(docked.settings.selected_basis, Some(basis));
        assert_eq!(
            docked
                .streams
                .ready_iter()
                .unwrap()
                .copied()
                .collect::<Vec<_>>(),
            [stream]
        );
        assert_eq!(dashboard.focus, Some((main, destination)));
        assert_eq!(dashboard.popout.len(), 1);
        assert_eq!(
            dashboard
                .get_pane(main, other, other_pane)
                .unwrap()
                .unique_id(),
            unrelated_id
        );
        assert!(matches!(
            dashboard.panes.layout(),
            Node::Split { axis: Axis::Vertical, a, .. } if matches!(**a, Node::Pane(pane) if pane == destination)
        ));
        assert!(
            dashboard
                .transfer_popout(main, source, PopoutPlacement::Edge(Edge::Left))
                .is_none()
        );
        assert_eq!(dashboard.panes.len(), 2);
    }

    #[test]
    fn docking_with_an_invalid_destination_preserves_focus_and_source() {
        let main = window::Id::unique();
        let mut dashboard = Dashboard::empty(uuid::Uuid::new_v4());
        let target = *dashboard.panes.iter().next().unwrap().0;
        dashboard.panes.maximize(target);
        let (source, pane) = add_popout(&mut dashboard, pane::State::new());
        let original_id = dashboard.get_pane(main, source, pane).unwrap().unique_id();
        dashboard.focus = Some((source, pane));

        assert!(
            dashboard
                .transfer_popout(main, source, PopoutPlacement::Edge(Edge::Bottom))
                .is_none()
        );
        assert_eq!(dashboard.panes.maximized(), Some(target));
        assert_eq!(dashboard.focus, Some((source, pane)));
        assert_eq!(
            dashboard.get_pane(main, source, pane).unwrap().unique_id(),
            original_id
        );
    }

    #[test]
    fn docking_serializes_the_pane_once_in_the_receiving_grid() {
        let main = window::Id::unique();
        let mut dashboard = Dashboard::empty(uuid::Uuid::new_v4());
        let pane = pane::State::new();
        let (source, _) = add_popout(&mut dashboard, pane);
        assert!(
            dashboard
                .transfer_popout(main, source, PopoutPlacement::Edge(Edge::Bottom))
                .is_some()
        );

        let json = serde_json::to_vec(&data::Dashboard::from(&dashboard)).unwrap();
        let saved: data::Dashboard = serde_json::from_slice(&json).unwrap();
        use data::layout::pane::{Axis as SavedAxis, Pane as SavedPane};
        assert!(saved.popout.is_empty());
        assert!(matches!(saved.pane, SavedPane::Split {
            axis: SavedAxis::Horizontal, a, b, ..
        } if matches!(*a, SavedPane::Starter { link_group: None })
            && matches!(*b, SavedPane::Starter { link_group: None })));
    }

    #[test]
    fn docking_manual_merge_uses_clicked_pane_and_preserves_legacy_siblings() {
        let main = window::Id::unique();
        let mut dashboard = Dashboard::empty(uuid::Uuid::new_v4());
        let sibling = pane::State::new();
        let sibling_id = sibling.unique_id();
        let (source, first) = add_popout(&mut dashboard, sibling);
        let clicked = pane::State::new();
        let clicked_id = clicked.unique_id();
        let second = dashboard
            .popout
            .get_mut(&source)
            .unwrap()
            .0
            .split(Axis::Horizontal, first, clicked)
            .unwrap()
            .0;
        dashboard.focus = Some((source, first));

        assert!(
            dashboard
                .transfer_popout(main, source, PopoutPlacement::Edge(Edge::Bottom))
                .is_none()
        );
        let destination = dashboard
            .transfer_popout(main, source, PopoutPlacement::Manual(second))
            .unwrap();
        assert_eq!(
            dashboard.panes.get(destination).unwrap().unique_id(),
            clicked_id
        );
        assert_eq!(dashboard.focus, Some((main, destination)));
        assert_eq!(
            dashboard.get_pane(main, source, first).unwrap().unique_id(),
            sibling_id
        );
        assert!(
            dashboard
                .transfer_popout(main, source, PopoutPlacement::Manual(second))
                .is_none()
        );
        assert!(
            dashboard
                .transfer_popout(main, source, PopoutPlacement::Manual(first))
                .is_some()
        );
        assert!(dashboard.popout.is_empty());
    }

    #[test]
    fn docking_keeps_news_subscription_identity() {
        use iced::advanced::subscription::{Hasher, into_recipes};
        use std::hash::Hasher as _;

        let main = window::Id::unique();
        let mut dashboard = Dashboard::empty(uuid::Uuid::new_v4());
        let mut pane = pane::State::new();
        pane.content =
            pane::Content::News(chart::news::NewsTracker::new(data::news::Config::default()));
        let (source, _) = add_popout(&mut dashboard, pane);
        let subscriptions = |dashboard: &Dashboard| {
            into_recipes(dashboard.news_subscriptions(main, None))
                .into_iter()
                .map(|recipe| {
                    let mut hash = Hasher::default();
                    recipe.hash(&mut hash);
                    hash.finish()
                })
                .collect::<Vec<_>>()
        };
        let before = subscriptions(&dashboard);
        assert!(!before.is_empty());
        assert!(
            dashboard
                .transfer_popout(main, source, PopoutPlacement::Edge(Edge::Right))
                .is_some()
        );
        assert_eq!(subscriptions(&dashboard), before);
    }
}

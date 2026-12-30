pub use dashboard::Dashboard;
pub use pane::Pane;
use serde::{Deserialize, Serialize};

pub mod dashboard;
pub mod pane;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WorkspaceTemplateId {
    ScalpingOrderFlow,
    MarketStructure,
    OptionsIntelligence,
    FullWorkspace,
    Blank,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market: Option<exchange::SerTicker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_source: Option<WorkspaceTemplateId>,
    pub dashboard: Dashboard,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            id: None,
            name: "Default".to_string(),
            market: None,
            template_source: None,
            dashboard: Dashboard::default(),
        }
    }
}

impl Layout {
    pub fn market_ticker(&self) -> Option<exchange::Ticker> {
        self.market.as_ref().map(|ser| ser.ticker)
    }

    pub fn set_market_ticker(&mut self, ticker: Option<exchange::Ticker>) {
        self.market = ticker.map(exchange::SerTicker::from_parts);
    }

    pub fn pane_count(&self) -> usize {
        fn count(pane: &Pane) -> usize {
            match pane {
                Pane::Split { a, b, .. } => count(a) + count(b),
                _ => 1,
            }
        }

        count(&self.dashboard.pane)
            + self
                .dashboard
                .popout
                .iter()
                .map(|(pane, _)| count(pane))
                .sum::<usize>()
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct Window<T = f32> {
    pub width: T,
    pub height: T,
    pub pos_x: T,
    pub pos_y: T,
}

impl<T: Copy> Window<T> {
    pub fn size(&self) -> iced_core::Size<T> {
        iced_core::Size {
            width: self.width,
            height: self.height,
        }
    }

    pub fn position(&self) -> iced_core::Point<T> {
        iced_core::Point {
            x: self.pos_x,
            y: self.pos_y,
        }
    }
}

impl Default for Window<f32> {
    fn default() -> Self {
        Self {
            width: 1024.0,
            height: 768.0,
            pos_x: 0.0,
            pos_y: 0.0,
        }
    }
}

pub type WindowSpec = Window<f32>;

impl From<(&iced_core::Point, &iced_core::Size)> for WindowSpec {
    fn from((point, size): (&iced_core::Point, &iced_core::Size)) -> Self {
        Self {
            width: size.width,
            height: size.height,
            pos_x: point.x,
            pos_y: point.y,
        }
    }
}

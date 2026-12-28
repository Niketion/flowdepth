use data::chart::heatmap::{GroupedTrade, TradeBubbleConfig, TradeBubbleMode};
use exchange::unit::{Price, PriceStep, Qty, qty};

use crate::widget::chart::heatmap::scene::depth_grid::HeatmapPalette;
use crate::widget::chart::heatmap::view::ViewWindow;

pub const CIRCLE_VERTICES: &[[f32; 2]] = &[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
pub const CIRCLE_INDICES: &[u16] = &[0, 1, 2, 2, 3, 0];

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CircleInstance {
    pub y_world: f32,
    pub x_bin_rel: i32,
    pub x_frac: f32,
    pub radius_px: f32,
    _pad: f32,
    pub color: [f32; 4],
    pub style_3d: u32,
    pub qty: f32,
    pub is_sell: u32,
    _meta_pad_0: u32,
    _meta_pad_1: u32,
    pub price_units: i64,
}

impl CircleInstance {
    const R_MIN_PX: f32 = 1.5;
    const R_MAX_PX: f32 = 25.0;
    const ALPHA: f32 = 0.72;

    fn radius(bubbles: TradeBubbleConfig, quantity: Qty, max_quantity: Qty) -> f32 {
        match bubbles.mode {
            TradeBubbleMode::Fixed => f32::from(bubbles.diameter_px) / 2.0,
            TradeBubbleMode::ByVolume => {
                let q = quantity.max(qty::Qty::ZERO).to_f64();
                let t = (q / max_quantity.to_scale_or_one()).clamp(0.0, 1.0) as f32;
                let scale = f32::from(bubbles.scale_pct) / 100.0;
                Self::R_MIN_PX + t * (Self::R_MAX_PX - Self::R_MIN_PX) * scale
            }
        }
    }

    pub fn from_trade(
        trade: &GroupedTrade,
        bucket: i64,
        ref_bucket: i64,
        base_price: Price,
        step: PriceStep,
        y_anchor: Option<Price>,
        w: &ViewWindow,
        palette: &HeatmapPalette,
        max_trade_qty: Qty,
        bubbles: TradeBubbleConfig,
        style_3d: bool,
    ) -> Self {
        let x_bin_rel = (bucket - ref_bucket).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        let x_frac = 0.0;

        let y_world = w.y_center_for_price_texture_aligned(trade.price, base_price, step, y_anchor);

        let radius_px = Self::radius(bubbles, trade.qty, max_trade_qty);

        let rgba = if trade.is_sell {
            [
                palette.sell_rgb[0],
                palette.sell_rgb[1],
                palette.sell_rgb[2],
                Self::ALPHA,
            ]
        } else {
            [
                palette.buy_rgb[0],
                palette.buy_rgb[1],
                palette.buy_rgb[2],
                Self::ALPHA,
            ]
        };

        Self {
            y_world,
            x_bin_rel,
            x_frac,
            radius_px,
            _pad: 0.0,
            color: rgba,
            style_3d: u32::from(style_3d),
            qty: trade.qty.to_f32_lossy(),
            is_sell: u32::from(trade.is_sell),
            _meta_pad_0: 0,
            _meta_pad_1: 0,
            price_units: trade.price.units,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CircleInstance;

    #[test]
    fn gpu_attributes_keep_the_expected_offsets() {
        assert_eq!(std::mem::offset_of!(CircleInstance, y_world), 0);
        assert_eq!(std::mem::offset_of!(CircleInstance, color), 20);
        assert_eq!(std::mem::offset_of!(CircleInstance, style_3d), 36);
        assert_eq!(std::mem::size_of::<CircleInstance>(), 64);
    }
}

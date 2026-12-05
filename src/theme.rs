// theme.rs — Shared color palette.
//
// Kept separate from render.rs so the pre-rendered texture generator
// (textures.rs) does not depend on the renderer just to learn the colors.

use macroquad::color::Color;

use crate::pieces::PieceType;

/// Neon palette, indexed by PieceType::color_index().
pub const PIECE_COLORS: [Color; 7] = [
    Color::new(0.10, 0.95, 1.00, 1.0), // I  cyan
    Color::new(1.00, 0.85, 0.15, 1.0), // O  yellow
    Color::new(0.72, 0.35, 1.00, 1.0), // T  purple
    Color::new(0.20, 0.95, 0.45, 1.0), // S  green
    Color::new(1.00, 0.25, 0.35, 1.0), // Z  red
    Color::new(0.30, 0.50, 1.00, 1.0), // J  blue
    Color::new(1.00, 0.60, 0.15, 1.0), // L  orange
];

pub fn piece_color(kind: PieceType) -> Color {
    PIECE_COLORS[kind.color_index()]
}

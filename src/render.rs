// render.rs — All drawing. Neon "gem" blocks, gradient backgrounds, drifting
// dust, ghost pieces, particle effects, animated title, and the HUD.
//
// The gem / glow / ghost / background / panel artwork is pre-rendered once at
// startup (see textures.rs) and blitted here, which keeps the per-frame cost
// to one draw call per block and gives perfectly antialiased rounded shapes.
//
// macroquad 0.4 notes:
//   - draw_text takes font_size as f32
//   - draw_line / draw_rectangle_lines take (thickness, color) in that order
//   - there is no built-in rounded rectangle; panels are baked textures

use macroquad::prelude::*;

use crate::fx::Fx;
use crate::game::{
    Game, GameState, Piece, BOARD_H, BOARD_W, CLEAR_DURATION, HIDDEN_ROWS, PREVIEW_COUNT,
    VISIBLE_ROWS,
};
use crate::pieces::PieceType;
use crate::textures::{Textures, GEM, GLOW};
use crate::theme::PIECE_COLORS;
use crate::title_art::TitleArt;

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

pub struct Layout {
    pub cell: f32,
    pub field_x: f32,
    pub field_y: f32,
    pub field_w: f32,
    pub field_h: f32,
    pub panel_w: f32,
    pub left_panel_x: f32,
    pub right_panel_x: f32,
}

impl Layout {
    pub fn new(sw: f32, sh: f32) -> Self {
        let margin = sh * 0.07;
        let avail_h = sh - margin * 2.0;
        let mut cell = avail_h / VISIBLE_ROWS as f32;
        let max_field_w = sw * 0.40;
        cell = cell.min(max_field_w / BOARD_W as f32);
        let field_w = cell * BOARD_W as f32;
        let field_h = cell * VISIBLE_ROWS as f32;
        let panel_w = cell * 3.1;
        let gap = cell * 0.6;
        let total_w = panel_w * 2.0 + gap * 2.0 + field_w;
        let start_x = (sw - total_w) / 2.0;
        let left_panel_x = start_x;
        let field_x = start_x + panel_w + gap;
        let right_panel_x = field_x + field_w + gap;
        let field_y = (sh - field_h) / 2.0;
        Layout {
            cell,
            field_x,
            field_y,
            field_w,
            field_h,
            panel_w,
            left_panel_x,
            right_panel_x,
        }
    }
}

fn cell_to_screen(layout: &Layout, bx: i32, by: i32, ox: f32, oy: f32) -> (f32, f32) {
    let x = layout.field_x + bx as f32 * layout.cell + ox;
    let y = layout.field_y + (by - HIDDEN_ROWS as i32) as f32 * layout.cell + oy;
    (x, y)
}

/// Center of a board cell in screen space (no shake offset). Used by FX.
pub fn cell_center(layout: &Layout, bx: i32, by: i32) -> (f32, f32) {
    let (x, y) = cell_to_screen(layout, bx, by, 0.0, 0.0);
    (x + layout.cell / 2.0, y + layout.cell / 2.0)
}

// ---------------------------------------------------------------------------
// Text helpers
// ---------------------------------------------------------------------------

fn text_width(text: &str, size: f32) -> f32 {
    // u16 font sizes saturate well above any real use; clamp for clarity.
    measure_text(text, None, (size.clamp(1.0, 65535.0)) as u16, 1.0).width
}

fn draw_text_c(text: &str, cx: f32, baseline_y: f32, size: f32, color: Color) {
    let w = text_width(text, size);
    draw_text(text, cx - w / 2.0, baseline_y, size, color);
}

/// Largest font size at or below `max_size` whose text fits `max_w`.
fn fit_text_size(text: &str, max_size: f32, max_w: f32) -> f32 {
    // Floor guard: a non-positive or NaN max_size would otherwise reach the
    // u16 font-size cast as 0.
    let mut size = max_size.clamp(1.0, 65535.0);
    while size > 6.0 && text_width(text, size) > max_w {
        size *= 0.9;
    }
    size
}

/// Draw centered text, shrinking the font until it fits `max_w`. Used for the
/// score readout, which can outgrow the panel at high scores.
fn draw_text_fit(text: &str, cx: f32, baseline_y: f32, max_size: f32, max_w: f32, color: Color) {
    let size = fit_text_size(text, max_size, max_w);
    draw_text_c(text, cx, baseline_y, size, color);
}

/// Cap for the outline grid half-width in pixels. The title's outline
/// thickness is derived from the window height, and the square grid is
/// O(thickness^2) draws; without a cap, 4K is ~9,000 text draws per frame.
const MAX_OUTLINE_STEPS: i32 = 8;

/// Outline-only pass: the text drawn as a grid of offset copies.
fn draw_text_outline_only(
    text: &str,
    cx: f32,
    baseline_y: f32,
    size: f32,
    outline: Color,
    thickness: f32,
) {
    let steps = (thickness.ceil() as i32).min(MAX_OUTLINE_STEPS);
    if steps <= 0 {
        return;
    }
    // Measure once instead of once per outline copy: the title's outline can
    // otherwise call measure_text hundreds of times per letter per frame.
    let x = cx - text_width(text, size) / 2.0;
    for i in -steps..=steps {
        for j in -steps..=steps {
            if i != 0 || j != 0 {
                draw_text(text, x + i as f32, baseline_y + j as f32, size, outline);
            }
        }
    }
}

fn draw_text_outline(
    text: &str,
    cx: f32,
    baseline_y: f32,
    size: f32,
    color: Color,
    outline: Color,
    thickness: f32,
) {
    draw_text_outline_only(text, cx, baseline_y, size, outline, thickness);
    draw_text_c(text, cx, baseline_y, size, color);
}

// ---------------------------------------------------------------------------
// Blocks
// ---------------------------------------------------------------------------

/// The glow texture is (GEM + 2*GLOW_PAD) texels wide with the gem shape
/// centered in the middle GEM texels, so blitting it at `size * GLOW/GEM`
/// keeps the halo aligned with a gem blitted at `size`.
const GLOW_SCALE: f32 = GLOW as f32 / GEM as f32;

fn draw_block(tex: &Textures, x: f32, y: f32, size: f32, color_idx: usize, glow: bool) {
    if glow {
        let gs = size * GLOW_SCALE;
        draw_texture_ex(
            &tex.glows[color_idx],
            x + size / 2.0 - gs / 2.0,
            y + size / 2.0 - gs / 2.0,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(gs, gs)),
                ..DrawTextureParams::default()
            },
        );
    }
    draw_texture_ex(
        &tex.gems[color_idx],
        x,
        y,
        WHITE,
        DrawTextureParams {
            dest_size: Some(vec2(size, size)),
            ..DrawTextureParams::default()
        },
    );
}

/// Clearing blocks shrink and fade with a quadratic ease, washed toward white
/// and finished with a bright inset flash during the first half of the anim.
/// The wash/flash layers are the white gem silhouette blended OVER the gem:
/// draw_texture_ex tint is multiplicative and can never brighten, so the
/// brightening has to be an over-blend of a genuinely white texture.
fn draw_block_clearing(tex: &Textures, x: f32, y: f32, size: f32, color_idx: usize, prog: f32) {
    let fade = (1.0 - prog) * (1.0 - prog);
    let s = size * (1.0 - prog * 0.5);
    let inset = (size - s) * 0.5;
    let params = DrawTextureParams {
        dest_size: Some(vec2(s, s)),
        ..DrawTextureParams::default()
    };
    // Base gem: own color, fading out.
    draw_texture_ex(
        &tex.gems[color_idx],
        x + inset,
        y + inset,
        Color::new(1.0, 1.0, 1.0, fade),
        params.clone(),
    );
    // White wash: grows as the animation progresses, then tails back to 0 so
    // the composite fades out smoothly instead of popping when the rows are
    // removed on the final frame.
    let wash = prog * 0.8 * (1.0 - prog).max(0.0).sqrt();
    if wash > 0.0 {
        draw_texture_ex(
            &tex.gem_silhouette,
            x + inset,
            y + inset,
            Color::new(1.0, 1.0, 1.0, wash),
            params.clone(),
        );
    }
    // White flash: bright full-block burst, strongest on the first frame.
    if prog < 0.5 {
        let flash = 1.0 - prog * 2.0;
        draw_texture_ex(
            &tex.gem_silhouette,
            x + inset,
            y + inset,
            Color::new(1.0, 1.0, 1.0, flash * 0.75),
            params.clone(),
        );
    }
}

fn draw_piece(tex: &Textures, p: Piece, layout: &Layout, ox: f32, oy: f32, glow: bool) {
    let color_idx = p.kind.color_index();
    for &(cx, cy) in p.kind.cells(p.rot).iter() {
        let bx = p.x + cx;
        let by = p.y + cy;
        if by < HIDDEN_ROWS as i32 {
            continue;
        }
        let (x, y) = cell_to_screen(layout, bx, by, ox, oy);
        draw_block(tex, x, y, layout.cell, color_idx, glow);
    }
}

fn draw_ghost(tex: &Textures, gp: &Piece, layout: &Layout, ox: f32, oy: f32) {
    let color_idx = gp.kind.color_index();
    for &(cx, cy) in gp.kind.cells(gp.rot).iter() {
        let bx = gp.x + cx;
        let by = gp.y + cy;
        if by < HIDDEN_ROWS as i32 {
            continue;
        }
        let (x, y) = cell_to_screen(layout, bx, by, ox, oy);
        draw_texture_ex(
            &tex.ghosts[color_idx],
            x,
            y,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(layout.cell, layout.cell)),
                ..DrawTextureParams::default()
            },
        );
    }
}

/// Draw a piece centered in a box of the given size (for HOLD / NEXT previews).
fn draw_piece_preview(tex: &Textures, kind: PieceType, cx: f32, cy: f32, box_size: f32, dim: bool) {
    let cells = kind.cells(0);
    // bounding box of the piece
    let mut min_x = i32::MAX;
    let mut max_x = i32::MIN;
    let mut min_y = i32::MAX;
    let mut max_y = i32::MIN;
    for &(x, y) in cells.iter() {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let pw = (max_x - min_x + 1) as f32;
    let ph = (max_y - min_y + 1) as f32;
    let cell = (box_size * 0.8 / pw.max(ph)).min(box_size / 4.5);
    let start_x = cx - (pw * cell) / 2.0;
    let start_y = cy - (ph * cell) / 2.0;
    let alpha = if dim { 0.35 } else { 1.0 };
    let tint = Color::new(1.0, 1.0, 1.0, alpha);
    for &(x, y) in cells.iter() {
        let px = start_x + (x - min_x) as f32 * cell;
        let py = start_y + (y - min_y) as f32 * cell;
        draw_texture_ex(
            tex.gem(kind),
            px,
            py,
            tint,
            DrawTextureParams {
                dest_size: Some(vec2(cell, cell)),
                ..DrawTextureParams::default()
            },
        );
    }
}

// ---------------------------------------------------------------------------
// Background
// ---------------------------------------------------------------------------

pub fn draw_background(tex: &Textures, time: f32) {
    let sw = screen_width();
    let sh = screen_height();

    // Baked gradient + vignette, stretched to the screen.
    draw_texture_ex(
        &tex.background,
        0.0,
        0.0,
        WHITE,
        DrawTextureParams {
            dest_size: Some(vec2(sw, sh)),
            ..DrawTextureParams::default()
        },
    );

    // drifting dust
    for i in 0..70 {
        let h1 = (i as f32 * 12.9898).sin() * 43_758.547;
        let h2 = (i as f32 * 78.233).sin() * 12_345.679;
        let fx = h1.fract().abs();
        let fy = h2.fract().abs();
        let speed = 8.0 + fx * 22.0;
        let y = sh - ((time * speed + fy * sh * 3.0) % (sh + 20.0)) + 10.0;
        let x = fx * sw + (time * 0.4 + fy * std::f32::consts::TAU).sin() * 14.0;
        let a = 0.05 + fy * 0.12;
        let r = 1.0 + fx * 2.2;
        draw_circle(x, y, r, Color::new(0.55, 0.75, 1.0, a));
    }
}

/// Field panel fill and border are opaque so a 9-slice can be drawn without
/// translucent seams where the pieces meet. The values approximate the old
/// 0.82-alpha fill and 0.5-alpha border composited over the dark background.
const FIELD_FILL: Color = Color::new(0.01, 0.015, 0.045, 1.0);
const FIELD_BORDER: Color = Color::new(0.18, 0.28, 0.52, 1.0);
/// Middle section of the 9-slice texture. The edges/corners are at least as
/// large as the panel radius plus border, so the middle is a solid fill.
const FIELD_PANEL_MIDDLE: f32 = 40.0;

fn draw_panel_part(tex: &Texture2D, src: Rect, dst: Rect) {
    draw_texture_ex(
        tex,
        dst.x,
        dst.y,
        WHITE,
        DrawTextureParams {
            dest_size: Some(vec2(dst.w, dst.h)),
            source: Some(src),
            ..Default::default()
        },
    );
}

fn draw_nine_slice(tex: &Texture2D, x: f32, y: f32, w: f32, h: f32, edge: f32) {
    let tw = tex.width();
    let th = tex.height();
    let mw = tw - edge * 2.0;
    let mh = th - edge * 2.0;
    // Tiny windows cannot fit two corners; fall back to a stretched blit.
    if mw <= 0.0 || mh <= 0.0 || w <= edge * 2.0 || h <= edge * 2.0 {
        draw_texture_ex(
            tex,
            x,
            y,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(w.max(1.0), h.max(1.0))),
                ..Default::default()
            },
        );
        return;
    }
    let dw = w - edge * 2.0;
    let dh = h - edge * 2.0;

    let part = |sx, sy, sw, sh, dx, dy, dw, dh| {
        draw_panel_part(tex, Rect::new(sx, sy, sw, sh), Rect::new(dx, dy, dw, dh));
    };
    part(edge, edge, mw, mh, x + edge, y + edge, dw, dh);
    part(0.0, 0.0, edge, edge, x, y, edge, edge);
    part(edge, 0.0, mw, edge, x + edge, y, dw, edge);
    part(tw - edge, 0.0, edge, edge, x + w - edge, y, edge, edge);
    part(0.0, edge, edge, mh, x, y + edge, edge, dh);
    part(tw - edge, edge, edge, mh, x + w - edge, y + edge, edge, dh);
    part(0.0, th - edge, edge, edge, x, y + h - edge, edge, edge);
    part(edge, th - edge, mw, edge, x + edge, y + h - edge, dw, edge);
    part(
        tw - edge,
        th - edge,
        edge,
        edge,
        x + w - edge,
        y + h - edge,
        edge,
        edge,
    );
}

fn draw_field_panel(tex: &Textures, layout: &Layout, ox: f32, oy: f32) {
    let pad = layout.cell * 0.25;
    // Match the old corner radius (the panel was inset by `pad`). The texture
    // is tiny and cached per radius, so resizing no longer generates a
    // field-sized panel texture.
    let radius = pad.clamp(6.0, 24.0);
    let edge = (radius + 4.0).ceil();
    let tex_size = (edge * 2.0 + FIELD_PANEL_MIDDLE).ceil();
    let t = tex.panel(tex_size, tex_size, radius, FIELD_FILL, FIELD_BORDER, 2.0);
    draw_nine_slice(
        &t,
        layout.field_x - pad + ox,
        layout.field_y - pad + oy,
        layout.field_w + pad * 2.0,
        layout.field_h + pad * 2.0,
        edge,
    );
}

fn draw_grid(tex: &Textures, layout: &Layout, ox: f32, oy: f32) {
    let _ = tex;
    let gc = Color::new(1.0, 1.0, 1.0, 0.10);
    // 0..=BOARD_W so the right edge of the field gets a line too.
    for c in 0..=BOARD_W {
        let x = layout.field_x + c as f32 * layout.cell + ox;
        draw_line(
            x,
            layout.field_y + oy,
            x,
            layout.field_y + layout.field_h + oy,
            1.0,
            gc,
        );
    }
    for r in 0..=VISIBLE_ROWS {
        let y = layout.field_y + r as f32 * layout.cell + oy;
        draw_line(
            layout.field_x + ox,
            y,
            layout.field_x + layout.field_w + ox,
            y,
            1.0,
            gc,
        );
    }
}

// ---------------------------------------------------------------------------
// Particles & popups
// ---------------------------------------------------------------------------

fn draw_particles(fx: &Fx, ox: f32, oy: f32) {
    for p in fx.particles.iter() {
        let t = (p.life / p.max_life).clamp(0.0, 1.0);
        let a = t * p.color.a;
        let s = p.size * (0.5 + t * 0.5);
        draw_rectangle(
            p.x + ox - s * 0.5,
            p.y + oy - s * 0.5,
            s,
            s,
            Color::new(p.color.r, p.color.g, p.color.b, a),
        );
    }
}

fn draw_popups(fx: &Fx, ox: f32, oy: f32) {
    for p in fx.popups.iter() {
        let t = (p.life / p.max_life).clamp(0.0, 1.0);
        let a = t.min(1.0);
        let size = p.size * (0.8 + 0.2 * t);
        draw_text_outline(
            &p.text,
            p.x + ox,
            p.y + oy,
            size,
            Color::new(p.color.r, p.color.g, p.color.b, a),
            Color::new(0.0, 0.0, 0.0, a * 0.8),
            1.5,
        );
    }
}

// ---------------------------------------------------------------------------
// Side panels
// ---------------------------------------------------------------------------

fn panel_box(tex: &Textures, x: f32, y: f32, w: f32, h: f32) {
    let t = tex.panel(
        w,
        h,
        10.0,
        Color::new(0.02, 0.03, 0.08, 0.75),
        Color::new(0.35, 0.55, 1.0, 0.35),
        1.5,
    );
    draw_texture_ex(&t, x, y, WHITE, DrawTextureParams::default());
}

fn draw_side_panels(tex: &Textures, game: &Game, layout: &Layout, time: f32) {
    let pw = layout.panel_w;
    let fy = layout.field_y;

    // ---- Left panel: HOLD + controls ----
    let lx = layout.left_panel_x;
    let hold_h = pw * 0.9;
    panel_box(tex, lx, fy, pw, hold_h);
    draw_text_c(
        "HOLD",
        lx + pw / 2.0,
        fy + pw * 0.22,
        pw * 0.16,
        Color::new(0.7, 0.8, 1.0, 0.9),
    );
    if let Some(kind) = game.hold {
        draw_piece_preview(
            tex,
            kind,
            lx + pw / 2.0,
            fy + hold_h * 0.58,
            pw * 0.8,
            game.hold_used,
        );
    }

    // controls list
    let cy = fy + hold_h + pw * 0.35;
    let controls = [
        ("LEFT/RIGHT", "Move"),
        ("DOWN", "Soft Drop"),
        ("SPACE", "Hard Drop"),
        ("UP / X", "Rotate CW"),
        ("Z", "Rotate CCW"),
        ("C", "Hold"),
        ("P / ESC", "Pause"),
        ("M", "Mute"),
    ];
    let mut yy = cy;
    let line_h = pw * 0.24;
    let key_size = pw * 0.13;
    let label_size = pw * 0.13;
    for (key, label) in controls.iter() {
        draw_text(
            key,
            lx + pw * 0.08,
            yy,
            key_size,
            Color::new(0.5, 0.9, 1.0, 0.9),
        );
        draw_text(
            label,
            lx + pw * 0.08,
            yy + line_h * 0.55,
            label_size,
            Color::new(0.75, 0.8, 0.9, 0.6),
        );
        yy += line_h * 1.35;
    }

    // ---- Right panel: NEXT + stats ----
    let rx = layout.right_panel_x;
    let next_h = pw * 2.6;
    panel_box(tex, rx, fy, pw, next_h);
    draw_text_c(
        "NEXT",
        rx + pw / 2.0,
        fy + pw * 0.22,
        pw * 0.16,
        Color::new(0.7, 0.8, 1.0, 0.9),
    );
    // preview pieces
    let preview_cell = pw * 0.16;
    let mut py = fy + pw * 0.42;
    for (i, kind) in game.queue.iter().take(PREVIEW_COUNT).enumerate() {
        let scale = if i == 0 { 1.0 } else { 0.8 };
        draw_piece_preview(
            tex,
            *kind,
            rx + pw / 2.0,
            py + preview_cell * 1.2,
            pw * 0.7 * scale,
            false,
        );
        py += preview_cell * 2.1 * scale;
    }

    // stats
    let sy = fy + next_h + pw * 0.35;
    let stat_size = pw * 0.15;
    let val_size = pw * 0.22;
    let mut syy = sy;
    let row = pw * 0.62;

    draw_text_c(
        "SCORE",
        rx + pw / 2.0,
        syy,
        stat_size,
        Color::new(0.6, 0.7, 0.9, 0.8),
    );
    syy += row * 0.42;
    draw_text_fit(
        &format!("{}", game.score),
        rx + pw / 2.0,
        syy,
        val_size,
        pw * 0.9,
        Color::new(1.0, 1.0, 1.0, 1.0),
    );
    syy += row;

    // level / lines side by side
    draw_text_c(
        "LEVEL",
        rx + pw * 0.28,
        syy,
        stat_size,
        Color::new(0.6, 0.7, 0.9, 0.8),
    );
    draw_text_c(
        "LINES",
        rx + pw * 0.75,
        syy,
        stat_size,
        Color::new(0.6, 0.7, 0.9, 0.8),
    );
    syy += row * 0.42;
    draw_text_c(
        &format!("{}", game.level),
        rx + pw * 0.28,
        syy,
        val_size,
        Color::new(1.0, 1.0, 1.0, 1.0),
    );
    draw_text_c(
        &format!("{}", game.lines),
        rx + pw * 0.75,
        syy,
        val_size,
        Color::new(1.0, 1.0, 1.0, 1.0),
    );
    syy += row;

    // time
    let mins = (game.elapsed / 60.0) as u32;
    let secs = (game.elapsed % 60.0) as u32;
    draw_text_c(
        "TIME",
        rx + pw / 2.0,
        syy,
        stat_size,
        Color::new(0.6, 0.7, 0.9, 0.8),
    );
    syy += row * 0.42;
    draw_text_c(
        &format!("{:02}:{:02}", mins, secs),
        rx + pw / 2.0,
        syy,
        val_size,
        Color::new(1.0, 1.0, 1.0, 1.0),
    );
    syy += row;

    // combo / b2b indicators
    let mut badges = Vec::new();
    if game.combo > 0 {
        badges.push(format!("COMBO x{}", game.combo));
    }
    if game.b2b_active {
        badges.push("B2B".to_string());
    }
    let mut bx = rx + pw * 0.5;
    for (i, b) in badges.iter().enumerate() {
        let pulse = 0.75 + 0.25 * (time * 4.0).sin();
        let col = if i == 0 {
            Color::new(0.2, 1.0, 0.6, pulse)
        } else {
            Color::new(1.0, 0.5, 0.2, pulse)
        };
        let badge_size = pw * 0.13;
        let bw = text_width(b, badge_size) + pw * 0.16;
        panel_badge(
            tex,
            Rect::new(bx - bw / 2.0, syy, bw, pw * 0.3),
            b,
            col,
            badge_size,
            pulse,
        );
        bx += bw + pw * 0.1;
        if bx > rx + pw {
            bx = rx + pw * 0.5;
            syy += pw * 0.36;
        }
    }
}

fn panel_badge(tex: &Textures, rect: Rect, text: &str, color: Color, size: f32, pulse: f32) {
    // Border is baked at full alpha and pulsed via the draw tint, so the
    // texture cache key stays stable across frames.
    let t = tex.panel(
        rect.w,
        rect.h,
        rect.h * 0.5,
        Color::new(0.02, 0.03, 0.08, 0.8),
        Color::new(color.r, color.g, color.b, 0.75),
        1.5,
    );
    draw_texture_ex(
        &t,
        rect.x,
        rect.y,
        Color::new(1.0, 1.0, 1.0, pulse),
        DrawTextureParams::default(),
    );
    draw_text_c(
        text,
        rect.x + rect.w / 2.0,
        rect.y + rect.h * 0.68,
        size,
        color,
    );
}

// ---------------------------------------------------------------------------
// Main game render
// ---------------------------------------------------------------------------

pub fn draw_game(game: &Game, fx: &Fx, layout: &Layout, time: f32, tex: &Textures) {
    draw_background(tex, time);
    // Freeze the screen-shake offset while paused so the playfield stays
    // stable behind the PAUSED overlay. fx still decays shake in the
    // background, so there is no residual shake when play resumes.
    let (ox, oy) = if game.state == GameState::Paused {
        (0.0, 0.0)
    } else {
        fx.shake_offset(time)
    };

    draw_field_panel(tex, layout, ox, oy);
    draw_grid(tex, layout, ox, oy);

    // locked blocks
    for by in HIDDEN_ROWS..BOARD_H {
        for bx in 0..BOARD_W {
            let v = game.board_cell(bx, by as i32);
            if v != 0 {
                let color_idx = ((v - 1) as usize).min(6);
                let (x, y) = cell_to_screen(layout, bx, by as i32, ox, oy);
                // Gate on clearing_rows (not the state) so the fade stays
                // frozen in place when the player pauses mid-clear.
                if !game.clearing_rows.is_empty() && game.clearing_rows.contains(&by) {
                    let prog = (game.clear_timer / CLEAR_DURATION).clamp(0.0, 1.0);
                    draw_block_clearing(tex, x, y, layout.cell, color_idx, prog);
                } else {
                    draw_block(tex, x, y, layout.cell, color_idx, false);
                }
            }
        }
    }

    // ghost + current piece
    if game.state == GameState::Playing || game.state == GameState::Paused {
        if let Some(gp) = game.ghost() {
            draw_ghost(tex, &gp, layout, ox, oy);
        }
        if let Some(p) = game.current {
            draw_piece(tex, p, layout, ox, oy, true);
        }
    }

    // Side panels first, then particles on top so bursts stay visible even
    // when they drift over the HUD.
    draw_side_panels(tex, game, layout, time);
    draw_particles(fx, ox, oy);
    draw_popups(fx, ox, oy);

    if fx.flash > 0.01 {
        draw_rectangle(
            0.0,
            0.0,
            screen_width(),
            screen_height(),
            Color::new(1.0, 1.0, 1.0, fx.flash * 0.55),
        );
    }
}

// ---------------------------------------------------------------------------
// Title screen
// ---------------------------------------------------------------------------

pub fn draw_title(time: f32, high_score: u64, tex: &Textures, art: &TitleArt) {
    draw_background(tex, time);
    let sw = screen_width();
    let sh = screen_height();
    let cx = sw / 2.0;

    // Animated logo: "TETRIS" with per-letter colors and a gentle wave.
    //
    // Two-pass draw: every letter's outline copies go down first, then every
    // letter's fill. Drawing outline-then-fill per letter (the naive way)
    // lets a later letter's outline smudge the previous letter's fill.
    let logo = "TETRIS";
    // Keep the logo inside narrow/tall windows as well as ultrawide ones.
    let size = fit_text_size(logo, sh * 0.14, sw * 0.90);
    let total_w = text_width(logo, size);
    let mut letters: Vec<f32> = Vec::new();
    let mut x = cx - total_w / 2.0;
    for ch in logo.chars() {
        letters.push(x);
        x += text_width(&ch.to_string(), size);
    }
    debug_assert_eq!(art.len(), letters.len(), "title art/glyph mismatch");
    let outline = Color::new(0.02, 0.02, 0.06, 0.9);
    // The per-letter logo art is baked; only the wave and color vary per
    // frame. Two passes keep a later letter's outline from smudging an
    // earlier letter's fill.
    for (i, &x) in letters.iter().enumerate() {
        let wave = (time * 2.0 + i as f32 * 0.6).sin() * sh * 0.012;
        art.draw_outline(i, x, sh * 0.30, wave, size, outline);
    }
    for (i, &x) in letters.iter().enumerate() {
        let color = PIECE_COLORS[i % 7];
        let wave = (time * 2.0 + i as f32 * 0.6).sin() * sh * 0.012;
        art.draw_fill(i, x, sh * 0.30, wave, size, color);
    }

    // subtitle
    draw_text_fit(
        "RUST  EDITION",
        cx,
        sh * 0.40,
        sh * 0.030,
        sw * 0.90,
        Color::new(0.6, 0.8, 1.0, 0.9),
    );

    // prompt (pulsing; absolute-value sine so it never goes fully dark)
    let pulse = 0.6 + 0.4 * (time * 2.5).sin().abs();
    draw_text_fit(
        "PRESS  ENTER  OR  SPACE  TO  START",
        cx,
        sh * 0.58,
        sh * 0.035,
        sw * 0.90,
        Color::new(1.0, 1.0, 1.0, pulse),
    );

    if high_score > 0 {
        draw_text_fit(
            &format!("HIGH SCORE  {}", high_score),
            cx,
            sh * 0.66,
            sh * 0.026,
            sw * 0.90,
            Color::new(1.0, 0.85, 0.3, 0.9),
        );
    }

    // controls footer
    let footer =
        "LEFT/RIGHT Move    UP/X Rotate    Z Rotate CCW    SPACE Hard Drop    C Hold    P Pause    M Mute";
    draw_text_fit(
        footer,
        cx,
        sh * 0.90,
        sh * 0.020,
        sw * 0.95,
        Color::new(0.6, 0.7, 0.9, 0.6),
    );
}

// ---------------------------------------------------------------------------
// Overlays
// ---------------------------------------------------------------------------

/// `fade` (0..1) fades the whole overlay in after the pause trigger.
pub fn draw_pause_overlay(fade: f32) {
    let fade = fade.clamp(0.0, 1.0);
    let sw = screen_width();
    let sh = screen_height();
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.0, 0.0, 0.05, 0.6 * fade));
    let title_size = fit_text_size("PAUSED", sh * 0.09, sw * 0.90);
    draw_text_outline(
        "PAUSED",
        sw / 2.0,
        sh * 0.46,
        title_size,
        Color::new(1.0, 1.0, 1.0, fade),
        Color::new(0.1, 0.2, 0.5, 0.9 * fade),
        3.0,
    );
    draw_text_fit(
        "Press P or ESC to resume",
        sw / 2.0,
        sh * 0.56,
        sh * 0.028,
        sw * 0.90,
        Color::new(0.8, 0.85, 1.0, 0.8 * fade),
    );
}

/// `reveal` (0..1) fades the whole overlay in after the game-over trigger;
/// `time` drives the high-score pulse (injected so the function stays pure).
pub fn draw_gameover_overlay(
    game: &Game,
    high_score: u64,
    is_new_record: bool,
    reveal: f32,
    time: f32,
) {
    let reveal = reveal.clamp(0.0, 1.0);
    let sw = screen_width();
    let sh = screen_height();
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.02, 0.0, 0.05, 0.72 * reveal));

    let title_size = fit_text_size("GAME  OVER", sh * 0.10, sw * 0.90);
    draw_text_outline(
        "GAME  OVER",
        sw / 2.0,
        sh * 0.34,
        title_size,
        Color::new(1.0, 0.3, 0.35, reveal),
        Color::new(0.2, 0.0, 0.05, 0.9 * reveal),
        3.0,
    );

    if is_new_record {
        let pulse = (0.7 + 0.3 * (time * 5.0).sin()) * reveal;
        draw_text_fit(
            "* NEW HIGH SCORE *",
            sw / 2.0,
            sh * 0.44,
            sh * 0.035,
            sw * 0.90,
            Color::new(1.0, 0.85, 0.2, pulse),
        );
    }

    let stats = [
        ("SCORE", format!("{}", game.score)),
        ("BEST", format!("{}", high_score)),
        ("LINES", format!("{}", game.lines)),
        ("LEVEL", format!("{}", game.level)),
        ("PIECES", format!("{}", game.pieces_placed)),
    ];
    let mut y = sh * 0.52;
    for (label, value) in stats.iter() {
        draw_text_c(
            label,
            sw / 2.0 - sw * 0.06,
            y,
            sh * 0.026,
            Color::new(0.6, 0.7, 0.9, 0.8 * reveal),
        );
        draw_text_c(
            value,
            sw / 2.0 + sw * 0.06,
            y,
            sh * 0.026,
            Color::new(1.0, 1.0, 1.0, reveal),
        );
        y += sh * 0.045;
    }

    draw_text_fit(
        "Press R or Enter to play again  -  ESC for menu",
        sw / 2.0,
        sh * 0.80,
        sh * 0.026,
        sw * 0.90,
        Color::new(0.8, 0.85, 1.0, 0.85 * reveal),
    );
}

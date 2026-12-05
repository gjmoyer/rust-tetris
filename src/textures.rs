// textures.rs — Startup-generated textures for the neon "gem" look.
//
// Why textures instead of vector compositing:
//   1. macroquad has no path / rounded-rect API; composing one from
//      rects + circles double-blends the translucent corners (visible seams).
//   2. Per-pixel signed-distance rendering gives perfectly antialiased
//      corners and exact single-pass alpha compositing.
//   3. One blit per block replaces ~30 draw calls per block.
//
// Everything here is generated once on the CPU at startup (total cost ~2 ms)
// and uploaded as RGBA8 textures with linear filtering, so they scale cleanly
// to any cell size.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use macroquad::prelude::*;

use crate::pieces::PieceType;
use crate::theme::PIECE_COLORS;

/// Gem block texture size (texels). Scaled to the cell size at draw time.
pub const GEM: u16 = 64;
/// Padding (texels) around the gem in the glow texture.
pub const GLOW_PAD: u16 = 20;
/// Glow texture size.
pub const GLOW: u16 = GEM + GLOW_PAD * 2;

/// Signed distance to a rounded rectangle centered at (0,0) with half-extents
/// (hw, hh) and corner radius r. Negative inside.
fn sd_rounded_rect(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    ax.hypot(ay) + qx.max(qy).min(0.0) - r
}

/// 1-texel antialiased coverage from a signed distance.
fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// Straight-alpha "source over" composite into an RGBA8 buffer.
fn over(buf: &mut [u8], i: usize, r: f32, g: f32, b: f32, a: f32) {
    if a <= 0.0 {
        return;
    }
    let a = a.min(1.0);
    let dr = buf[i] as f32 / 255.0;
    let dg = buf[i + 1] as f32 / 255.0;
    let db = buf[i + 2] as f32 / 255.0;
    let da = buf[i + 3] as f32 / 255.0;
    let oa = a + da * (1.0 - a);
    if oa <= 0.0 {
        return;
    }
    buf[i] = ((r * a + dr * da * (1.0 - a)) / oa * 255.0)
        .round()
        .min(255.0) as u8;
    buf[i + 1] = ((g * a + dg * da * (1.0 - a)) / oa * 255.0)
        .round()
        .min(255.0) as u8;
    buf[i + 2] = ((b * a + db * da * (1.0 - a)) / oa * 255.0)
        .round()
        .min(255.0) as u8;
    buf[i + 3] = (oa * 255.0).round().min(255.0) as u8;
}

fn make_texture(w: u16, h: u16, buf: Vec<u8>) -> Texture2D {
    let img = Image {
        width: w,
        height: h,
        bytes: buf,
    };
    let tex = Texture2D::from_image(&img);
    tex.set_filter(FilterMode::Linear);
    tex
}

/// The gem block: dark border, saturated base, bottom shade with a straight
/// top cut, and a glassy top highlight. Rendered per-pixel so every layer
/// composites exactly once and the corners are antialiased.
fn make_gem(color: Color) -> Texture2D {
    let s = GEM as f32;
    let mut buf = vec![0u8; (GEM as usize) * (GEM as usize) * 4];

    let m = s * 0.05; // outer margin
    let bs = s - m * 2.0; // base size
    let c = s / 2.0; // center
    let r = bs * 0.20; // corner radius

    for y in 0..GEM as i32 {
        for x in 0..GEM as i32 {
            let i = ((y * GEM as i32 + x) * 4) as usize;
            let px = x as f32 + 0.5 - c;
            let py = y as f32 + 0.5 - c;

            // dark border (slightly larger than the base)
            let d_border = sd_rounded_rect(px, py, bs / 2.0 + 1.5, bs / 2.0 + 1.5, r + 1.5);
            over(&mut buf, i, 0.01, 0.01, 0.05, coverage(d_border) * 0.95);

            // saturated base
            let d_base = sd_rounded_rect(px, py, bs / 2.0, bs / 2.0, r);
            let cov_base = coverage(d_base);
            over(&mut buf, i, color.r, color.g, color.b, cov_base);

            // bottom shade: inside base AND below the 60% line (straight top)
            let y_cut = m + bs * 0.60;
            let py_abs = y as f32 + 0.5;
            let cut = ((py_abs - y_cut) / 1.5).clamp(0.0, 1.0);
            over(&mut buf, i, 0.0, 0.0, 0.1, cov_base * cut * 0.22);

            // glassy top highlight: a rounded band near the top
            let hx = bs * 0.36;
            let hy = bs * 0.15;
            let hcy = m + bs * 0.10 + hy;
            let d_hl = sd_rounded_rect(px, py - (hcy - c), hx, hy, r * 0.6);
            let hl = 0.65;
            over(
                &mut buf,
                i,
                color.r + (1.0 - color.r) * hl,
                color.g + (1.0 - color.g) * hl,
                color.b + (1.0 - color.b) * hl,
                coverage(d_hl) * 0.55,
            );
        }
    }
    make_texture(GEM, GEM, buf)
}

/// Pure-white silhouette of the gem block, using the exact same outline as
/// make_gem's dark border. The clear animation's wash and flash passes need a
/// genuinely bright layer: draw_texture_ex tint is multiplicative, so it can
/// never brighten a texture — the brightening must be an over-blend of this
/// white shape instead.
fn make_gem_silhouette() -> Texture2D {
    let s = GEM as f32;
    let mut buf = vec![0u8; (GEM as usize) * (GEM as usize) * 4];
    let m = s * 0.05;
    let bs = s - m * 2.0;
    let c = s / 2.0;
    let r = bs * 0.20;

    for y in 0..GEM as i32 {
        for x in 0..GEM as i32 {
            let i = ((y * GEM as i32 + x) * 4) as usize;
            let px = x as f32 + 0.5 - c;
            let py = y as f32 + 0.5 - c;
            let d_border = sd_rounded_rect(px, py, bs / 2.0 + 1.5, bs / 2.0 + 1.5, r + 1.5);
            over(&mut buf, i, 1.0, 1.0, 1.0, coverage(d_border) * 0.95);
        }
    }
    make_texture(GEM, GEM, buf)
}

/// Soft neon halo around the gem shape (drawn behind the gem).
fn make_glow(color: Color) -> Texture2D {
    let s = GLOW as f32;
    let mut buf = vec![0u8; (GLOW as usize) * (GLOW as usize) * 4];
    let m = (GEM as f32) * 0.05;
    let bs = GEM as f32 - m * 2.0;
    let r = bs * 0.20;
    let c = s / 2.0;

    for y in 0..GLOW as i32 {
        for x in 0..GLOW as i32 {
            let i = ((y * GLOW as i32 + x) * 4) as usize;
            let px = x as f32 + 0.5 - c;
            let py = y as f32 + 0.5 - c;
            let d = sd_rounded_rect(px, py, bs / 2.0, bs / 2.0, r);
            if d >= 0.0 {
                // exponential falloff outside the shape
                let a = 0.26 * (-d / 5.5).exp();
                buf[i] = (color.r * 255.0) as u8;
                buf[i + 1] = (color.g * 255.0) as u8;
                buf[i + 2] = (color.b * 255.0) as u8;
                buf[i + 3] = (a * 255.0) as u8;
            }
        }
    }
    make_texture(GLOW, GLOW, buf)
}

/// Ghost piece: thin outline + faint fill.
fn make_ghost(color: Color) -> Texture2D {
    let s = GEM as f32;
    let mut buf = vec![0u8; (GEM as usize) * (GEM as usize) * 4];
    let m = s * 0.16;
    let bs = s - m * 2.0;
    let r = bs * 0.16;
    let c = s / 2.0;

    for y in 0..GEM as i32 {
        for x in 0..GEM as i32 {
            let i = ((y * GEM as i32 + x) * 4) as usize;
            let px = x as f32 + 0.5 - c;
            let py = y as f32 + 0.5 - c;
            let d = sd_rounded_rect(px, py, bs / 2.0, bs / 2.0, r);
            // faint fill inside
            over(&mut buf, i, color.r, color.g, color.b, coverage(d) * 0.13);
            // outline band around the boundary
            let band = 1.0 - (d.abs() / 1.2).min(1.0);
            over(&mut buf, i, color.r, color.g, color.b, band * 0.45);
        }
    }
    make_texture(GEM, GEM, buf)
}

/// Background: vertical gradient + radial vignette baked into one texture and
/// stretched to the screen at draw time. Replaces the old banded gradient and
/// the hard top/bottom "vignette bars".
fn make_background() -> Texture2D {
    const W: u16 = 160;
    const H: u16 = 160;
    let mut buf = vec![0u8; (W as usize) * (H as usize) * 4];
    let top = (0.030, 0.035, 0.090);
    let bottom = (0.075, 0.085, 0.180);

    for y in 0..H as i32 {
        for x in 0..W as i32 {
            let i = ((y * W as i32 + x) * 4) as usize;
            let t = y as f32 / (H - 1) as f32;
            let mut r = top.0 + (bottom.0 - top.0) * t;
            let mut g = top.1 + (bottom.1 - top.1) * t;
            let mut b = top.2 + (bottom.2 - top.2) * t;

            // vignette: elliptical distance from center, darkened corners
            let nx = (x as f32 / (W - 1) as f32 - 0.5) * 2.0;
            let ny = (y as f32 / (H - 1) as f32 - 0.5) * 2.0;
            let d = (nx * nx + ny * ny).sqrt() / std::f32::consts::SQRT_2;
            let v = ((d - 0.55) / (1.05 - 0.55)).clamp(0.0, 1.0);
            let v = v * v * (3.0 - 2.0 * v) * 0.45; // smoothstep * strength
            r *= 1.0 - v;
            g *= 1.0 - v;
            b *= 1.0 - v;

            buf[i] = (r * 255.0) as u8;
            buf[i + 1] = (g * 255.0) as u8;
            buf[i + 2] = (b * 255.0) as u8;
            buf[i + 3] = 255;
        }
    }
    make_texture(W, H, buf)
}

/// A rounded-rect panel with its border baked into the same texture, so the
/// border follows the rounded corners exactly (no square border over a
/// rounded fill). `bw` is the border width in texels.
fn rounded_rect_texture(w: u32, h: u32, r: f32, fill: Color, border: Color, bw: f32) -> Texture2D {
    let w = w.max(1);
    let h = h.max(1);
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    let hw = w as f32 / 2.0;
    let hh = h as f32 / 2.0;
    let r = r.min(hw).min(hh);

    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let i = ((y * w as i32 + x) * 4) as usize;
            let px = x as f32 + 0.5 - hw;
            let py = y as f32 + 0.5 - hh;
            let d = sd_rounded_rect(px, py, hw, hh, r);
            // fill the whole interior ...
            over(&mut buf, i, fill.r, fill.g, fill.b, coverage(d) * fill.a);
            // ... then paint the border band (outer `bw` texels) on top.
            let band = (coverage(d) - coverage(d + bw)).max(0.0);
            over(&mut buf, i, border.r, border.g, border.b, band * border.a);
        }
    }
    make_texture(w as u16, h as u16, buf)
}

fn pack_color(c: Color) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (q(c.a) << 24) | (q(c.b) << 16) | (q(c.g) << 8) | q(c.r)
}

type PanelKey = (u32, u32, u32, u32, u32, u32);

fn key_bytes(key: &PanelKey) -> usize {
    key.0 as usize * key.1 as usize * 4
}

#[derive(Default)]
struct PanelCacheInner {
    map: HashMap<PanelKey, Texture2D>,
    /// Keys in least-recently-used order, oldest first.
    order: VecDeque<PanelKey>,
    bytes: usize,
}

/// Cache of generated panel/badge textures keyed by their exact parameters.
///
/// Panels are stable during play, so this is a hit after the first frame.
/// Window resizing produces a new key per size, and the full-size field panel
/// is large, so the cache is bounded by both entry count and an approximate
/// VRAM budget; otherwise a long resize drag could retain a full-size panel
/// for every intermediate window size.
#[derive(Default)]
pub struct PanelCache {
    inner: RefCell<PanelCacheInner>,
}

impl PanelCache {
    const MAX_ENTRIES: usize = 128;
    /// Soft budget for generated panel textures (~64 MiB). A single texture
    /// larger than this is still cached; the budget only controls retention
    /// of older entries.
    const MAX_BYTES: usize = 64 * 1024 * 1024;

    pub fn get(&self, w: u32, h: u32, r: f32, fill: Color, border: Color, bw: f32) -> Texture2D {
        // Round the radius/border to reduce cache churn from sub-pixel drift.
        let key = (
            w,
            h,
            (r * 16.0).round() as u32,
            pack_color(fill),
            pack_color(border),
            (bw * 16.0).round() as u32,
        );
        if let Some(t) = self.touch(key) {
            return t;
        }
        let tex = rounded_rect_texture(w, h, r, fill, border, bw);
        let mut inner = self.inner.borrow_mut();
        let new_bytes = key_bytes(&key);
        while (inner.map.len() >= Self::MAX_ENTRIES
            || inner.bytes.saturating_add(new_bytes) > Self::MAX_BYTES)
            && !inner.order.is_empty()
        {
            let Some(oldest) = inner.order.pop_front() else {
                break;
            };
            if let Some(old) = inner.map.remove(&oldest) {
                inner.bytes = inner.bytes.saturating_sub(key_bytes(&oldest));
                drop(old);
            }
        }
        inner.bytes = inner.bytes.saturating_add(new_bytes);
        inner.order.push_back(key);
        inner.map.insert(key, tex.clone());
        tex
    }

    fn touch(&self, key: PanelKey) -> Option<Texture2D> {
        let mut inner = self.inner.borrow_mut();
        let tex = inner.map.get(&key)?.clone();
        if let Some(pos) = inner.order.iter().position(|k| *k == key) {
            inner.order.remove(pos);
        }
        inner.order.push_back(key);
        Some(tex)
    }
}

pub struct Textures {
    pub gems: [Texture2D; 7],
    pub glows: [Texture2D; 7],
    pub ghosts: [Texture2D; 7],
    /// White gem-shaped silhouette for the clear-animation wash/flash.
    pub gem_silhouette: Texture2D,
    pub background: Texture2D,
    pub panels: PanelCache,
}

impl Textures {
    pub fn generate() -> Self {
        let gems: Vec<Texture2D> = PIECE_COLORS.iter().map(|c| make_gem(*c)).collect();
        let glows: Vec<Texture2D> = PIECE_COLORS.iter().map(|c| make_glow(*c)).collect();
        let ghosts: Vec<Texture2D> = PIECE_COLORS.iter().map(|c| make_ghost(*c)).collect();
        Textures {
            // PIECE_COLORS is exactly 7 long; try_into cannot fail.
            gems: gems.try_into().unwrap(),
            glows: glows.try_into().unwrap(),
            ghosts: ghosts.try_into().unwrap(),
            gem_silhouette: make_gem_silhouette(),
            background: make_background(),
            panels: PanelCache::default(),
        }
    }

    pub fn gem(&self, kind: PieceType) -> &Texture2D {
        &self.gems[kind.color_index()]
    }

    /// Convenience: a cached rounded-rect panel texture.
    pub fn panel(&self, w: f32, h: f32, r: f32, fill: Color, border: Color, bw: f32) -> Texture2D {
        self.panels
            .get(w.round() as u32, h.round() as u32, r, fill, border, bw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn over_composites_straight_alpha_in_every_channel() {
        // Half-alpha blue, then half-alpha red over it. This specifically
        // exercises the destination alpha term in the blue channel: the
        // historical typo made blue blend like the destination was opaque.
        let mut buf = [0u8; 4];
        over(&mut buf, 0, 0.0, 0.0, 1.0, 0.5);
        assert_eq!(&buf[..3], &[0, 0, 255]);
        assert_eq!(buf[3], 128);

        over(&mut buf, 0, 1.0, 0.0, 0.0, 0.5);
        // out_a = .5 + .5*.5 = .75; r = .5/.75, b = .5*.5*.5/.75.
        assert_eq!(&buf[..3], &[170, 0, 85]);
        assert!((190..=192).contains(&buf[3]), "alpha was {}", buf[3]);
    }
}

// title_art.rs — Bakes the animated title logo into per-letter textures.
//
// The title outline is a grid of glyph copies, which is cheap once but
// expensive per frame at high DPI. Each letter is baked once as two white
// coverage maps (outline and fill) and tinted at draw time. The coverage is
// read back from a render target and re-expanded into straight alpha so the
// result composites correctly with macroquad's normal alpha blending.

use macroquad::prelude::*;

/// Bake resolution. The title is scaled from this to the current window size;
/// 512 is crisp through 4K and only mildly soft on 8K.
const BAKE_SIZE: f32 = 512.0;
/// Outline thickness as a fraction of the baked font size (matches the 6%
/// title halo; baking means it does not cost per-frame draws).
const OUTLINE_RATIO: f32 = 0.06;
/// Extra transparent margin around the baked glyph.
const EDGE_PAD: f32 = 2.0;

struct GlyphArt {
    outline: Texture2D,
    fill: Texture2D,
    tex_w: f32,
    tex_h: f32,
    /// Distance from the texture edge to the glyph's pen position.
    pad: f32,
    /// Font ascent at bake size.
    offset_y: f32,
}

pub struct TitleArt {
    glyphs: Vec<GlyphArt>,
    bake_size: f32,
}

impl TitleArt {
    pub fn bake(text: &str) -> Self {
        // Warm the font atlas before any render-target work. Caching a new
        // glyph can grow/replace the atlas texture; doing that while text
        // draws are queued in a render target produces stale bindings and
        // solid quads (observed with the later letters).
        for ch in text.chars() {
            let _ = measure_text(ch.to_string(), None, BAKE_SIZE as u16, 1.0);
        }
        TitleArt {
            glyphs: text.chars().map(bake_glyph).collect(),
            bake_size: BAKE_SIZE,
        }
    }

    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    pub fn draw_outline(
        &self,
        index: usize,
        pen_x: f32,
        baseline_y: f32,
        wave: f32,
        size: f32,
        color: Color,
    ) {
        let Some((glyph, dst)) = self.layout(index, pen_x, baseline_y, wave, size) else {
            return;
        };
        draw_baked(&glyph.outline, dst, color);
    }

    pub fn draw_fill(
        &self,
        index: usize,
        pen_x: f32,
        baseline_y: f32,
        wave: f32,
        size: f32,
        color: Color,
    ) {
        let Some((glyph, dst)) = self.layout(index, pen_x, baseline_y, wave, size) else {
            return;
        };
        draw_baked(&glyph.fill, dst, color);
    }

    fn layout(
        &self,
        index: usize,
        pen_x: f32,
        baseline_y: f32,
        wave: f32,
        size: f32,
    ) -> Option<(&GlyphArt, Rect)> {
        let glyph = self.glyphs.get(index)?;
        let scale = size / self.bake_size;
        let x = pen_x - glyph.pad * scale;
        let y = baseline_y + wave - (glyph.pad + glyph.offset_y) * scale;
        Some((
            glyph,
            Rect::new(x, y, glyph.tex_w * scale, glyph.tex_h * scale),
        ))
    }
}

fn draw_baked(tex: &Texture2D, dst: Rect, color: Color) {
    draw_texture_ex(
        tex,
        dst.x,
        dst.y,
        color,
        DrawTextureParams {
            dest_size: Some(vec2(dst.w, dst.h)),
            ..Default::default()
        },
    );
}

fn bake_glyph(ch: char) -> GlyphArt {
    let text = ch.to_string();
    let dims = measure_text(&text, None, BAKE_SIZE as u16, 1.0);
    let thickness = BAKE_SIZE * OUTLINE_RATIO;
    let pad = thickness + EDGE_PAD;
    let tex_w = (dims.width + pad * 2.0 + 1.0).ceil().max(1.0) as u32;
    let tex_h = (dims.height + pad * 2.0 + 1.0).ceil().max(1.0) as u32;
    let baseline = pad + dims.offset_y;
    let steps = thickness.ceil() as i32;

    let outline = bake_coverage(tex_w, tex_h, || {
        for dx in -steps..=steps {
            for dy in -steps..=steps {
                if dx != 0 || dy != 0 {
                    draw_text(
                        &text,
                        pad + dx as f32,
                        baseline + dy as f32,
                        BAKE_SIZE,
                        WHITE,
                    );
                }
            }
        }
    });
    let fill = bake_coverage(tex_w, tex_h, || {
        draw_text(&text, pad, baseline, BAKE_SIZE, WHITE);
    });

    GlyphArt {
        outline,
        fill,
        tex_w: tex_w as f32,
        tex_h: tex_h as f32,
        pad,
        offset_y: dims.offset_y,
    }
}

/// Render `draw` into a transparent target and return its alpha channel as a
/// white, straight-alpha texture. Ignoring the premultiplied RGB from the
/// target is intentional: the caller supplies the actual color as a tint.
fn bake_coverage(w: u32, h: u32, draw: impl FnOnce()) -> Texture2D {
    let target = render_target(w, h);
    target.texture.set_filter(FilterMode::Linear);
    let mut cam = Camera2D::from_display_rect(Rect::new(0.0, 0.0, w as f32, h as f32));
    cam.render_target = Some(target.clone());
    set_camera(&cam);
    clear_background(Color::new(0.0, 0.0, 0.0, 0.0));
    draw();
    set_default_camera();

    let img = target.texture.get_texture_data();
    let mut bytes = img.bytes;
    // Render-target readback is bottom-up relative to macroquad's CPU-image
    // texture convention; flip it once here so draw code can use the normal
    // top-down destination math.
    let row = img.width as usize * 4;
    let rows = img.height as usize;
    for y in 0..rows / 2 {
        let top = y * row;
        let bottom = (rows - 1 - y) * row;
        for i in 0..row {
            bytes.swap(top + i, bottom + i);
        }
    }
    for px in bytes.chunks_exact_mut(4) {
        // Coverage lives in alpha; use a neutral white RGB so tinting and
        // linear filtering cannot introduce dark fringes.
        px[0] = 255;
        px[1] = 255;
        px[2] = 255;
    }
    let image = Image {
        width: img.width,
        height: img.height,
        bytes,
    };
    let tex = Texture2D::from_image(&image);
    tex.set_filter(FilterMode::Linear);
    tex
}

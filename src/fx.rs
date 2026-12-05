// fx.rs — Visual effects: particle bursts, screen shake, white flash, and
// floating score popups. Pure data + update; render.rs draws it.

use crate::rng::Rng;
use macroquad::color::Color;

#[derive(Clone, Copy)]
pub struct Particle {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub life: f32,
    pub max_life: f32,
    pub size: f32,
    pub color: Color,
    pub gravity: f32,
}

#[derive(Clone)]
pub struct Popup {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub vy: f32,
    pub life: f32,
    pub max_life: f32,
    pub size: f32,
    pub color: Color,
}

pub struct Fx {
    pub particles: Vec<Particle>,
    pub popups: Vec<Popup>,
    pub shake: f32,
    pub flash: f32,
    rng: Rng,
}

const MAX_PARTICLES: usize = 1200;

impl Fx {
    /// `seed` should be the game seed: the salt keeps the effect stream
    /// independent of the piece bag while still varying bursts per run.
    pub fn new(seed: u64) -> Self {
        Fx {
            particles: Vec::with_capacity(512),
            popups: Vec::new(),
            shake: 0.0,
            flash: 0.0,
            rng: Rng::new(seed ^ 0x243F6A8885A308D3),
        }
    }

    fn frand(&mut self) -> f32 {
        self.rng.next_f32()
    }

    fn frange(&mut self, lo: f32, hi: f32) -> f32 {
        lo + self.frand() * (hi - lo)
    }

    pub fn add_shake(&mut self, amount: f32) {
        self.shake = self.shake.max(amount);
    }

    pub fn add_flash(&mut self, amount: f32) {
        self.flash = self.flash.max(amount);
    }

    /// Radial burst of particles (used for line clears and hard drops).
    pub fn burst(&mut self, x: f32, y: f32, color: Color, count: usize, speed: f32) {
        for _ in 0..count {
            if self.particles.len() >= MAX_PARTICLES {
                break;
            }
            let ang = self.frange(0.0, std::f32::consts::TAU);
            let sp = speed * self.frange(0.35, 1.0);
            let life = self.frange(0.35, 0.8);
            let size = self.frange(2.0, 6.0);
            let grav = self.frange(300.0, 700.0);
            self.particles.push(Particle {
                x,
                y,
                vx: ang.cos() * sp,
                vy: ang.sin() * sp - speed * 0.3,
                life,
                max_life: life,
                size,
                color,
                gravity: grav,
            });
        }
    }

    /// Upward sparkles (used when a piece locks).
    pub fn sparks(&mut self, x: f32, y: f32, color: Color, count: usize) {
        for _ in 0..count {
            if self.particles.len() >= MAX_PARTICLES {
                break;
            }
            let life = self.frange(0.25, 0.5);
            let ox = self.frange(-8.0, 8.0);
            let vx = self.frange(-40.0, 40.0);
            let vy = self.frange(-120.0, -30.0);
            let size = self.frange(1.5, 3.5);
            self.particles.push(Particle {
                x: x + ox,
                y,
                vx,
                vy,
                life,
                max_life: life,
                size,
                color,
                gravity: 200.0,
            });
        }
    }

    pub fn popup(&mut self, text: &str, x: f32, y: f32, size: f32, color: Color) {
        self.popups.push(Popup {
            text: text.to_string(),
            x,
            y,
            vy: -55.0,
            life: 1.1,
            max_life: 1.1,
            size,
            color,
        });
    }

    /// Advance effects by `dt`. When `frozen` is true (the game is paused),
    /// particle and popup motion is held in place so the scene stays perfectly
    /// still, but shake and flash still decay so no residual shake lingers
    /// when play resumes.
    pub fn update(&mut self, dt: f32, frozen: bool) {
        if !frozen {
            self.particles.retain_mut(|p| {
                p.vy += p.gravity * dt;
                p.x += p.vx * dt;
                p.y += p.vy * dt;
                p.life -= dt;
                p.life > 0.0
            });
            self.popups.retain_mut(|p| {
                p.y += p.vy * dt;
                // Frame-rate independent exponential decay (matches the old
                // 0.94-per-frame feel at 60 fps).
                p.vy *= (-3.7 * dt).exp();
                p.life -= dt;
                p.life > 0.0
            });
        }
        // Exponential decay for shake and flash.
        self.shake *= (-9.0 * dt).exp();
        if self.shake < 0.05 {
            self.shake = 0.0;
        }
        self.flash *= (-7.0 * dt).exp();
        if self.flash < 0.01 {
            self.flash = 0.0;
        }
    }

    /// Current screen-shake offset for the given global time.
    pub fn shake_offset(&self, time: f32) -> (f32, f32) {
        if self.shake <= 0.0 {
            return (0.0, 0.0);
        }
        let ox = self.shake * (time * 61.0).sin() * (time * 23.0).cos();
        let oy = self.shake * (time * 47.0).cos() * (time * 31.0).sin();
        (ox, oy)
    }
}

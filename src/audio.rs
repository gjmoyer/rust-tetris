// audio.rs — Loads the procedurally-generated WAV assets and exposes simple
// playback helpers. Everything is optional: if an asset fails to decode the
// game keeps running silently instead of panicking.
//
// Assets are embedded into the binary with include_bytes! (build.rs regenerates
// them before compilation), so the game works from any working directory and
// from a distributed binary with no side files.
//
// macroquad 0.4's audio API (with the "audio" feature) exposes:
//   - async load_sound_from_bytes(&[u8]) -> Result<Sound, Error>
//   - play_sound(&Sound, PlaySoundParams { looped, volume })
//   - stop_sound(&Sound), set_sound_volume(&Sound, volume)
// There is no dedicated music stream, so the music track is simply a Sound
// played with `looped: true`.

use std::cmp::Reverse;

use macroquad::audio::{
    load_sound_from_bytes, play_sound, set_sound_volume, stop_sound, PlaySoundParams, Sound,
};

/// Default mixing levels, also used as the "unmuted" targets by toggle_mute.
pub const DEFAULT_SFX_VOLUME: f32 = 0.7;
pub const DEFAULT_MUSIC_VOLUME: f32 = 0.32;

// -- bus limiter approximation ------------------------------------------------
//
// quad-snd gives us no master bus, so a true limiter is impossible. Instead we
// approximate one: track the running sum of recently-launched SFX amplitudes
// (plus the music bed), and scale a new sound down linearly whenever the
// projected sum would exceed the ceiling. Energy decays with a ~50 ms release,
// which stands in for the limiter's release stage; reactions are instantaneous
// at launch, standing in for the attack.

/// Ceiling the launch-time amplitude sum is kept under (≈ -1 dBFS).
const LIMIT_CEIL: f32 = 0.891;
/// Release time constant of the energy window.
const LIMIT_RELEASE: f32 = 0.05;

// -- music ducking / fade ------------------------------------------------------

/// Duck depth and duration applied on line clears (≈ -4.4 dB for 200 ms).
const DUCK_LEVEL: f32 = 0.6;
const DUCK_TIME: f32 = 0.2;
/// Short fade applied before stopping the music loop to remove the click.
const MUSIC_FADE: f32 = 0.04;

/// Number of entries in `Sfx`, including the music bed.
const SOUND_COUNT: usize = 14;

/// The embedded soundtrack, keyed by `Sfx` so the table order is irrelevant.
#[rustfmt::skip]
const ASSETS: [(Sfx, &str, &[u8]); SOUND_COUNT] = [
    (Sfx::Move, "move.wav", include_bytes!("../assets/move.wav")),
    (Sfx::Rotate, "rotate.wav", include_bytes!("../assets/rotate.wav")),
    (Sfx::Hold, "hold.wav", include_bytes!("../assets/hold.wav")),
    (Sfx::Lock, "lock.wav", include_bytes!("../assets/lock.wav")),
    (Sfx::HardDrop, "harddrop.wav", include_bytes!("../assets/harddrop.wav")),
    (Sfx::Clear, "clear.wav", include_bytes!("../assets/clear.wav")),
    (Sfx::Tetris, "tetris.wav", include_bytes!("../assets/tetris.wav")),
    (Sfx::TSpin, "tspin.wav", include_bytes!("../assets/tspin.wav")),
    (Sfx::Combo, "combo.wav", include_bytes!("../assets/combo.wav")),
    (Sfx::LevelUp, "levelup.wav", include_bytes!("../assets/levelup.wav")),
    (Sfx::GameOver, "gameover.wav", include_bytes!("../assets/gameover.wav")),
    (Sfx::Pause, "pause.wav", include_bytes!("../assets/pause.wav")),
    (Sfx::Select, "select.wav", include_bytes!("../assets/select.wav")),
    (Sfx::Music, "music.wav", include_bytes!("../assets/music.wav")),
];

async fn load_embedded(name: &str, data: &[u8]) -> Option<Sound> {
    match load_sound_from_bytes(data).await {
        Ok(s) => Some(s),
        Err(e) => {
            eprintln!("audio: failed to decode {}: {:?}", name, e);
            None
        }
    }
}

pub struct Audio {
    /// Indexed by `Sfx as usize`.
    sounds: [Option<Sound>; SOUND_COUNT],
    sfx_volume: f32,
    music_volume: f32,
    music_playing: bool,
    muted: bool,
    /// Recent SFX amplitude sum for the limiter approximation.
    energy: f32,
    /// > 0 while the music is ducked under a line clear.
    duck_timer: f32,
    /// Remaining fade-out time, if a stop is fading.
    fade_out: Option<f32>,
}

/// A sound in the embedded soundtrack. Most variants are one-shot cues used to
/// collect and priority-sort audio launches within a single frame; `Music` is
/// the looping bed and is not a valid `play_cue` argument.
///
/// The discriminant indexes `Audio::sounds`. `ASSETS` is keyed by variant, so
/// its order does not matter; the const assertion below checks the count and
/// `every_sfx_has_exactly_one_asset` checks coverage.
#[repr(usize)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sfx {
    Move,
    Rotate,
    Hold,
    Lock,
    HardDrop,
    Clear,
    Tetris,
    TSpin,
    Combo,
    LevelUp,
    GameOver,
    Pause,
    Select,
    Music,
}

// The enum must fit the storage array and asset table. The unit test below
// checks that every variant has exactly one asset.
const _: () = assert!(Sfx::Music as usize + 1 == SOUND_COUNT);

impl Sfx {
    /// Launch priority, highest first. When several cues fire in the same frame
    /// the limiter awards headroom in this order; ties keep their event order
    /// because the sort is stable.
    ///
    /// 5 - major stingers: Tetris, TSpin, Clear, GameOver
    /// 4 - LevelUp
    /// 3 - impact / stinger: HardDrop, Combo
    /// 2 - Lock, Hold
    /// 1 - incidental blips: Move, Rotate, Pause, Select
    /// 0 - Music (never launched as a cue)
    fn priority(self) -> u8 {
        match self {
            Sfx::Tetris | Sfx::TSpin | Sfx::Clear | Sfx::GameOver => 5,
            Sfx::LevelUp => 4,
            Sfx::HardDrop | Sfx::Combo => 3,
            Sfx::Lock | Sfx::Hold => 2,
            Sfx::Move | Sfx::Rotate | Sfx::Pause | Sfx::Select => 1,
            Sfx::Music => 0,
        }
    }

    /// Normalized peak level for the limiter. These mirror the `normalize`
    /// targets in build.rs, so they stay in one place per cue.
    fn weight(self) -> f32 {
        match self {
            Sfx::Move | Sfx::Rotate | Sfx::Hold | Sfx::Combo => 0.5,
            Sfx::Lock | Sfx::Clear | Sfx::TSpin | Sfx::LevelUp | Sfx::GameOver => 0.6,
            Sfx::HardDrop => 0.8,
            Sfx::Tetris => 0.75,
            Sfx::Pause => 0.4,
            Sfx::Select => 0.45,
            Sfx::Music => 0.85,
        }
    }
}

impl Audio {
    pub async fn new() -> Self {
        let mut sounds: [Option<Sound>; SOUND_COUNT] = std::array::from_fn(|_| None);
        for &(cue, name, data) in ASSETS.iter() {
            sounds[cue as usize] = load_embedded(name, data).await;
        }
        Audio {
            sounds,
            sfx_volume: DEFAULT_SFX_VOLUME,
            music_volume: DEFAULT_MUSIC_VOLUME,
            music_playing: false,
            muted: false,
            energy: 0.0,
            duck_timer: 0.0,
            fade_out: None,
        }
    }

    /// Play a one-shot. `weight` is the file's peak amplitude (its normalized
    /// level in build.rs); the limiter uses it to project the mix sum.
    fn play(&mut self, sound: Option<&Sound>, weight: f32) {
        if self.muted {
            return;
        }
        let Some(snd) = sound else {
            return;
        };
        // The music bed counts against the ceiling while it loops. It is
        // subtracted here but NOT folded into self.energy (which tracks the
        // SFX window only) — folding it in would double-count the bed on
        // every subsequent play() call. Use the ACTUAL ducked level (not the
        // unducked target) so a line clear's dip frees headroom for the
        // fanfare instead of reserving space the music is no longer using.
        let bed = if self.music_playing {
            let mut b = self.music_volume * 0.85; // music.wav peaks at 0.85
            if self.duck_timer > 0.0 {
                b *= DUCK_LEVEL;
            }
            b
        } else {
            0.0
        };
        let amp = weight * self.sfx_volume;
        let scale = launch_scale(self.energy, bed, weight, self.sfx_volume);
        play_sound(
            snd,
            PlaySoundParams {
                looped: false,
                volume: self.sfx_volume * scale,
            },
        );
        self.energy += amp * scale; // SFX-only energy window
    }

    /// Play one cue. The `Sound` is cloned first (it is Arc-backed) so the
    /// limiter in `play` can take `&mut self` without a borrow conflict.
    pub fn play_cue(&mut self, cue: Sfx) {
        if cue == Sfx::Music {
            return;
        }
        let sound = self.sounds[cue as usize].clone();
        self.play(sound.as_ref(), cue.weight());
    }

    /// Play a batch of cues in priority order (highest first; ties keep their
    /// original order). Launching the most important sound first keeps a
    /// celebration fanfare from being starved by an earlier impact thud in the
    /// same frame's burst.
    pub fn play_cues(&mut self, mut cues: Vec<Sfx>) {
        cues.sort_by_key(|cue| Reverse(cue.priority()));
        for cue in cues {
            self.play_cue(cue);
        }
    }

    /// Per-frame bookkeeping: limiter release, music duck expiry, and the
    /// fade-out ramp. Call once per frame.
    pub fn update(&mut self, dt: f32) {
        if self.energy > 0.0 {
            self.energy *= (-dt / LIMIT_RELEASE).exp();
            if self.energy < 1e-4 {
                self.energy = 0.0;
            }
        }

        let mut music_dirty = false;
        if self.duck_timer > 0.0 {
            self.duck_timer -= dt;
            if self.duck_timer <= 0.0 {
                self.duck_timer = 0.0;
                music_dirty = true;
            }
        }
        if let Some(t) = self.fade_out.as_mut() {
            *t -= dt;
            music_dirty = true;
            if *t <= 0.0 {
                self.fade_out = None;
                if let Some(m) = &self.sounds[Sfx::Music as usize] {
                    stop_sound(m);
                }
                self.music_playing = false;
            }
        }
        if music_dirty {
            self.apply_music_volume();
        }
    }

    /// Push the effective music volume (target × duck × fade × mute) to the
    /// playing loop.
    fn apply_music_volume(&mut self) {
        if let Some(m) = &self.sounds[Sfx::Music as usize] {
            let mut v = if self.muted { 0.0 } else { self.music_volume };
            if self.duck_timer > 0.0 {
                v *= DUCK_LEVEL;
            }
            if let Some(t) = self.fade_out {
                v *= (t / MUSIC_FADE).max(0.0);
            }
            set_sound_volume(m, v);
        }
    }

    pub fn start_music(&mut self) {
        // Guarantee a single instance: cancel any pending fade and stop
        // leftovers before launching a fresh loop. Clone the Arc-backed Sound
        // so the rest of this method can borrow `self` mutably.
        self.fade_out = None;
        let Some(m) = self.sounds[Sfx::Music as usize].clone() else {
            return;
        };
        stop_sound(&m);
        self.duck_timer = 0.0;
        // Respect mute: start the loop at zero volume so unmuting later
        // (via set_music_volume) brings it back seamlessly.
        let vol = if self.muted { 0.0 } else { self.music_volume };
        play_sound(
            &m,
            PlaySoundParams {
                looped: true,
                volume: vol,
            },
        );
        self.music_playing = true;
    }

    /// Stop the music with a short fade so the loop never clicks off.
    pub fn stop_music(&mut self) {
        if !self.music_playing {
            return;
        }
        if self.muted || self.fade_out.is_some() {
            // Already silent or already fading: a hard stop is click-free.
            self.fade_out = None;
            if let Some(m) = &self.sounds[Sfx::Music as usize] {
                stop_sound(m);
            }
            self.music_playing = false;
            return;
        }
        self.fade_out = Some(MUSIC_FADE);
    }

    /// quad-snd has no pause for one-shots, so pausing fades the loop out and
    /// resuming restarts it from the top.
    pub fn pause_music(&mut self) {
        self.stop_music();
    }

    pub fn resume_music(&mut self) {
        if self.fade_out.is_some() {
            // Cancel the pending stop; the loop is still playing.
            self.fade_out = None;
            self.apply_music_volume();
            return;
        }
        if !self.music_playing {
            self.start_music();
        }
    }

    /// Dip the music briefly so big clears punch through the mix.
    pub fn duck_music(&mut self) {
        if self.muted || !self.music_playing || self.fade_out.is_some() {
            return;
        }
        self.duck_timer = DUCK_TIME;
        self.apply_music_volume();
    }

    pub fn set_music_volume(&mut self, v: f32) {
        self.music_volume = v.clamp(0.0, 1.0);
        self.apply_music_volume();
    }

    pub fn set_sfx_volume(&mut self, v: f32) {
        self.sfx_volume = v.clamp(0.0, 1.0);
    }

    /// Toggle mute; returns the new muted state. Music keeps looping at zero
    /// volume so unmuting is instant.
    pub fn toggle_mute(&mut self) -> bool {
        self.muted = !self.muted;
        if self.muted {
            self.set_music_volume(0.0);
            self.set_sfx_volume(0.0);
        } else {
            self.set_music_volume(DEFAULT_MUSIC_VOLUME);
            self.set_sfx_volume(DEFAULT_SFX_VOLUME);
        }
        self.muted
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }
}

/// Launch-time gain for a new cue. `energy` is the recent SFX amplitude sum,
/// `bed` is the current music level, `weight` is the file's normalized peak,
/// and `sfx_volume` is the bus volume. The result is in [0, 1]: cues are only
/// scaled down, never boosted.
fn launch_scale(energy: f32, bed: f32, weight: f32, sfx_volume: f32) -> f32 {
    let amp = weight * sfx_volume;
    let headroom = (LIMIT_CEIL - energy - bed).max(0.0);
    if amp > headroom {
        headroom / amp
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sfx_has_exactly_one_asset() {
        let mut seen = [false; SOUND_COUNT];
        for &(cue, name, data) in ASSETS.iter() {
            let i = cue as usize;
            assert!(!seen[i], "duplicate asset for {:?}", cue);
            assert!(!name.is_empty());
            assert!(!data.is_empty());
            seen[i] = true;
        }
        for (i, present) in seen.iter().enumerate() {
            assert!(*present, "no asset for Sfx index {}", i);
        }
    }

    #[test]
    fn limiter_weights_are_normalized() {
        // The limiter projects the mix as a sum of peak amplitudes; a weight
        // outside (0, 1] would make cues scale to silence or clip on launch.
        for &(cue, ..) in ASSETS.iter() {
            let w = cue.weight();
            assert!(w > 0.0 && w <= 1.0, "bad weight for {:?}: {}", cue, w);
        }
    }

    #[test]
    fn limiter_scales_into_available_headroom() {
        // Empty mix: no attenuation.
        assert_eq!(launch_scale(0.0, 0.0, 0.8, 0.7), 1.0);
        // Quiet cue with plenty of room: still no boost.
        assert_eq!(launch_scale(0.0, 0.0, 0.1, 0.7), 1.0);
        // Music bed eats most of the ceiling; scale linearly into the rest.
        let expected = (LIMIT_CEIL - 0.8) / (0.8 * 0.7);
        let actual = launch_scale(0.0, 0.8, 0.8, 0.7);
        assert!((actual - expected).abs() < 1e-6);
        // At or over the ceiling: mute the launch instead of clipping.
        assert_eq!(launch_scale(LIMIT_CEIL, 0.0, 0.8, 0.7), 0.0);
        assert_eq!(launch_scale(LIMIT_CEIL + 1.0, 0.0, 0.8, 0.7), 0.0);
    }
}

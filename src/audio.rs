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

/// The embedded soundtrack. Order matches the fields of `Audio`.
const ASSETS: [(&str, &[u8]); 14] = [
    ("move.wav", include_bytes!("../assets/move.wav")),
    ("rotate.wav", include_bytes!("../assets/rotate.wav")),
    ("lock.wav", include_bytes!("../assets/lock.wav")),
    ("harddrop.wav", include_bytes!("../assets/harddrop.wav")),
    ("hold.wav", include_bytes!("../assets/hold.wav")),
    ("clear.wav", include_bytes!("../assets/clear.wav")),
    ("tetris.wav", include_bytes!("../assets/tetris.wav")),
    ("tspin.wav", include_bytes!("../assets/tspin.wav")),
    ("combo.wav", include_bytes!("../assets/combo.wav")),
    ("levelup.wav", include_bytes!("../assets/levelup.wav")),
    ("gameover.wav", include_bytes!("../assets/gameover.wav")),
    ("pause.wav", include_bytes!("../assets/pause.wav")),
    ("select.wav", include_bytes!("../assets/select.wav")),
    ("music.wav", include_bytes!("../assets/music.wav")),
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
    s_move: Option<Sound>,
    s_rotate: Option<Sound>,
    s_lock: Option<Sound>,
    s_harddrop: Option<Sound>,
    s_hold: Option<Sound>,
    s_clear: Option<Sound>,
    s_tetris: Option<Sound>,
    s_tspin: Option<Sound>,
    s_combo: Option<Sound>,
    s_levelup: Option<Sound>,
    s_gameover: Option<Sound>,
    s_pause: Option<Sound>,
    s_select: Option<Sound>,
    music: Option<Sound>,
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

/// A one-shot sound effect, used to collect and priority-sort the audio
/// launches within a single frame. The bus limiter is launch-time-only, so the
/// order sounds are launched decides who gets headroom; sorting celebration
/// fanfares first guarantees they are never silenced behind an earlier impact.
#[derive(Clone, Copy, PartialEq, Eq)]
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
}

impl Sfx {
    /// Launch priority, highest first. When several cues fire in the same frame
    /// the limiter awards headroom in this order; ties keep their event order
    /// because the sort is stable.
    ///
    /// 5 - celebrations: Tetris, TSpin, Clear, GameOver
    /// 4 - LevelUp
    /// 3 - impact / stinger: HardDrop, Combo
    /// 2 - Lock, Hold
    /// 1 - incidental blips: Move, Rotate, Pause, Select
    fn priority(self) -> u8 {
        match self {
            Sfx::Tetris | Sfx::TSpin | Sfx::Clear | Sfx::GameOver => 5,
            Sfx::LevelUp => 4,
            Sfx::HardDrop | Sfx::Combo => 3,
            Sfx::Lock | Sfx::Hold => 2,
            Sfx::Move | Sfx::Rotate | Sfx::Pause | Sfx::Select => 1,
        }
    }
}

impl Audio {
    pub async fn new() -> Self {
        let mut s_move = None;
        let mut s_rotate = None;
        let mut s_lock = None;
        let mut s_harddrop = None;
        let mut s_hold = None;
        let mut s_clear = None;
        let mut s_tetris = None;
        let mut s_tspin = None;
        let mut s_combo = None;
        let mut s_levelup = None;
        let mut s_gameover = None;
        let mut s_pause = None;
        let mut s_select = None;
        let mut music = None;
        for (i, (name, data)) in ASSETS.iter().enumerate() {
            let snd = load_embedded(name, data).await;
            match i {
                0 => s_move = snd,
                1 => s_rotate = snd,
                2 => s_lock = snd,
                3 => s_harddrop = snd,
                4 => s_hold = snd,
                5 => s_clear = snd,
                6 => s_tetris = snd,
                7 => s_tspin = snd,
                8 => s_combo = snd,
                9 => s_levelup = snd,
                10 => s_gameover = snd,
                11 => s_pause = snd,
                12 => s_select = snd,
                _ => music = snd,
            }
        }
        Audio {
            s_move,
            s_rotate,
            s_lock,
            s_harddrop,
            s_hold,
            s_clear,
            s_tetris,
            s_tspin,
            s_combo,
            s_levelup,
            s_gameover,
            s_pause,
            s_select,
            music,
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
    fn play(&mut self, s: &Option<Sound>, weight: f32) {
        if self.muted {
            return;
        }
        let snd = match s {
            Some(s) => s,
            None => return,
        };
        // The music bed counts against the ceiling while it loops. It is
        // subtracted here but NOT folded into self.energy (which tracks the
        // SFX window only) — folding it in would double-count the bed on
        // every subsequent play() call. Use the ACTUAL ducked level (not the
        // unducked target) so a line clear's dip frees headroom for the
        // fanfare instead of reserving space the music is no longer using.
        let bed = if self.music_playing && !self.muted {
            let mut b = self.music_volume * 0.85; // music.wav peaks at 0.85
            if self.duck_timer > 0.0 {
                b *= DUCK_LEVEL;
            }
            b
        } else {
            0.0
        };
        let amp = weight * self.sfx_volume;
        // Room left for this SFX after the running SFX energy and the bed.
        let headroom = (LIMIT_CEIL - self.energy - bed).max(0.0);
        // Scale this SFX down just enough to fit; never boost it.
        let scale = if amp > headroom { headroom / amp } else { 1.0 };
        play_sound(
            snd,
            PlaySoundParams {
                looped: false,
                volume: self.sfx_volume * scale,
            },
        );
        self.energy += amp * scale; // SFX-only energy window
    }

    // Each wrapper clones the (Arc-backed) Sound out of `self` first, so the
    // limiter in `play` can take &mut self without a borrow conflict.

    pub fn play_move(&mut self) {
        let s = self.s_move.clone();
        self.play(&s, 0.5);
    }
    pub fn play_rotate(&mut self) {
        let s = self.s_rotate.clone();
        self.play(&s, 0.5);
    }
    pub fn play_lock(&mut self) {
        let s = self.s_lock.clone();
        self.play(&s, 0.6);
    }
    pub fn play_harddrop(&mut self) {
        let s = self.s_harddrop.clone();
        self.play(&s, 0.8);
    }
    pub fn play_hold(&mut self) {
        let s = self.s_hold.clone();
        self.play(&s, 0.5);
    }
    pub fn play_clear(&mut self) {
        let s = self.s_clear.clone();
        self.play(&s, 0.6);
    }
    pub fn play_tetris(&mut self) {
        let s = self.s_tetris.clone();
        self.play(&s, 0.75);
    }
    pub fn play_tspin(&mut self) {
        let s = self.s_tspin.clone();
        self.play(&s, 0.6);
    }
    pub fn play_combo(&mut self) {
        let s = self.s_combo.clone();
        self.play(&s, 0.5);
    }
    pub fn play_levelup(&mut self) {
        let s = self.s_levelup.clone();
        self.play(&s, 0.6);
    }
    pub fn play_gameover(&mut self) {
        let s = self.s_gameover.clone();
        self.play(&s, 0.6);
    }
    pub fn play_pause(&mut self) {
        let s = self.s_pause.clone();
        self.play(&s, 0.4);
    }
    pub fn play_select(&mut self) {
        let s = self.s_select.clone();
        self.play(&s, 0.45);
    }

    /// Play one cue by kind (dispatches to the matching one-shot).
    pub fn play_cue(&mut self, cue: Sfx) {
        match cue {
            Sfx::Move => self.play_move(),
            Sfx::Rotate => self.play_rotate(),
            Sfx::Lock => self.play_lock(),
            Sfx::HardDrop => self.play_harddrop(),
            Sfx::Hold => self.play_hold(),
            Sfx::Clear => self.play_clear(),
            Sfx::Tetris => self.play_tetris(),
            Sfx::TSpin => self.play_tspin(),
            Sfx::Combo => self.play_combo(),
            Sfx::LevelUp => self.play_levelup(),
            Sfx::GameOver => self.play_gameover(),
            Sfx::Pause => self.play_pause(),
            Sfx::Select => self.play_select(),
        }
    }

    /// Play a batch of cues in priority order (highest first; ties keep their
    /// original order). Launching the most important sound first keeps a
    /// celebration fanfare from being starved by an earlier impact thud in the
    /// same frame's burst.
    pub fn play_cues(&mut self, mut cues: Vec<Sfx>) {
        cues.sort_by(|a, b| b.priority().cmp(&a.priority()));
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
                if let Some(m) = &self.music {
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
        if let Some(m) = &self.music {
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
        // leftovers before launching a fresh loop.
        self.fade_out = None;
        if let Some(m) = &self.music {
            stop_sound(m);
        }
        self.duck_timer = 0.0;
        if let Some(m) = &self.music {
            // Respect mute: start the loop at zero volume so unmuting later
            // (via set_music_volume) brings it back seamlessly.
            let vol = if self.muted { 0.0 } else { self.music_volume };
            play_sound(m, PlaySoundParams { looped: true, volume: vol });
            self.music_playing = true;
        }
    }

    /// Stop the music with a short fade so the loop never clicks off.
    pub fn stop_music(&mut self) {
        if !self.music_playing {
            return;
        }
        if self.muted || self.fade_out.is_some() {
            // Already silent or already fading: a hard stop is click-free.
            self.fade_out = None;
            if let Some(m) = &self.music {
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
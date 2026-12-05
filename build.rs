// build.rs — Procedurally synthesizes every sound effect and the music loop as
// 16-bit PCM WAV files into ./assets at build time. No external audio assets
// are required; the whole soundtrack is generated from math.
//
// audio.rs embeds the generated files with include_bytes!, so the shipped
// binary carries the full soundtrack and needs no side files.

// The synthesis formulas deliberately index scratch buffers and pass an
// envelope's parameters explicitly; iterators and a parameter struct would
// obscure the DSP more than they help.
#![allow(clippy::needless_range_loop, clippy::too_many_arguments)]

use std::io::Write;

const SFX_RATE: u32 = 44100;
// Music is rendered at the same rate as the SFX: quad-snd resamples to the
// device rate anyway, and a 22050 Hz loop sounded dull next to the 44100 Hz
// effects once both played through the same output.
const MUSIC_RATE: u32 = 44100;

fn main() {
    let dir = std::path::Path::new("assets");
    std::fs::create_dir_all(dir).unwrap();

    // ---- Sound effects -----------------------------------------------------
    write_wav("assets/move.wav", &gen_move(), SFX_RATE);
    write_wav("assets/rotate.wav", &gen_rotate(), SFX_RATE);
    write_wav("assets/lock.wav", &gen_lock(), SFX_RATE);
    write_wav("assets/harddrop.wav", &gen_harddrop(), SFX_RATE);
    write_wav("assets/hold.wav", &gen_hold(), SFX_RATE);
    write_wav("assets/clear.wav", &gen_clear(), SFX_RATE);
    write_wav("assets/tetris.wav", &gen_tetris(), SFX_RATE);
    write_wav("assets/tspin.wav", &gen_tspin(), SFX_RATE);
    write_wav("assets/combo.wav", &gen_combo(), SFX_RATE);
    write_wav("assets/levelup.wav", &gen_levelup(), SFX_RATE);
    write_wav("assets/gameover.wav", &gen_gameover(), SFX_RATE);
    write_wav("assets/pause.wav", &gen_pause(), SFX_RATE);
    write_wav("assets/select.wav", &gen_select(), SFX_RATE);

    // ---- Music loop --------------------------------------------------------
    write_wav("assets/music.wav", &gen_music(), MUSIC_RATE);

    println!("cargo:rerun-if-changed=build.rs");
    // Regenerate if the generated WAVs are deleted or hand-edited. Cargo
    // fingerprints this path AFTER the script's writes complete, so the WAVs
    // we just wrote do not trigger a re-run on the next build (no loop).
    println!("cargo:rerun-if-changed=assets");
}

// ---------------------------------------------------------------------------
// WAV output
// ---------------------------------------------------------------------------

fn write_wav(path: &str, samples: &[i16], rate: u32) {
    let data_size = (samples.len() * 2) as u32;
    let mut buf: Vec<u8> = Vec::with_capacity(44 + samples.len() * 2);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_size).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&rate.to_le_bytes());
    buf.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_size.to_le_bytes());
    for s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    // Idempotent write: only touch the file when the bytes actually change.
    // This keeps `rerun-if-changed=assets` from forming a rebuild loop — a
    // no-op regeneration leaves the asset mtimes untouched.
    if let Ok(existing) = std::fs::read(path) {
        if existing == buf {
            return;
        }
    }
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(&buf).unwrap();
}

fn to_i16(buf: &[f32]) -> Vec<i16> {
    buf.iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect()
}

// ---------------------------------------------------------------------------
// Small DSP helpers
// ---------------------------------------------------------------------------

fn midi_to_freq(m: i32) -> f32 {
    440.0 * 2f32.powf((m - 69) as f32 / 12.0)
}

/// Deterministic pseudo-random noise (no external crates in build scripts).
struct Noise {
    state: u32,
}
impl Noise {
    fn new(seed: u32) -> Self {
        Noise { state: seed | 1 }
    }
    fn next(&mut self) -> f32 {
        // xorshift32
        self.state ^= self.state << 13;
        self.state ^= self.state >> 17;
        self.state ^= self.state << 5;
        (self.state as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// Simple one-pole lowpass to soften harsh waveforms.
///
/// The coefficient is exact digital -3 dB pole placement, so the response hits
/// exactly -3 dB at `cutoff` (the naive RC form alpha = dt/(rc+dt) lands a
/// bit low at high cutoffs relative to the sample rate).
fn lowpass(input: &[f32], cutoff: f32, rate: u32) -> Vec<f32> {
    let w = 2.0 * std::f32::consts::PI * cutoff / rate as f32;
    let k = 2.0 - w.cos();
    let b = k - (k * k - 1.0).max(0.0).sqrt();
    let alpha = 1.0 - b;
    let mut out = Vec::with_capacity(input.len());
    let mut prev = 0.0f32;
    for &x in input {
        prev += alpha * (x - prev);
        out.push(prev);
    }
    out
}

/// Render a single note into a buffer with an ADSR-ish envelope.
fn note(
    buf: &mut [f32],
    rate: u32,
    start: f32,
    dur: f32,
    freq: f32,
    amp: f32,
    wave: Wave,
    attack: f32,
    release: f32,
) {
    let start_i = (start * rate as f32).max(0.0) as usize;
    let end_i = ((start + dur) * rate as f32).min(buf.len() as f32) as usize;
    let mut phase = 0.0f32;
    let dphase = freq / rate as f32;
    for i in start_i..end_i {
        let t = (i - start_i) as f32 / rate as f32;
        let total = dur;
        // envelope
        let mut env = 1.0f32;
        if attack > 0.0 {
            env *= (t / attack).min(1.0);
        }
        let rel_start = total - release;
        if t > rel_start {
            env *= ((total - t) / release.max(1e-4)).min(1.0);
        }
        // exponential body decay for a plucky feel
        env *= (-3.0 * t / total.max(1e-4)).exp().max(0.05);

        phase += dphase;
        if phase >= 1.0 {
            phase -= 1.0;
        }
        let s = wave.sample(phase) * amp * env;
        buf[i] += s;
    }
}

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Square,
    Triangle,
    Saw,
}
impl Wave {
    fn sample(&self, p: f32) -> f32 {
        match self {
            Wave::Sine => (p * 2.0 * std::f32::consts::PI).sin(),
            Wave::Square => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            Wave::Triangle => {
                let x = p * 4.0;
                if x < 2.0 {
                    x - 1.0
                } else {
                    3.0 - x
                }
            }
            Wave::Saw => 2.0 * p - 1.0,
        }
    }
}

/// A drum kick: pitch-swept sine with fast decay.
fn kick(buf: &mut [f32], rate: u32, start: f32, amp: f32) {
    let dur = 0.13;
    let start_i = (start * rate as f32).max(0.0) as usize;
    let end_i = ((start + dur) * rate as f32).min(buf.len() as f32) as usize;
    let rel = (0.010 * rate as f32) as usize; // 10 ms release
    let mut phase = 0.0f32;
    for i in start_i..end_i {
        let t = (i - start_i) as f32 / rate as f32;
        let f = 45.0 + 115.0 * (-18.0 * t).exp();
        phase += f / rate as f32;
        let env = (-16.0 * t).exp() * release_ramp(i, end_i, rel);
        buf[i] += (phase * 2.0 * std::f32::consts::PI).sin() * amp * env;
    }
}

/// A snare: noise burst + tonal body.
fn snare(buf: &mut [f32], rate: u32, start: f32, amp: f32, noise: &mut Noise) {
    let dur = 0.12;
    let start_i = (start * rate as f32).max(0.0) as usize;
    let end_i = ((start + dur) * rate as f32).min(buf.len() as f32) as usize;
    let rel = (0.008 * rate as f32) as usize; // 8 ms release

    // The body sweeps 220 -> 180 Hz; integrate the frequency into a phase
    // instead of multiplying f(t) * t, which produces a chirp at the wrong
    // pitch (the old code's phase bug).
    let mut body_phase = 0.0f32;
    for i in start_i..end_i {
        let t = (i - start_i) as f32 / rate as f32;
        let rel_env = release_ramp(i, end_i, rel);
        let env = (-22.0 * t).exp() * rel_env;
        let n = noise.next() * env * amp;
        let f = 180.0 + 40.0 * (-30.0 * t).exp();
        body_phase += f / rate as f32;
        let body = (body_phase * 2.0 * std::f32::consts::PI).sin() * (-30.0 * t).exp() * amp * 0.5;
        buf[i] += n + body;
    }
}

/// A hi-hat: short bright noise with a 1.5 ms attack to soften the transient.
fn hat(buf: &mut [f32], rate: u32, start: f32, amp: f32, noise: &mut Noise) {
    let dur = 0.05;
    let start_i = (start * rate as f32).max(0.0) as usize;
    let end_i = ((start + dur) * rate as f32).min(buf.len() as f32) as usize;
    let rel = (0.005 * rate as f32) as usize; // 5 ms release
    let att = (0.0015 * rate as f32) as usize; // 1.5 ms attack
    for i in start_i..end_i {
        let t = (i - start_i) as f32 / rate as f32;
        let local = i - start_i;
        let atk = ((local as f32) / att as f32).min(1.0);
        let env = (-40.0 * t).exp() * atk * release_ramp(i, end_i, rel);
        buf[i] += noise.next() * env * amp;
    }
}

/// Subtract the mean so the waveform is centered. A DC offset wastes headroom
/// and thumps speakers when a looping buffer restarts.
fn remove_dc(buf: &mut [f32]) {
    if buf.is_empty() {
        return;
    }
    let mean = buf.iter().sum::<f32>() / buf.len() as f32;
    for s in buf.iter_mut() {
        *s -= mean;
    }
}

fn normalize(buf: &mut [f32], peak: f32) {
    remove_dc(buf);
    let max = buf.iter().fold(0.0f32, |m, &s| m.max(s.abs())).max(1e-6);
    let g = peak / max;
    for s in buf.iter_mut() {
        *s *= g;
    }
}

/// Linear release ramp: 1.0 until `rel_samples` remain, then fading toward 0.
/// Brings every buffer essentially to silence (the final sample is scaled by
/// 1/rel_samples, not exactly 0) so looped playback never clicks.
fn release_ramp(i: usize, n: usize, rel_samples: usize) -> f32 {
    let remaining = n.saturating_sub(i);
    if remaining >= rel_samples {
        1.0
    } else {
        remaining as f32 / rel_samples as f32
    }
}

// ---------------------------------------------------------------------------
// Sound effect generators
// ---------------------------------------------------------------------------

fn gen_move() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.05 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    // soft click: tiny noise + low thud. The 8 ms release ramp is applied
    // after normalize (below) so the buffer ends at true silence — this sound
    // fires on every DAS repeat, so any residual level would click.
    let rel = (0.008 * rate as f32) as usize;
    let mut noise = Noise::new(11);
    for i in 0..n {
        let t = i as f32 / rate as f32;
        // 1.5 ms attack on the noise so the DAS blip's onset isn't an abrupt
        // step (the 200 Hz thud starts at sin(0)=0, so only the noise needs
        // this). This sound fires on every ARR repeat, so a soft onset matters.
        let atk = (t / 0.0015).min(1.0);
        buf[i] += noise.next() * (-60.0 * t).exp() * atk * 0.25;
        buf[i] += (200.0 * t * 2.0 * std::f32::consts::PI).sin() * (-40.0 * t).exp() * 0.4;
    }
    normalize(&mut buf, 0.5);
    // Release ramp AFTER normalize: the decaying thud doesn't complete integer
    // periods, so remove_dc leaves a small DC residual that would otherwise
    // park the tail at -mean instead of ramping to silence. Scaling the
    // normalized buffer by the ramp drives that residual (and the signal) to
    // true zero at the last sample.
    for i in 0..n {
        buf[i] *= release_ramp(i, n, rel);
    }
    to_i16(&buf)
}

fn gen_rotate() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.07 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    // quick upward blip (8 ms release ramp, same reason as gen_move)
    let rel = (0.008 * rate as f32) as usize;
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / rate as f32;
        let f = 480.0 + 500.0 * (t / 0.07);
        phase += f / rate as f32;
        let env = (-30.0 * t).exp() * ((t / 0.005).min(1.0)) * release_ramp(i, n, rel);
        buf[i] += (phase * 2.0 * std::f32::consts::PI).sin() * env * 0.5;
    }
    normalize(&mut buf, 0.5);
    to_i16(&buf)
}

fn gen_lock() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.10 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    // Release ramp so the buffer ends at silence (the exponential decays
    // alone still leave ~8% residual at the end).
    let rel = (0.008 * rate as f32) as usize;
    let mut noise = Noise::new(22);
    for i in 0..n {
        let t = i as f32 / rate as f32;
        // 1.5 ms attack on the noise so its onset isn't an abrupt transient
        // (the sine thud starts at sin(0)=0, so only the noise needs this).
        let atk = (t / 0.0015).min(1.0);
        buf[i] += noise.next() * (-40.0 * t).exp() * atk * 0.3;
        buf[i] += (130.0 * t * 2.0 * std::f32::consts::PI).sin() * (-25.0 * t).exp() * 0.6;
    }
    normalize(&mut buf, 0.6);
    // Release ramp AFTER normalize so the DC residual left by remove_dc (the
    // thud doesn't complete integer periods) also ramps to true silence —
    // see the note in gen_move.
    for i in 0..n {
        buf[i] *= release_ramp(i, n, rel);
    }
    to_i16(&buf)
}

fn gen_harddrop() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.16 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    let mut noise = Noise::new(33);
    // Release ramp so the buffer ends at silence.
    let rel = (0.010 * rate as f32) as usize;
    // The thud sweeps 120 -> 60 Hz; integrate the frequency into a phase.
    // (The old f(t) * t form chirped at the wrong pitch.)
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / rate as f32;
        // 1.5 ms attack on the impact noise (see gen_lock).
        let atk = (t / 0.0015).min(1.0);
        // heavy thud + impact noise
        buf[i] += noise.next() * (-25.0 * t).exp() * atk * 0.5;
        let f = 60.0 + 60.0 * (-20.0 * t).exp();
        phase += f / rate as f32;
        buf[i] += (phase * 2.0 * std::f32::consts::PI).sin() * (-18.0 * t).exp() * 0.9;
    }
    normalize(&mut buf, 0.8);
    // Release ramp AFTER normalize so the DC residual left by remove_dc also
    // ramps to true silence — see the note in gen_move.
    for i in 0..n {
        buf[i] *= release_ramp(i, n, rel);
    }
    to_i16(&buf)
}

fn gen_hold() -> Vec<i16> {
    let rate = SFX_RATE;
    // 0.10s so the second note's release (starts 0.045 + 0.05 dur) is not
    // truncated at the buffer end.
    let n = (0.10 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    // two-tone chime
    note(
        &mut buf,
        rate,
        0.0,
        0.05,
        660.0,
        0.4,
        Wave::Sine,
        0.002,
        0.02,
    );
    note(
        &mut buf,
        rate,
        0.045,
        0.05,
        990.0,
        0.4,
        Wave::Sine,
        0.002,
        0.03,
    );
    normalize(&mut buf, 0.5);
    to_i16(&buf)
}

fn gen_clear() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.28 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    // rising major arpeggio C5-E5-G5
    let notes = [523.25, 659.25, 784.0];
    for (k, &f) in notes.iter().enumerate() {
        note(
            &mut buf,
            rate,
            k as f32 * 0.06,
            0.12,
            f,
            0.4,
            Wave::Triangle,
            0.003,
            0.05,
        );
    }
    // sparkle
    let mut noise = Noise::new(44);
    for i in 0..n {
        let t = i as f32 / rate as f32;
        // 1.5 ms attack so the sparkle's onset isn't an abrupt step (the
        // arpeggio notes already ramp in; only the noise needs this).
        let atk = (t / 0.0015).min(1.0);
        buf[i] += noise.next() * (-20.0 * t).exp() * atk * 0.06;
    }
    normalize(&mut buf, 0.6);
    to_i16(&buf)
}

fn gen_tetris() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.55 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    // big fanfare: C5-E5-G5-C6 with shimmer
    let notes = [523.25, 659.25, 784.0, 1046.5];
    for (k, &f) in notes.iter().enumerate() {
        note(
            &mut buf,
            rate,
            k as f32 * 0.08,
            0.22,
            f,
            0.45,
            Wave::Square,
            0.003,
            0.08,
        );
        note(
            &mut buf,
            rate,
            k as f32 * 0.08,
            0.22,
            f * 2.0,
            0.12,
            Wave::Sine,
            0.003,
            0.08,
        );
    }
    let mut noise = Noise::new(55);
    for i in 0..n {
        let t = i as f32 / rate as f32;
        buf[i] += noise.next() * (-8.0 * t).exp() * 0.05;
    }
    // The square-wave fanfare is harsh at the top; tame it with a 4.5 kHz
    // lowpass so the celebration doesn't fatigue the player.
    let mut lp = lowpass(&buf, 4500.0, rate);
    std::mem::swap(&mut buf, &mut lp);
    normalize(&mut buf, 0.75);
    to_i16(&buf)
}

fn gen_tspin() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.32 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    // mysterious rising minor arpeggio A4-C5-E5
    let notes = [440.0, 523.25, 659.25];
    for (k, &f) in notes.iter().enumerate() {
        note(
            &mut buf,
            rate,
            k as f32 * 0.07,
            0.14,
            f,
            0.4,
            Wave::Sine,
            0.003,
            0.05,
        );
    }
    normalize(&mut buf, 0.6);
    to_i16(&buf)
}

fn gen_combo() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.11 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    note(
        &mut buf,
        rate,
        0.0,
        0.09,
        880.0,
        0.4,
        Wave::Sine,
        0.002,
        0.04,
    );
    note(
        &mut buf,
        rate,
        0.0,
        0.09,
        1320.0,
        0.15,
        Wave::Sine,
        0.002,
        0.04,
    );
    normalize(&mut buf, 0.5);
    to_i16(&buf)
}

fn gen_levelup() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.42 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    // ascending run C5-D5-E5-G5-A5
    let notes = [523.25, 587.33, 659.25, 784.0, 880.0];
    for (k, &f) in notes.iter().enumerate() {
        note(
            &mut buf,
            rate,
            k as f32 * 0.06,
            0.14,
            f,
            0.4,
            Wave::Triangle,
            0.003,
            0.05,
        );
    }
    normalize(&mut buf, 0.6);
    to_i16(&buf)
}

fn gen_gameover() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.9 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    // descending minor phrase A4-G4-E4-C4 (slow, sad)
    let notes = [440.0, 392.0, 329.63, 261.63];
    for (k, &f) in notes.iter().enumerate() {
        note(
            &mut buf,
            rate,
            k as f32 * 0.18,
            0.3,
            f,
            0.4,
            Wave::Saw,
            0.01,
            0.12,
        );
    }
    let mut lp = lowpass(&buf, 1200.0, rate);
    std::mem::swap(&mut buf, &mut lp);
    normalize(&mut buf, 0.6);
    to_i16(&buf)
}

fn gen_pause() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.08 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    note(
        &mut buf,
        rate,
        0.0,
        0.06,
        440.0,
        0.35,
        Wave::Sine,
        0.002,
        0.03,
    );
    normalize(&mut buf, 0.4);
    to_i16(&buf)
}

fn gen_select() -> Vec<i16> {
    let rate = SFX_RATE;
    let n = (0.06 * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    note(
        &mut buf,
        rate,
        0.0,
        0.05,
        700.0,
        0.4,
        Wave::Square,
        0.001,
        0.02,
    );
    // Same 4.5 kHz tame as the tetris fanfare: this blip fires constantly on
    // menus, so it must never be piercing.
    let mut lp = lowpass(&buf, 4500.0, rate);
    std::mem::swap(&mut buf, &mut lp);
    normalize(&mut buf, 0.45);
    to_i16(&buf)
}

// ---------------------------------------------------------------------------
// Music: a 16-bar chiptune loop in A minor (~130 BPM)
// ---------------------------------------------------------------------------

fn gen_music() -> Vec<i16> {
    let rate = MUSIC_RATE;
    let bpm = 130.0;
    let beat = 60.0 / bpm; // seconds per beat
    let bars = 16;
    let beats_per_bar = 4;
    let total_beats = (bars * beats_per_bar) as f32;
    let n = (total_beats * beat * rate as f32) as usize;
    let mut buf = vec![0.0; n];
    let mut noise = Noise::new(777);

    // Chord progression: each chord lasts 2 bars.
    // Am - F - C - G  (repeated)
    // Chord tones as MIDI notes (root, third, fifth, octave).
    let chords: [[i32; 4]; 4] = [
        [57, 60, 64, 69], // Am: A3 C4 E4 A4
        [53, 57, 60, 65], // F:  F3 A3 C4 F4
        [48, 52, 55, 60], // C:  C3 E3 G3 C4
        [55, 59, 62, 67], // G:  G3 B3 D4 G4
    ];
    let chord_of_bar = |bar: usize| -> usize { (bar / 2) % 4 };

    // ---- Drums ----
    for bar in 0..bars {
        for b in 0..beats_per_bar {
            let t = (bar as f32 * beats_per_bar as f32 + b as f32) * beat;
            // four-on-the-floor kick
            kick(&mut buf, rate, t, 0.5);
            // backbeat snare on 2 and 4
            if b == 1 || b == 3 {
                snare(&mut buf, rate, t, 0.28, &mut noise);
            }
            // hi-hats on every 8th note
            hat(&mut buf, rate, t, 0.10, &mut noise);
            hat(&mut buf, rate, t + beat / 2.0, 0.07, &mut noise);
        }
    }

    // ---- Bass: 8th-note root pulses ----
    for bar in 0..bars {
        let chord = chords[chord_of_bar(bar)];
        let root = chord[0] - 12; // drop an octave for bass
        for b in 0..beats_per_bar * 2 {
            let t = (bar as f32 * beats_per_bar as f32 + b as f32 * 0.5) * beat;
            let f = midi_to_freq(root);
            note(
                &mut buf,
                rate,
                t,
                beat * 0.45,
                f,
                0.30,
                Wave::Square,
                0.002,
                0.03,
            );
        }
    }

    // ---- Arpeggio: 16th notes cycling chord tones ----
    for bar in 0..bars {
        let chord = chords[chord_of_bar(bar)];
        let seq = [0usize, 1, 2, 3, 2, 1]; // up-down pattern
        let steps = beats_per_bar * 4; // 16ths per bar
        for s in 0..steps {
            let t = (bar as f32 * beats_per_bar as f32 + s as f32 * 0.25) * beat;
            let idx = seq[s % seq.len()];
            let f = midi_to_freq(chord[idx]);
            note(
                &mut buf,
                rate,
                t,
                beat * 0.22,
                f,
                0.10,
                Wave::Saw,
                0.001,
                0.02,
            );
        }
    }

    // ---- Melody: a sparse, memorable lead over the loop ----
    // (start_beat, duration_beats, midi_note)
    //
    // The loop is 64 beats (16 bars), so the melody covers both halves:
    // beats 0-31 state the idea, beats 32-63 answer it and lead back to the
    // loop point. The old 24-note phrase left the second half melody-less.
    let melody: [(f32, f32, i32); 47] = [
        // -- first half (bars 0-7: Am Am F F C C G G) --
        (0.0, 1.0, 76),  // E5
        (1.0, 0.5, 72),  // C5
        (1.5, 0.5, 74),  // D5
        (2.0, 1.5, 76),  // E5
        (4.0, 1.0, 79),  // G5
        (5.0, 1.0, 76),  // E5
        (6.0, 2.0, 72),  // C5
        (8.0, 1.0, 74),  // D5
        (9.0, 1.0, 76),  // E5
        (10.0, 2.0, 79), // G5
        (12.0, 1.0, 81), // A5
        (13.0, 1.0, 79), // G5
        (14.0, 2.0, 76), // E5
        (16.0, 1.0, 72), // C5
        (17.0, 1.0, 74), // D5
        (18.0, 1.5, 76), // E5
        (20.0, 1.0, 79), // G5
        (21.0, 1.0, 81), // A5
        (22.0, 2.0, 84), // C6
        (24.0, 1.0, 81), // A5
        (25.0, 1.0, 79), // G5
        (26.0, 1.0, 76), // E5
        (28.0, 3.0, 74), // D5 (linger)
        (31.0, 1.0, 72), // C5 (resolve)
        // -- second half (bars 8-15: Am Am F F C C G G) --
        (32.0, 1.0, 81), // A5
        (33.0, 0.5, 79), // G5
        (33.5, 0.5, 76), // E5
        (34.0, 2.0, 72), // C5
        (36.0, 1.0, 79), // G5
        (37.0, 1.0, 76), // E5
        (38.0, 2.0, 72), // C5
        (40.0, 1.0, 77), // F5
        (41.0, 1.0, 76), // E5
        (42.0, 2.0, 72), // C5
        (44.0, 1.0, 72), // C5
        (45.0, 1.0, 74), // D5
        (46.0, 2.0, 77), // F5
        (48.0, 1.0, 76), // E5
        (49.0, 1.0, 79), // G5
        (50.0, 2.0, 84), // C6
        (52.0, 1.0, 79), // G5
        (53.0, 1.0, 76), // E5
        (54.0, 1.0, 74), // D5
        (55.0, 1.0, 72), // C5
        (56.0, 2.0, 74), // D5 (over G)
        (58.0, 1.0, 71), // B4 (over G)
        (59.0, 1.0, 74), // D5 — leads back to E5 at the loop point
    ];
    for &(sb, db, m) in melody.iter() {
        let t = sb * beat;
        let f = midi_to_freq(m);
        // lead: sine with a touch of vibrato + soft octave shimmer
        note(
            &mut buf,
            rate,
            t,
            db * beat * 0.9,
            f,
            0.22,
            Wave::Sine,
            0.008,
            0.06,
        );
        note(
            &mut buf,
            rate,
            t,
            db * beat * 0.9,
            f * 2.0,
            0.05,
            Wave::Sine,
            0.008,
            0.06,
        );
    }

    // Gentle lowpass to glue the mix, then normalize.
    let mut lp = lowpass(&buf, 6000.0, rate);
    std::mem::swap(&mut buf, &mut lp);
    normalize(&mut buf, 0.85);
    to_i16(&buf)
}

// main.rs — Application state machine, input handling (with DAS/ARR), and the
// macroquad game loop. Ties the simulation (game.rs) to presentation
// (render.rs), effects (fx.rs), sound (audio.rs), and generated textures
// (textures.rs).

mod audio;
mod fx;
mod game;
mod pieces;
mod render;
mod rng;
mod textures;

use audio::{Audio, Sfx};
use fx::Fx;
use game::{Game, GameEvent, GameState, TSpinKind, BOARD_W};
use macroquad::prelude::*;
use render::{Layout, PIECE_COLORS};
use textures::Textures;

// Delayed Auto Shift (horizontal repeat) tuning.
const DAS: f32 = 0.150;
const ARR: f32 = 0.033;
/// Seconds for the game-over overlay to fade in.
const GAMEOVER_REVEAL_TIME: f32 = 0.6;
/// Minimum spacing between move blips, so ARR repeats don't machine-gun.
const MOVE_SFX_COOLDOWN: f32 = 0.055;

#[derive(PartialEq)]
enum Screen {
    Title,
    Playing,
    GameOver,
}

/// Discrete actions buffered while the board is mid-clear-animation (there is
/// no live piece to act on), applied the moment play resumes. Last press wins.
#[derive(Clone, Copy, PartialEq)]
enum PendingAction {
    RotateCW,
    RotateCCW,
    HardDrop,
    Hold,
    MoveLeft,
    MoveRight,
}

struct DasState {
    direction: i32, // -1 left, +1 right, 0 none
    timer: f32,
    repeating: bool,
    arr_accum: f32,
}

impl DasState {
    fn new() -> Self {
        DasState {
            direction: 0,
            timer: 0.0,
            repeating: false,
            arr_accum: 0.0,
        }
    }
    fn reset(&mut self) {
        self.direction = 0;
        self.timer = 0.0;
        self.repeating = false;
        self.arr_accum = 0.0;
    }
}

struct App {
    game: Game,
    audio: Audio,
    fx: Fx,
    tex: Textures,
    screen: Screen,
    high_score: u64,
    is_new_record: bool,
    layout: Layout,
    das: DasState,
    seed: u64,
    /// Buffered discrete action during the clear animation.
    pending: Option<PendingAction>,
    /// Time since the game-over trigger, for the overlay fade-in.
    gameover_t: f32,
    /// Time since the pause trigger, for the pause-overlay fade-in.
    pause_t: f32,
    /// Countdown gating the move SFX during ARR repeats.
    move_sfx_cooldown: f32,
    /// True when a HardDrop was consumed this frame; suppresses the Lock thud
    /// that hard_drop() always emits right after it.
    hard_drop_frame: bool,
}

fn fresh_seed() -> u64 {
    let base = (get_time() * 1_000_000.0) as u64;
    base ^ ((std::process::id() as u64) << 32) ^ 0x1A2B3C4D5E6F
}

fn home_dir() -> std::path::PathBuf {
    // Fallback to "." if HOME is unset: acceptable for a game, but it means
    // the score file would land in the working directory in that case.
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// Per-platform user data directory for the high-score file.
fn highscore_dir() -> std::path::PathBuf {
    #[cfg(target_os = "macos")]
    {
        let mut p = home_dir();
        p.push("Library");
        p.push("Application Support");
        p.push("Tetris");
        return p;
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("APPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        return base.join("Tetris");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                let mut h = home_dir();
                h.push(".local");
                h.push("share");
                h
            });
        return base.join("Tetris");
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", unix)))]
    {
        return std::path::PathBuf::from(".");
    }
}

fn load_high_score() -> u64 {
    std::fs::read_to_string(highscore_dir().join("highscore.txt"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

fn save_high_score(score: u64) {
    let dir = highscore_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    // Atomic save: write a temp file, then rename over the target. A reader
    // in another process can never observe a partially written file.
    let tmp = dir.join("highscore.txt.tmp");
    let final_path = dir.join("highscore.txt");
    let body = format!("{}", score);
    if std::fs::write(&tmp, &body).is_ok() {
        if std::fs::rename(&tmp, &final_path).is_err() {
            // Rename failed (permissions, disk-full, or a transient OS
            // error): fall back to a direct write so the score is not
            // silently lost, then remove the orphaned temp file.
            let _ = std::fs::write(&final_path, &body);
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

impl App {
    async fn new() -> Self {
        let seed = fresh_seed();
        App {
            game: Game::new(seed),
            audio: Audio::new().await,
            fx: Fx::new(),
            tex: Textures::generate(),
            screen: Screen::Title,
            high_score: load_high_score(),
            is_new_record: false,
            layout: Layout::new(1280.0, 720.0),
            das: DasState::new(),
            seed,
            pending: None,
            gameover_t: 0.0,
            pause_t: 0.0,
            move_sfx_cooldown: 0.0,
            hard_drop_frame: false,
        }
    }

    fn start_game(&mut self) {
        self.seed = fresh_seed();
        self.game = Game::new(self.seed);
        self.fx = Fx::new();
        self.das.reset();
        self.is_new_record = false;
        self.pending = None;
        self.gameover_t = 0.0;
        self.move_sfx_cooldown = 0.0;
        self.hard_drop_frame = false;
        self.screen = Screen::Playing;
        self.audio.play_cue(Sfx::Select);
        self.audio.start_music();
    }

    // -- update -------------------------------------------------------------

    fn update(&mut self, dt: f32) {
        self.layout = Layout::new(screen_width(), screen_height());
        self.fx.update(dt, self.game.state == GameState::Paused);
        self.audio.update(dt);
        self.move_sfx_cooldown = (self.move_sfx_cooldown - dt).max(0.0);

        // Mute toggle works on every screen.
        if is_key_pressed(KeyCode::M) {
            self.audio.toggle_mute();
        }

        match self.screen {
            Screen::Title => self.update_title(),
            Screen::Playing => self.update_playing(dt),
            Screen::GameOver => {
                self.gameover_t += dt;
                self.update_gameover();
            }
        }
    }

    fn update_title(&mut self) {
        if is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::Space) {
            self.start_game();
        }
    }

    fn update_gameover(&mut self) {
        if is_key_pressed(KeyCode::R) || is_key_pressed(KeyCode::Enter) {
            self.start_game();
        }
        if is_key_pressed(KeyCode::Escape) {
            self.screen = Screen::Title;
            self.audio.play_cue(Sfx::Select);
        }
    }

    fn update_playing(&mut self, dt: f32) {
        // Pause toggle. Pause is allowed mid-clear as well: the animation
        // freezes exactly where it is (game.pause() handles the state save).
        if is_key_pressed(KeyCode::Escape) || is_key_pressed(KeyCode::P) {
            match self.game.state {
                GameState::Playing | GameState::Clearing => {
                    self.game.pause();
                    self.pause_t = 0.0;
                    self.audio.play_cue(Sfx::Pause);
                    self.audio.pause_music();
                }
                GameState::Paused => {
                    self.game.resume();
                    self.audio.play_cue(Sfx::Pause);
                    self.audio.resume_music();
                }
                GameState::GameOver => {}
            }
        }

        if self.game.state == GameState::Paused {
            self.pause_t += dt;
            return;
        }
        if self.game.state == GameState::GameOver {
            return;
        }

        // Discrete actions. During the clear animation there is no live
        // piece, so buffer the last press and apply it when play resumes.
        let clearing = self.game.state == GameState::Clearing;
        if !clearing {
            if is_key_pressed(KeyCode::Up) || is_key_pressed(KeyCode::X) {
                self.game.rotate_cw();
            }
            if is_key_pressed(KeyCode::Z) {
                self.game.rotate_ccw();
            }
            if is_key_pressed(KeyCode::Space) {
                self.game.hard_drop();
            }
            if is_key_pressed(KeyCode::C)
                || is_key_pressed(KeyCode::LeftShift)
                || is_key_pressed(KeyCode::RightShift)
            {
                self.game.hold_piece();
            }
        } else {
            if is_key_pressed(KeyCode::Up) || is_key_pressed(KeyCode::X) {
                self.pending = Some(PendingAction::RotateCW);
            }
            if is_key_pressed(KeyCode::Z) {
                self.pending = Some(PendingAction::RotateCCW);
            }
            if is_key_pressed(KeyCode::Space) {
                self.pending = Some(PendingAction::HardDrop);
            }
            if is_key_pressed(KeyCode::C)
                || is_key_pressed(KeyCode::LeftShift)
                || is_key_pressed(KeyCode::RightShift)
            {
                self.pending = Some(PendingAction::Hold);
            }
        }

        let soft = is_key_down(KeyCode::Down);

        self.update_das(dt, clearing);

        self.game.tick(dt, soft);

        // Apply a buffered action now that the next piece has spawned.
        if self.game.state == GameState::Playing {
            if let Some(action) = self.pending.take() {
                match action {
                    PendingAction::RotateCW => {
                        self.game.rotate_cw();
                    }
                    PendingAction::RotateCCW => {
                        self.game.rotate_ccw();
                    }
                    PendingAction::HardDrop => self.game.hard_drop(),
                    PendingAction::Hold => self.game.hold_piece(),
                    PendingAction::MoveLeft => {
                        self.game.move_left();
                    }
                    PendingAction::MoveRight => {
                        self.game.move_right();
                    }
                }
            }
        }

        self.consume_events();
    }

    fn update_das(&mut self, dt: f32, clearing: bool) {
        let left = is_key_down(KeyCode::Left);
        let right = is_key_down(KeyCode::Right);

        if is_key_pressed(KeyCode::Left) && !right {
            self.das_arm(-1, clearing);
        } else if is_key_pressed(KeyCode::Right) && !left {
            self.das_arm(1, clearing);
        }

        if self.das.direction != 0 {
            let held = if self.das.direction == -1 { left } else { right };
            if !held {
                // If the opposite direction is still held, re-arm for it
                // immediately instead of going dead until a fresh press
                // (e.g. Right was pressed while Left was held, then Left
                // was released).
                let other = if self.das.direction == -1 { right } else { left };
                if other {
                    self.das_arm(-self.das.direction, clearing);
                } else {
                    self.das.reset();
                    return;
                }
            }
        } else if left != right {
            // Fallback: exactly one direction is held but DAS is not armed
            // (e.g. both keys were pressed on the same frame). Arm the held
            // one so it is not ignored until a physical re-press.
            self.das_arm(if left { -1 } else { 1 }, clearing);
        }

        if self.das.direction != 0 {
            self.das.timer += dt;
            if !self.das.repeating {
                if self.das.timer >= DAS {
                    self.das.repeating = true;
                    self.das.arr_accum = 0.0;
                    if !clearing {
                        self.das_move();
                    }
                }
            } else {
                self.das.arr_accum += dt;
                let mut guard = 0;
                while self.das.arr_accum >= ARR && guard < 10 {
                    self.das.arr_accum -= ARR;
                    guard += 1;
                    if !clearing {
                        self.das_move();
                    }
                }
            }
        }
    }

    /// Arm DAS for `dir`: immediate step, then charge toward auto-repeat.
    fn das_arm(&mut self, dir: i32, clearing: bool) {
        self.das.direction = dir;
        self.das.timer = 0.0;
        self.das.repeating = false;
        self.das.arr_accum = 0.0;
        if clearing {
            // Buffer the move only if no action is already queued: a key
            // release re-arming DAS must not clobber a deliberately buffered
            // discrete action (e.g. a hard drop) during the clear window.
            if self.pending.is_none() {
                self.pending = Some(if dir == -1 {
                    PendingAction::MoveLeft
                } else {
                    PendingAction::MoveRight
                });
            }
        } else if dir == -1 {
            self.game.move_left();
        } else {
            self.game.move_right();
        }
    }

    fn das_move(&mut self) {
        if self.das.direction == -1 {
            self.game.move_left();
        } else {
            self.game.move_right();
        }
    }

    // -- events -> audio & fx ----------------------------------------------

    fn consume_events(&mut self) {
        self.hard_drop_frame = false;
        // Collect one-shots and launch them in priority order so a celebration
        // fanfare is never starved by an earlier impact thud (the bus limiter
        // is launch-time-only). See Audio::play_cues.
        let mut cues: Vec<Sfx> = Vec::new();
        let events = std::mem::take(&mut self.game.events);
        for ev in events {
            match ev {
                GameEvent::Move => {
                    // Rate-limit the blip so ARR repeats stay pleasant.
                    if self.move_sfx_cooldown <= 0.0 {
                        cues.push(Sfx::Move);
                        self.move_sfx_cooldown = MOVE_SFX_COOLDOWN;
                    }
                }
                GameEvent::Rotate => cues.push(Sfx::Rotate),
                GameEvent::Hold => cues.push(Sfx::Hold),
                GameEvent::HardDrop { distance, piece } => {
                    self.hard_drop_frame = true;
                    cues.push(Sfx::HardDrop);
                    self.fx.add_shake(3.0 + (distance as f32).min(12.0) * 0.7);
                    let color = render::piece_color(piece.kind);
                    for &(cx, cy) in piece.kind.cells(piece.rot).iter() {
                        let (x, y) = render::cell_center(&self.layout, piece.x + cx, piece.y + cy);
                        self.fx.burst(x, y + self.layout.cell * 0.4, color, 3, 130.0);
                    }
                }
                GameEvent::Lock { piece } => {
                    // A hard drop already made its own impact sound this
                    // frame; the lock thud underneath it would just clip.
                    if !self.hard_drop_frame {
                        cues.push(Sfx::Lock);
                    }
                    let color = render::piece_color(piece.kind);
                    for &(cx, cy) in piece.kind.cells(piece.rot).iter() {
                        let (x, y) = render::cell_center(&self.layout, piece.x + cx, piece.y + cy);
                        self.fx.sparks(x, y, color, 2);
                    }
                }
                GameEvent::LineClear {
                    count,
                    tspin,
                    b2b,
                    perfect,
                    points,
                } => {
                    if tspin != TSpinKind::None {
                        cues.push(Sfx::TSpin);
                    } else if count >= 4 {
                        cues.push(Sfx::Tetris);
                    } else {
                        cues.push(Sfx::Clear);
                    }
                    // Dip the music so the clear punches through the mix.
                    self.audio.duck_music();
                    self.fx.add_shake(4.0 + (count as f32).min(4.0) * 2.0);
                    self.fx.add_flash(0.08 + count as f32 * 0.10);
                    self.spawn_clear_particles();

                    let label = if tspin == TSpinKind::Full {
                        "T-SPIN"
                    } else if tspin == TSpinKind::Mini {
                        "T-SPIN MINI"
                    } else {
                        match count {
                            1 => "SINGLE",
                            2 => "DOUBLE",
                            3 => "TRIPLE",
                            _ => "TETRIS",
                        }
                    };
                    let cx = self.layout.field_x + self.layout.field_w / 2.0;
                    let cy = self.layout.field_y + self.layout.field_h * 0.40;
                    let color = if count >= 4 || tspin != TSpinKind::None {
                        Color::new(1.0, 0.85, 0.2, 1.0)
                    } else {
                        Color::new(0.5, 0.9, 1.0, 1.0)
                    };
                    self.fx.popup(label, cx, cy, self.layout.cell * 0.7, color);
                    self.fx.popup(
                        &format!("+{}", points),
                        cx,
                        cy + self.layout.cell * 0.8,
                        self.layout.cell * 0.5,
                        Color::new(1.0, 1.0, 1.0, 1.0),
                    );
                    if b2b {
                        self.fx.popup(
                            "BACK-TO-BACK",
                            cx,
                            cy - self.layout.cell * 0.8,
                            self.layout.cell * 0.45,
                            Color::new(1.0, 0.5, 0.2, 1.0),
                        );
                    }
                    if perfect {
                        self.fx.popup(
                            "PERFECT CLEAR!",
                            cx,
                            cy - self.layout.cell * 1.4,
                            self.layout.cell * 0.6,
                            Color::new(0.3, 1.0, 0.6, 1.0),
                        );
                    }
                }
                GameEvent::Combo(n) => {
                    cues.push(Sfx::Combo);
                    let cx = self.layout.field_x + self.layout.field_w / 2.0;
                    let cy = self.layout.field_y + self.layout.field_h * 0.62;
                    self.fx.popup(
                        &format!("COMBO x{}", n),
                        cx,
                        cy,
                        self.layout.cell * 0.55,
                        Color::new(0.3, 1.0, 0.6, 1.0),
                    );
                }
                GameEvent::LevelUp(new_level) => {
                    cues.push(Sfx::LevelUp);
                    self.fx.add_flash(0.25);
                    let cx = self.layout.field_x + self.layout.field_w / 2.0;
                    let cy = self.layout.field_y + self.layout.field_h * 0.30;
                    self.fx.popup(
                        &format!("LEVEL {}", new_level),
                        cx,
                        cy,
                        self.layout.cell * 0.6,
                        Color::new(0.6, 0.8, 1.0, 1.0),
                    );
                }
                GameEvent::TSpinNoClear { kind, points } => {
                    cues.push(Sfx::TSpin);
                    self.fx.add_shake(2.5);
                    let cx = self.layout.field_x + self.layout.field_w / 2.0;
                    let cy = self.layout.field_y + self.layout.field_h * 0.45;
                    let label = if kind == TSpinKind::Full {
                        "T-SPIN"
                    } else {
                        "T-SPIN MINI"
                    };
                    self.fx.popup(
                        label,
                        cx,
                        cy,
                        self.layout.cell * 0.6,
                        Color::new(1.0, 0.85, 0.2, 1.0),
                    );
                    self.fx.popup(
                        &format!("+{}", points),
                        cx,
                        cy + self.layout.cell * 0.7,
                        self.layout.cell * 0.45,
                        Color::new(1.0, 1.0, 1.0, 1.0),
                    );
                }
                GameEvent::GameOver => {
                    cues.push(Sfx::GameOver);
                    self.audio.stop_music();
                    self.screen = Screen::GameOver;
                    self.gameover_t = 0.0;
                    if self.game.score > self.high_score {
                        self.high_score = self.game.score;
                        self.is_new_record = true;
                        save_high_score(self.high_score);
                    }
                }
            }
        }
        // Launch all collected one-shots in priority order (fanfares first).
        self.audio.play_cues(cues);
    }

    fn spawn_clear_particles(&mut self) {
        let rows = self.game.clearing_rows.clone();
        for row in rows {
            for col in 0..BOARD_W {
                let v = self.game.board_cell(col, row as i32);
                let color = if v != 0 {
                    PIECE_COLORS[((v - 1) as usize).min(6)]
                } else {
                    Color::new(0.6, 0.8, 1.0, 1.0)
                };
                let (x, y) = render::cell_center(&self.layout, col, row as i32);
                self.fx.burst(x, y, color, 3, 230.0);
            }
        }
    }

    // -- draw ---------------------------------------------------------------

    fn draw(&self) {
        match self.screen {
            Screen::Title => render::draw_title(get_time() as f32, self.high_score, &self.tex),
            Screen::Playing => {
                render::draw_game(&self.game, &self.fx, &self.layout, get_time() as f32, &self.tex);
                if self.game.state == GameState::Paused {
                    // Smoothstep fade-in, matching the game-over overlay.
                    let t = (self.pause_t / 0.15).clamp(0.0, 1.0);
                    render::draw_pause_overlay(t * t * (3.0 - 2.0 * t));
                }
            }
            Screen::GameOver => {
                render::draw_game(&self.game, &self.fx, &self.layout, get_time() as f32, &self.tex);
                // Smoothstep fade-in so the overlay doesn't pop in harshly.
                let t = (self.gameover_t / GAMEOVER_REVEAL_TIME).clamp(0.0, 1.0);
                let reveal = t * t * (3.0 - 2.0 * t);
                render::draw_gameover_overlay(
                    &self.game,
                    self.high_score,
                    self.is_new_record,
                    reveal,
                    get_time() as f32,
                );
            }
        }
        if self.audio.is_muted() {
            draw_text(
                "MUTED  (M)",
                14.0,
                screen_height() - 14.0,
                16.0,
                Color::new(1.0, 0.55, 0.35, 0.85),
            );
        }
    }
}

fn window_conf() -> Conf {
    Conf {
        window_title: "Tetris — Rust Edition".to_string(),
        window_width: 1280,
        window_height: 720,
        window_resizable: true,
        high_dpi: true,
        // MSAA does nothing for 2D texture blits; skip the extra buffer.
        sample_count: 1,
        ..Default::default()
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    let mut app = App::new().await;
    loop {
        // Clamp dt so an alt-tab or slow frame can't cause a physics spiral.
        let dt = get_frame_time().min(0.05);
        app.update(dt);
        app.draw();
        next_frame().await;
    }
}
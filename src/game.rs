// game.rs — Core Tetris simulation. Pure logic, no rendering or audio. The
// presentation layer (main.rs / render.rs) consumes `events` to drive sound and
// visual effects, which keeps the simulation deterministic and unit-testable.

use crate::pieces::{kicks, PieceType, ALL_PIECES};
use crate::rng::Rng;

pub const BOARD_W: i32 = 10;
pub const BOARD_H: usize = 22; // 2 hidden spawn rows + 20 visible
pub const HIDDEN_ROWS: usize = 2;
pub const VISIBLE_ROWS: usize = BOARD_H - HIDDEN_ROWS;

pub const LOCK_DELAY: f32 = 0.5;
pub const MAX_LOCK_RESETS: u32 = 15;
pub const CLEAR_DURATION: f32 = 0.30;
pub const SOFT_DROP_FACTOR: f32 = 20.0;
pub const PREVIEW_COUNT: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Piece {
    pub kind: PieceType,
    pub rot: u8,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TSpinKind {
    None,
    Mini,
    Full,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GameState {
    Playing,
    Paused,
    Clearing,
    GameOver,
}

/// Emitted by the simulation; consumed by the presentation layer.
#[derive(Clone, Copy, Debug)]
pub enum GameEvent {
    Move,
    Rotate,
    HardDrop {
        distance: i32,
        piece: Piece,
    },
    Lock {
        piece: Piece,
    },
    Hold,
    LineClear {
        count: u32,
        tspin: TSpinKind,
        b2b: bool,
        perfect: bool,
        points: u64,
    },
    Combo(u32),
    LevelUp(u32),
    /// A T-spin locked without clearing any lines (still scores).
    TSpinNoClear {
        kind: TSpinKind,
        points: u64,
    },
    GameOver,
}

pub struct Game {
    pub board: Vec<u8>, // BOARD_W * BOARD_H; 0 = empty, else color_index+1
    pub current: Option<Piece>,
    pub hold: Option<PieceType>,
    pub hold_used: bool,
    pub queue: Vec<PieceType>,
    pub rng: Rng,
    pub score: u64,
    pub lines: u32,
    pub level: u32,
    pub combo: i32,
    pub b2b_active: bool,
    pub state: GameState,

    // timers
    pub gravity_timer: f32,
    pub lock_timer: f32,
    pub lock_reset_count: u32,
    pub grounded: bool,
    pub elapsed: f32,

    // clearing animation
    pub clearing_rows: Vec<usize>,
    pub clear_timer: f32,

    // T-spin needs to know the last action was a rotation
    pub last_action_rotation: bool,
    /// Index of the wall-kick offset used by the last successful rotation.
    /// The 5th (index 4) "face" kick upgrades a Mini T-spin to a Full one.
    last_kick_index: usize,

    /// State to return to when unpausing (pause is allowed mid-clear).
    paused_from: Option<GameState>,

    // stats
    pub pieces_placed: u64,

    // 7-bag internals
    bag: Vec<PieceType>,

    // event queue for the presentation layer
    pub events: Vec<GameEvent>,
}

impl Game {
    pub fn new(seed: u64) -> Self {
        let mut g = Game {
            board: vec![0; (BOARD_W as usize) * BOARD_H],
            current: None,
            hold: None,
            hold_used: false,
            queue: Vec::new(),
            rng: Rng::new(seed),
            score: 0,
            lines: 0,
            level: 1,
            combo: -1,
            b2b_active: false,
            state: GameState::Playing,
            gravity_timer: 0.0,
            lock_timer: 0.0,
            lock_reset_count: 0,
            grounded: false,
            elapsed: 0.0,
            clearing_rows: Vec::new(),
            clear_timer: 0.0,
            last_action_rotation: false,
            last_kick_index: 0,
            paused_from: None,
            pieces_placed: 0,
            bag: Vec::new(),
            events: Vec::new(),
        };
        g.ensure_queue();
        g.spawn_next();
        g
    }

    // -- queue / spawning ---------------------------------------------------

    fn draw_from_bag(&mut self) -> PieceType {
        if self.bag.is_empty() {
            self.bag = ALL_PIECES.to_vec();
            self.rng.shuffle(&mut self.bag);
        }
        self.bag.pop().unwrap()
    }

    fn ensure_queue(&mut self) {
        // Keep one extra piece beyond the preview window: `spawn_next` pops
        // one, leaving exactly PREVIEW_COUNT upcoming pieces to display.
        while self.queue.len() < PREVIEW_COUNT + 1 {
            let kind = self.draw_from_bag();
            self.queue.push(kind);
        }
    }

    fn spawn_position(kind: PieceType) -> (i32, i32) {
        // Center the piece's bounding box over the 10-wide field: I (4 wide)
        // lands on column 3, O (2 wide) on column 4, 3-wide pieces on column 3.
        //
        // Deliberate deviation from the guideline: we spawn at y = 1 instead
        // of y = 0 so the piece is at least half-visible immediately. Guideline
        // games hide the spawn entirely in the two buffer rows; showing the
        // player their piece right away reads better at casual difficulty.
        let x = ((BOARD_W - kind.box_size() as i32) / 2).max(0);
        (x, 1)
    }

    fn spawn(&mut self, kind: PieceType) {
        let (sx, sy) = Self::spawn_position(kind);
        let p = Piece {
            kind,
            rot: 0,
            x: sx,
            y: sy,
        };
        if self.collides(p) {
            // Block out — no room for the new piece.
            self.current = Some(p);
            self.state = GameState::GameOver;
            self.events.push(GameEvent::GameOver);
            return;
        }
        self.current = Some(p);
        self.gravity_timer = 0.0;
        self.lock_timer = 0.0;
        self.lock_reset_count = 0;
        self.grounded = false;
        self.last_action_rotation = false;
        self.hold_used = false;
    }

    fn spawn_next(&mut self) {
        self.ensure_queue();
        let kind = self.queue.remove(0);
        self.spawn(kind);
    }

    // -- collision ----------------------------------------------------------

    pub fn collides(&self, p: Piece) -> bool {
        for &(cx, cy) in p.kind.cells(p.rot).iter() {
            let bx = p.x + cx;
            let by = p.y + cy;
            if !(0..BOARD_W).contains(&bx) || by >= BOARD_H as i32 {
                return true;
            }
            if by < 0 {
                continue; // above the board is allowed
            }
            if self.board[(by as usize) * (BOARD_W as usize) + bx as usize] != 0 {
                return true;
            }
        }
        false
    }

    pub fn board_cell(&self, x: i32, y: i32) -> u8 {
        if !(0..BOARD_W).contains(&x) || !(0..BOARD_H as i32).contains(&y) {
            return 0;
        }
        self.board[(y as usize) * (BOARD_W as usize) + x as usize]
    }

    fn is_grounded(&self) -> bool {
        if let Some(p) = self.current {
            self.collides(Piece { y: p.y + 1, ..p })
        } else {
            false
        }
    }

    // -- movement -----------------------------------------------------------

    fn reset_lock(&mut self) {
        if self.lock_reset_count < MAX_LOCK_RESETS {
            self.lock_timer = 0.0;
            self.lock_reset_count += 1;
        }
    }

    pub fn try_move(&mut self, dx: i32, dy: i32) -> bool {
        let p = match self.current {
            Some(p) => p,
            None => return false,
        };
        let np = Piece {
            x: p.x + dx,
            y: p.y + dy,
            ..p
        };
        let was_grounded = self.is_grounded();
        if self.collides(np) {
            return false;
        }
        self.current = Some(np);
        self.last_action_rotation = false;
        // Consume a lock-reset whenever either endpoint is grounded: mid-air
        // wiggles stay free, but stepping off a ledge counts against the cap
        // so ledge-hopping cannot stall the piece indefinitely.
        if was_grounded || self.is_grounded() {
            self.reset_lock();
        }
        true
    }

    pub fn move_left(&mut self) -> bool {
        if self.try_move(-1, 0) {
            self.events.push(GameEvent::Move);
            true
        } else {
            false
        }
    }

    pub fn move_right(&mut self) -> bool {
        if self.try_move(1, 0) {
            self.events.push(GameEvent::Move);
            true
        } else {
            false
        }
    }

    fn gravity_step(&mut self) -> bool {
        let p = match self.current {
            Some(p) => p,
            None => return false,
        };
        let np = Piece { y: p.y + 1, ..p };
        if self.collides(np) {
            return false;
        }
        self.current = Some(np);
        // Gravity is not a player action: it must invalidate T-spin credit,
        // otherwise a player could rotate in mid-air and let gravity carry the
        // piece into a T-slot for free T-spin points.
        self.last_action_rotation = false;
        true
    }

    pub fn rotate(&mut self, dir: i32) -> bool {
        let p = match self.current {
            Some(p) => p,
            None => return false,
        };
        if p.kind == PieceType::O {
            return false; // O never rotates
        }
        let from = p.rot;
        let to = (from as i32 + dir).rem_euclid(4) as u8;
        let was_grounded = self.is_grounded();
        for (i, &(kx, ky)) in kicks(p.kind, from, to).iter().enumerate() {
            let np = Piece {
                kind: p.kind,
                rot: to,
                x: p.x + kx,
                y: p.y - ky, // SRS +y is up; screen +y is down
            };
            if !self.collides(np) {
                self.current = Some(np);
                self.last_action_rotation = true;
                self.last_kick_index = i;
                // Same cap rule as try_move: a rotation that leaves (or lands
                // on) the ground consumes a reset, mid-air spins stay free.
                if was_grounded || self.is_grounded() {
                    self.reset_lock();
                }
                self.events.push(GameEvent::Rotate);
                return true;
            }
        }
        false
    }

    pub fn rotate_cw(&mut self) -> bool {
        self.rotate(1)
    }

    pub fn rotate_ccw(&mut self) -> bool {
        self.rotate(-1)
    }

    pub fn hard_drop(&mut self) {
        let p = match self.current {
            Some(p) => p,
            None => return,
        };
        let mut np = p;
        let mut dist = 0;
        while !self.collides(Piece { y: np.y + 1, ..np }) {
            np = Piece { y: np.y + 1, ..np };
            dist += 1;
        }
        self.current = Some(np);
        self.score += 2 * dist as u64;
        // Deliberately NOT clearing last_action_rotation here: the standard
        // TSD execution is rotate + hard drop, and guideline games credit the
        // T-spin. The 3-corner test in detect_tspin still gates the award, so
        // a mid-air rotate onto flat ground scores nothing. Gravity (not a
        // player action) does clear the flag in gravity_step.
        self.events.push(GameEvent::HardDrop {
            distance: dist,
            piece: np,
        });
        self.lock_piece();
    }

    pub fn hold_piece(&mut self) {
        if self.hold_used {
            return;
        }
        let p = match self.current {
            Some(p) => p,
            None => return,
        };
        let kind = p.kind;
        if let Some(held) = self.hold {
            self.hold = Some(kind);
            self.spawn(held);
        } else {
            self.hold = Some(kind);
            self.spawn_next();
        }
        self.hold_used = true;
        self.events.push(GameEvent::Hold);
    }

    // -- locking & scoring --------------------------------------------------

    fn row_full(&self, row: usize) -> bool {
        (0..BOARD_W as usize).all(|c| self.board[row * (BOARD_W as usize) + c] != 0)
    }

    fn row_empty(&self, row: usize) -> bool {
        (0..BOARD_W as usize).all(|c| self.board[row * (BOARD_W as usize) + c] == 0)
    }

    fn cell_filled(&self, x: i32, y: i32) -> bool {
        if !(0..BOARD_W).contains(&x) || y >= BOARD_H as i32 {
            return true; // walls and floor count as filled for T-spin
        }
        if y < 0 {
            return false;
        }
        self.board[(y as usize) * (BOARD_W as usize) + x as usize] != 0
    }

    fn detect_tspin(&self, p: Piece) -> TSpinKind {
        if p.kind != PieceType::T || !self.last_action_rotation {
            return TSpinKind::None;
        }
        let cx = p.x + 1;
        let cy = p.y + 1;
        let corners = [
            (cx - 1, cy - 1),
            (cx + 1, cy - 1),
            (cx - 1, cy + 1),
            (cx + 1, cy + 1),
        ];
        let filled = corners
            .iter()
            .filter(|&&(x, y)| self.cell_filled(x, y))
            .count();
        if filled < 3 {
            return TSpinKind::None;
        }
        // The two corners in the direction the T's nub points.
        let front = match p.rot % 4 {
            0 => [(cx - 1, cy - 1), (cx + 1, cy - 1)], // nub up
            1 => [(cx + 1, cy - 1), (cx + 1, cy + 1)], // nub right
            2 => [(cx - 1, cy + 1), (cx + 1, cy + 1)], // nub down
            _ => [(cx - 1, cy - 1), (cx - 1, cy + 1)], // nub left
        };
        let front_filled = front
            .iter()
            .filter(|&&(x, y)| self.cell_filled(x, y))
            .count();
        if front_filled == 2 {
            TSpinKind::Full
        } else if front_filled == 1 && self.last_kick_index == 4 {
            // Guideline rule: a T-spin performed with the 5th ("face") kick
            // counts as a Full T-spin even with only one front corner filled.
            TSpinKind::Full
        } else {
            TSpinKind::Mini
        }
    }

    /// Base (pre-level) score for a clear.
    fn line_score(count: u32, tspin: TSpinKind) -> u64 {
        match tspin {
            TSpinKind::Full => match count {
                0 => 400,
                1 => 800,
                2 => 1200,
                _ => 1600,
            },
            TSpinKind::Mini => match count {
                0 => 100,
                1 => 200,
                2 => 400,
                _ => 400,
            },
            TSpinKind::None => match count {
                0 => 0,
                1 => 100,
                2 => 300,
                3 => 500,
                _ => 800,
            },
        }
    }

    fn lock_piece(&mut self) {
        let p = match self.current {
            Some(p) => p,
            None => return,
        };
        // Merge into the board.
        for &(cx, cy) in p.kind.cells(p.rot).iter() {
            let bx = p.x + cx;
            let by = p.y + cy;
            if by >= 0 && (by as usize) < BOARD_H && bx >= 0 && (bx as usize) < BOARD_W as usize {
                self.board[(by as usize) * (BOARD_W as usize) + bx as usize] =
                    (p.kind.color_index() + 1) as u8;
            }
        }
        self.pieces_placed += 1;
        self.current = None;
        self.events.push(GameEvent::Lock { piece: p });

        // Lock out: the piece came to rest entirely above the visible field.
        // This is an immediate loss condition, so it is checked before line
        // scanning: rows completed entirely inside the vanish zone do not
        // rescue the game.
        let all_hidden = p
            .kind
            .cells(p.rot)
            .iter()
            .all(|&(_, cy)| (p.y + cy) < HIDDEN_ROWS as i32);
        if all_hidden {
            self.state = GameState::GameOver;
            self.events.push(GameEvent::GameOver);
            return;
        }

        let tspin = self.detect_tspin(p);
        let mut full_rows = Vec::new();
        for row in 0..BOARD_H {
            if self.row_full(row) {
                full_rows.push(row);
            }
        }

        if full_rows.is_empty() {
            // No clear: T-spin without a line still scores; combo resets.
            if tspin != TSpinKind::None {
                let points = Self::line_score(0, tspin) * self.level as u64;
                self.score += points;
                self.events.push(GameEvent::TSpinNoClear {
                    kind: tspin,
                    points,
                });
            }
            self.combo = -1;
            self.spawn_next();
            return;
        }

        // --- Line clear ---
        let count = full_rows.len() as u32;
        let base = Self::line_score(count, tspin);
        let difficult = count == 4 || tspin != TSpinKind::None;
        let mut b2b = false;
        let mut points = base * self.level as u64;
        if difficult && self.b2b_active {
            points += points / 2; // back-to-back bonus (x1.5)
            b2b = true;
        }
        self.b2b_active = difficult;

        self.combo += 1;
        if self.combo > 0 {
            points += 50 * self.combo as u64 * self.level as u64;
            self.events.push(GameEvent::Combo(self.combo as u32));
        }

        let perfect = (0..BOARD_H).all(|row| full_rows.contains(&row) || self.row_empty(row));
        if perfect {
            let bonus = match count {
                1 => 800,
                2 => 1200,
                3 => 1800,
                _ => 2000,
            };
            points += bonus * self.level as u64;
        }

        self.score += points;

        self.lines += count;
        let new_level = self.lines / 10 + 1;
        if new_level > self.level {
            self.level = new_level;
            self.events.push(GameEvent::LevelUp(new_level));
        }

        self.events.push(GameEvent::LineClear {
            count,
            tspin,
            b2b,
            perfect,
            points,
        });

        self.state = GameState::Clearing;
        self.clearing_rows = full_rows;
        self.clear_timer = 0.0;
    }

    fn finish_clear(&mut self) {
        remove_rows(&mut self.board, &self.clearing_rows);
        self.clearing_rows.clear();
        self.spawn_next();
        if self.state == GameState::Clearing {
            self.state = GameState::Playing;
        }
    }

    // -- main tick ----------------------------------------------------------

    pub fn tick(&mut self, dt: f32, soft_drop: bool) {
        self.elapsed += dt;
        match self.state {
            GameState::Playing => {
                if self.current.is_none() {
                    return;
                }
                self.grounded = self.is_grounded();
                if self.grounded {
                    self.lock_timer += dt;
                    if self.lock_timer >= LOCK_DELAY {
                        self.lock_piece();
                    }
                } else {
                    // The airborne zeroing is effectively a free lock-timer
                    // reset; only grant it while the reset budget remains, so
                    // ledge-hopping cannot stall a piece indefinitely once
                    // MAX_LOCK_RESETS is spent.
                    if self.lock_reset_count < MAX_LOCK_RESETS {
                        self.lock_timer = 0.0;
                    }
                    let interval = gravity_interval(self.level);
                    let eff = if soft_drop {
                        interval / SOFT_DROP_FACTOR
                    } else {
                        interval
                    };
                    self.gravity_timer += dt;
                    let mut steps = 0;
                    while self.gravity_timer >= eff && steps < 40 {
                        self.gravity_timer -= eff;
                        steps += 1;
                        if !self.gravity_step() {
                            // Blocked: drop the residual timer so it cannot
                            // teleport the piece down after a later move.
                            self.gravity_timer = 0.0;
                            break;
                        }
                        if soft_drop {
                            self.score += 1;
                        }
                    }
                    if steps >= 40 {
                        self.gravity_timer = 0.0;
                    }
                }
            }
            GameState::Clearing => {
                self.clear_timer += dt;
                if self.clear_timer >= CLEAR_DURATION {
                    self.finish_clear();
                }
            }
            GameState::Paused | GameState::GameOver => {}
        }
    }

    /// Pause is allowed during the clear animation too; the timer and marked
    /// rows freeze exactly where they are and resume on unpausing.
    pub fn pause(&mut self) {
        match self.state {
            GameState::Playing | GameState::Clearing => {
                self.paused_from = Some(self.state);
                self.state = GameState::Paused;
            }
            _ => {}
        }
    }

    pub fn resume(&mut self) {
        if self.state == GameState::Paused {
            self.state = self.paused_from.take().unwrap_or(GameState::Playing);
        }
    }

    /// The piece's landing position (for the ghost preview).
    pub fn ghost(&self) -> Option<Piece> {
        let p = self.current?;
        let mut gp = p;
        while !self.collides(Piece { y: gp.y + 1, ..gp }) {
            gp = Piece { y: gp.y + 1, ..gp };
        }
        Some(gp)
    }
}

/// Guideline gravity: seconds per row. `(0.8 - (level-1)*0.007)^(level-1)`.
pub fn gravity_interval(level: u32) -> f32 {
    let l = level as f32;
    let base = 0.8 - (l - 1.0) * 0.007;
    if base <= 0.001 {
        0.005
    } else {
        base.powf(l - 1.0).max(0.005)
    }
}

/// Remove the given rows from the board, shifting everything above them down.
fn remove_rows(board: &mut Vec<u8>, rows: &[usize]) {
    let w = BOARD_W as usize;
    let mut kept: Vec<u8> = Vec::with_capacity(board.len());
    for row in 0..BOARD_H {
        if !rows.contains(&row) {
            kept.extend_from_slice(&board[row * w..(row + 1) * w]);
        }
    }
    let removed = rows.len();
    let mut out = vec![0u8; removed * w];
    out.extend_from_slice(&kept);
    *board = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_game() -> Game {
        Game::new(1234)
    }

    #[test]
    fn new_game_spawns_a_piece() {
        let g = empty_game();
        assert!(g.current.is_some());
        // The queue keeps one extra beyond the preview window, so after the
        // spawn pop exactly PREVIEW_COUNT pieces remain for the renderer.
        assert_eq!(g.queue.len(), PREVIEW_COUNT);
    }

    #[test]
    fn seven_bag_deals_all_seven_before_repeating() {
        let mut g = empty_game();
        // Game::new already spawned the first piece of the first bag; collect
        // it first, then drain 13 more from the queue to cover two full bags.
        let mut seen = Vec::new();
        seen.push(g.current.unwrap().kind);
        for _ in 0..13 {
            g.ensure_queue();
            seen.push(g.queue.remove(0));
        }
        // First 7 should be a permutation of all pieces.
        let mut first7 = seen[..7].to_vec();
        first7.sort_by_key(|p| p.color_index());
        let mut expected = ALL_PIECES.to_vec();
        expected.sort_by_key(|p| p.color_index());
        assert_eq!(first7, expected);
        let mut second7 = seen[7..].to_vec();
        second7.sort_by_key(|p| p.color_index());
        assert_eq!(second7, expected);
    }

    #[test]
    fn line_clear_scores_single_double_triple_tetris() {
        // End-to-end: fill the bottom `count` rows except column 0, then drop
        // a vertical I into column 0 to complete them. A stray block high up
        // keeps the clear from being a perfect clear. Level 1, first clear of
        // the game: no combo or back-to-back bonus applies.
        for (count, expected) in [(1u32, 100u64), (2, 300), (3, 500), (4, 800)] {
            let mut g = empty_game();
            g.level = 1;
            put(&mut g, 5, 10);
            for r in (BOARD_H - count as usize)..BOARD_H {
                for c in 1..BOARD_W {
                    put(&mut g, c, r as i32);
                }
            }
            g.current = Some(Piece {
                kind: PieceType::I,
                rot: 1,
                x: -2,
                y: 18,
            });
            g.hard_drop();
            assert_eq!(g.score, expected, "wrong score for {}-line clear", count);
            match g
                .events
                .iter()
                .find(|e| matches!(e, GameEvent::LineClear { .. }))
            {
                Some(GameEvent::LineClear { count: c, .. }) => assert_eq!(*c, count),
                _ => panic!("expected LineClear event for {} lines", count),
            }
        }
    }

    #[test]
    fn line_score_table() {
        assert_eq!(Game::line_score(1, TSpinKind::None), 100);
        assert_eq!(Game::line_score(2, TSpinKind::None), 300);
        assert_eq!(Game::line_score(3, TSpinKind::None), 500);
        assert_eq!(Game::line_score(4, TSpinKind::None), 800);
        assert_eq!(Game::line_score(1, TSpinKind::Full), 800);
        assert_eq!(Game::line_score(2, TSpinKind::Full), 1200);
        assert_eq!(Game::line_score(3, TSpinKind::Full), 1600);
        assert_eq!(Game::line_score(0, TSpinKind::Full), 400);
        assert_eq!(Game::line_score(0, TSpinKind::Mini), 100);
    }

    #[test]
    fn gravity_decreases_with_level() {
        let l1 = gravity_interval(1);
        let l5 = gravity_interval(5);
        let l10 = gravity_interval(10);
        assert!(l1 > l5);
        assert!(l5 > l10);
        assert!(l10 > 0.0);
    }

    #[test]
    fn remove_rows_shifts_stack_down() {
        let mut board = vec![0u8; (BOARD_W as usize) * BOARD_H];
        let bottom = (BOARD_H - 1) * BOARD_W as usize;
        // Marker in the bottom row (which will be cleared) and a second
        // marker one row up (which must shift down into the cleared row).
        board[bottom] = 7;
        board[bottom - BOARD_W as usize] = 9;
        for c in 0..BOARD_W as usize {
            board[bottom + c] = 1;
        }
        remove_rows(&mut board, &[BOARD_H - 1]);
        // Everything shifted down by one: marker 9 now sits in the bottom
        // row, and the vacated top row is empty.
        assert_eq!(board[bottom], 9);
        assert!(board[..BOARD_W as usize].iter().all(|&c| c == 0));
    }

    #[test]
    fn hard_drop_adds_score_and_locks() {
        let mut g = empty_game();
        let before = g.score;
        let start = g.current.unwrap();
        let dist = g.ghost().unwrap().y - start.y;
        g.hard_drop();
        // Score increases by exactly 2 * drop distance.
        assert_eq!(g.score, before + 2 * dist as u64);
        // After a hard drop the piece is locked; current is a new piece or the
        // game is over. Either way a piece should exist (fresh spawn).
        assert!(g.current.is_some() || g.state == GameState::GameOver);
        assert!(dist > 0);
    }

    #[test]
    fn collision_with_walls() {
        let g = empty_game();
        // A piece far to the left collides.
        let p = Piece {
            kind: PieceType::O,
            rot: 0,
            x: -1,
            y: 5,
        };
        assert!(g.collides(p));
        let p2 = Piece {
            kind: PieceType::O,
            rot: 0,
            x: BOARD_W,
            y: 5,
        };
        assert!(g.collides(p2));
    }

    #[test]
    fn piece_cannot_move_through_floor() {
        let mut g = empty_game();
        // Drop the piece to the floor manually.
        while g.try_move(0, 1) {}
        // Now moving down should fail.
        assert!(!g.try_move(0, 1));
    }

    #[test]
    fn hold_swaps_and_is_once_per_piece() {
        let mut g = empty_game();
        let first = g.current.unwrap().kind;
        g.hold_piece();
        assert_eq!(g.hold, Some(first));
        assert!(g.hold_used);
        // Second hold attempt does nothing.
        let second = g.current.unwrap().kind;
        g.hold_piece();
        assert_eq!(g.current.unwrap().kind, second);
    }

    #[test]
    fn game_over_when_stack_reaches_top() {
        let mut g = empty_game();
        // Fill the board almost to the top.
        for row in 0..BOARD_H {
            for c in 0..BOARD_W as usize {
                g.board[row * BOARD_W as usize + c] = 1;
            }
        }
        // Clearing all those rows would be a huge clear; instead just verify
        // that spawning into a full board triggers game over.
        g.spawn_next();
        assert_eq!(g.state, GameState::GameOver);
    }

    // -- regression tests from the code review -------------------------------

    /// Place a marker block at (x, y) on the test board.
    fn put(g: &mut Game, x: i32, y: i32) {
        g.board[(y as usize) * (BOARD_W as usize) + x as usize] = 1;
    }

    #[test]
    fn tspin_double_scores_full_tspin() {
        // Classic TSD slot:
        //   row 19: blocks at (3,19) and (5,19)
        //   row 20: filled except columns 3-5
        //   row 21: filled except column 4
        // A T rotated into the slot (rot1 -> rot2 via kick (0,0)) completes
        // rows 20+21 as a Full T-spin double: 1200 points at level 1.
        let mut g = empty_game();
        g.level = 1;
        put(&mut g, 3, 19);
        put(&mut g, 5, 19);
        for c in [0, 1, 2, 6, 7, 8, 9] {
            put(&mut g, c, 20);
        }
        for c in [0, 1, 2, 3, 5, 6, 7, 8, 9] {
            put(&mut g, c, 21);
        }
        g.current = Some(Piece {
            kind: PieceType::T,
            rot: 1,
            x: 3,
            y: 19,
        });
        assert!(g.rotate_cw());
        g.lock_piece();
        assert_eq!(g.score, 1200);
        assert_eq!(g.clearing_rows, vec![20, 21]);
        assert_eq!(g.state, GameState::Clearing);
        // Not a perfect clear: row 19 still holds blocks.
        match g.events.last() {
            Some(GameEvent::LineClear {
                count,
                tspin,
                perfect,
                points,
                ..
            }) => {
                assert_eq!(*count, 2);
                assert_eq!(*tspin, TSpinKind::Full);
                assert!(!perfect);
                assert_eq!(*points, 1200);
            }
            _ => panic!("expected LineClear event"),
        }
    }

    #[test]
    fn gravity_after_rotation_does_not_credit_tspin() {
        // Reviewer MAJOR #1: rotating in mid-air and letting gravity carry the
        // piece into a T-slot must NOT award T-spin points.
        //
        // Board: stub at (4,17), blocks at (4,19) and (6,19), block at (5,20).
        // A T in rot1 resting at (4,17) would show three filled corners (a
        // Mini T-spin) — but it got there by gravity, not by rotating.
        let mut g = empty_game();
        put(&mut g, 4, 17);
        put(&mut g, 4, 19);
        put(&mut g, 6, 19);
        put(&mut g, 5, 20);
        g.current = Some(Piece {
            kind: PieceType::T,
            rot: 0,
            x: 4,
            y: 10,
        });
        assert!(g.rotate_cw()); // rot0 -> rot1 in mid-air via kick (0,0)
        assert!(g.last_action_rotation);
        // Fall 7 rows to the resting spot at y=17; the 8th step collides.
        for _ in 0..7 {
            assert!(g.gravity_step());
            assert!(!g.last_action_rotation);
        }
        assert!(!g.gravity_step());
        assert_eq!(g.current.unwrap().y, 17);
        g.lock_piece();
        // No lines and no T-spin: score stays 0 (would be 100 with the exploit).
        assert_eq!(g.score, 0);
        assert!(!g
            .events
            .iter()
            .any(|e| matches!(e, GameEvent::TSpinNoClear { .. })));
    }

    #[test]
    fn hard_drop_after_rotation_credits_tspin() {
        // Round-2 code review #3: the standard TSD execution is rotate + hard
        // drop, so hard_drop must NOT clear last_action_rotation. Same board
        // as the gravity test: a T grounded on a stub rotates (the kick
        // lifts it off the ground) and hard-drops into the pocket, resting
        // with three filled corners (a Mini T-spin, no line clear): 2*2
        // hard-drop points + 100 Mini = 104 at level 1.
        let mut g = empty_game();
        g.level = 1;
        put(&mut g, 4, 17);
        put(&mut g, 4, 19);
        put(&mut g, 6, 19);
        put(&mut g, 5, 20);
        g.current = Some(Piece {
            kind: PieceType::T,
            rot: 0,
            x: 4,
            y: 15,
        });
        assert!(g.rotate_cw()); // rot0 -> rot1 via kick (0,0), lifting off the grounded rest
        assert!(g.last_action_rotation);
        g.hard_drop(); // falls 2 rows into the pocket and locks

        // The T's cells (rot1 at (4,17)) are merged into the board; T is
        // color index 2, so board value 3.
        assert_eq!(g.board_cell(5, 17), 3);
        assert_eq!(g.board_cell(5, 19), 3);
        assert_eq!(g.score, 104);
        match g.events.last() {
            Some(GameEvent::TSpinNoClear { kind, points }) => {
                assert_eq!(*kind, TSpinKind::Mini);
                assert_eq!(*points, 100);
            }
            _ => panic!("expected TSpinNoClear event"),
        }
    }

    #[test]
    fn face_kick_upgrades_mini_to_full() {
        // Guideline rule: a T-spin performed with the 5th ("face") kick
        // counts as Full even with only one front corner filled.
        //
        // Board: blocks at (4,17), (3,19), (3,21), (5,19). A T at rot0 (4,17)
        // rotating CW: kicks 0-3 all collide, kick 4 (-1,+2 screen) lands it
        // at rot1 (3,19) with three total corners and one front corner.
        let mut g = empty_game();
        g.level = 1;
        put(&mut g, 4, 17);
        put(&mut g, 3, 19);
        put(&mut g, 3, 21);
        put(&mut g, 5, 19);
        g.current = Some(Piece {
            kind: PieceType::T,
            rot: 0,
            x: 4,
            y: 17,
        });
        assert!(g.rotate_cw());
        assert_eq!(g.last_kick_index, 4);
        assert_eq!(g.current.unwrap().x, 3);
        assert_eq!(g.current.unwrap().y, 19);
        g.lock_piece();
        // Full T-spin with no clear: 400 at level 1 (a Mini would be 100).
        assert_eq!(g.score, 400);
        match g.events.last() {
            Some(GameEvent::TSpinNoClear { kind, points }) => {
                assert_eq!(*kind, TSpinKind::Full);
                assert_eq!(*points, 400);
            }
            _ => panic!("expected TSpinNoClear event"),
        }
    }

    #[test]
    fn pause_during_clearing_freezes_and_resumes() {
        // Round-2 code review: pause is allowed mid-clear; the clear timer
        // must freeze exactly where it is and resume to the Clearing state.
        let mut g = empty_game();
        g.level = 1;
        put(&mut g, 5, 10); // stray block: no perfect-clear bonus
        for c in 1..BOARD_W {
            put(&mut g, c, 21);
        }
        g.current = Some(Piece {
            kind: PieceType::I,
            rot: 1,
            x: -2,
            y: 18,
        });
        g.hard_drop();
        assert_eq!(g.state, GameState::Clearing);
        assert_eq!(g.clearing_rows, vec![21]);

        g.tick(0.1, false); // clear_timer = 0.1
        g.pause();
        assert_eq!(g.state, GameState::Paused);
        g.tick(0.5, false); // must NOT advance the clear timer
        assert_eq!(g.clear_timer, 0.1);
        assert_eq!(g.clearing_rows, vec![21]);

        g.resume();
        assert_eq!(g.state, GameState::Clearing);
        g.tick(CLEAR_DURATION, false); // 0.1 + 0.3 >= CLEAR_DURATION -> finish
        assert_eq!(g.state, GameState::Playing);
        assert!(g.clearing_rows.is_empty());
        // Row 21 was removed: the stray block shifted down one row.
        assert_eq!(g.board_cell(5, 11), 1);
        assert_eq!(g.board_cell(5, 10), 0);
    }

    #[test]
    fn ledge_hop_consumes_resets_and_cannot_stall() {
        // Round-2 code review #1: moving or rotating a piece off a ledge must
        // consume lock-reset budget, and once the budget is spent the airborne
        // zeroing in tick() must not grant a free timer reset.
        //
        // Setup: a single block at (4,21); an O piece resting on it at (3,19).
        // Moving right twice steps the piece off the ledge into mid-air.

        // Part A — with budget left, each grounded-endpoint move consumes one.
        let mut g = empty_game();
        put(&mut g, 4, 21);
        g.current = Some(Piece {
            kind: PieceType::O,
            rot: 0,
            x: 3,
            y: 19,
        });
        assert!(g.is_grounded());
        assert!(g.try_move(1, 0)); // still grounded -> consumes 1
        assert_eq!(g.lock_reset_count, 1);
        g.lock_timer = 0.4;
        assert!(g.try_move(1, 0)); // steps off the ledge -> consumes 1, resets timer
        assert_eq!(g.lock_reset_count, 2);
        assert_eq!(g.lock_timer, 0.0);
        assert!(!g.is_grounded());
        g.tick(0.01, false); // airborne, budget left -> timer stays zeroed
        assert_eq!(g.lock_timer, 0.0);

        // Mid-air wiggles stay free.
        let mut g = empty_game();
        g.current = Some(Piece {
            kind: PieceType::O,
            rot: 0,
            x: 3,
            y: 10,
        });
        assert!(!g.is_grounded());
        assert!(g.try_move(1, 0));
        assert!(g.try_move(-1, 0));
        assert_eq!(g.lock_reset_count, 0);

        // Part B — budget spent: stepping off a ledge no longer resets, and
        // the airborne zeroing is withheld, so the piece cannot stall.
        let mut g = empty_game();
        put(&mut g, 4, 21);
        g.current = Some(Piece {
            kind: PieceType::O,
            rot: 0,
            x: 3,
            y: 19,
        });
        g.lock_reset_count = MAX_LOCK_RESETS;
        g.lock_timer = 0.3;
        assert!(g.try_move(1, 0)); // grounded, budget spent -> no reset
        assert_eq!(g.lock_timer, 0.3);
        assert!(g.try_move(1, 0)); // off the ledge -> no reset, no free zeroing
        assert!(!g.is_grounded());
        g.tick(0.01, false);
        assert_eq!(g.lock_timer, 0.3); // timer survives the airborne phase
    }

    #[test]
    fn tspin_without_clear_scores_and_emits_event() {
        // Four corner blocks around an open middle: a T rotated into place
        // scores a Full T-spin with no line clear (400 at level 1) and emits
        // TSpinNoClear; the combo counter resets.
        let mut g = empty_game();
        g.level = 1;
        g.combo = 3;
        put(&mut g, 3, 19);
        put(&mut g, 5, 19);
        put(&mut g, 3, 21);
        put(&mut g, 5, 21);
        g.current = Some(Piece {
            kind: PieceType::T,
            rot: 1,
            x: 3,
            y: 19,
        });
        assert!(g.rotate_cw()); // 1 -> 2 via kick (0,0)
        g.lock_piece();
        assert_eq!(g.score, 400);
        assert_eq!(g.combo, -1);
        assert!(matches!(
            g.events.last(),
            Some(GameEvent::TSpinNoClear {
                kind: TSpinKind::Full,
                points: 400
            })
        ));
    }

    #[test]
    fn srs_kick_y_is_flipped_for_screen_space() {
        // I lying on the floor at the left wall: rotating clockwise must fall
        // through the first four kicks and succeed with the 5th (+1,+2 in SRS
        // coords = right 1, DOWN 2 on screen), ending at (1, 18).
        let mut g = empty_game();
        g.current = Some(Piece {
            kind: PieceType::I,
            rot: 0,
            x: 0,
            y: 20,
        });
        assert!(g.rotate_cw());
        let p = g.current.unwrap();
        assert_eq!(p.rot, 1);
        assert_eq!(p.x, 1);
        assert_eq!(p.y, 18);
        assert_eq!(g.last_kick_index, 4);
    }

    #[test]
    fn blocked_gravity_step_clears_residual_timer() {
        // A piece blocked by the stack must not keep a large residual gravity
        // timer that would teleport it down after a horizontal move.
        let mut g = empty_game();
        for c in 0..5 {
            put(&mut g, c, 21);
        }
        g.current = Some(Piece {
            kind: PieceType::O,
            rot: 0,
            x: 0,
            y: 5,
        });
        g.gravity_timer = 20.0;
        g.tick(0.0, false);
        // Falls 14 rows onto the row-21 stack; the timer is fully consumed.
        assert_eq!(g.current.unwrap().y, 19);
        assert_eq!(g.gravity_timer, 0.0);
        // Slide right over the empty columns; a leaked timer would drop it.
        for _ in 0..5 {
            assert!(g.try_move(1, 0));
        }
        assert_eq!(g.current.unwrap().x, 5);
        g.tick(0.001, false);
        assert_eq!(g.current.unwrap().y, 19);
    }

    #[test]
    fn lock_resets_are_capped() {
        let mut g = empty_game();
        g.current = Some(Piece {
            kind: PieceType::O,
            rot: 0,
            x: 4,
            y: 1,
        });
        while g.try_move(0, 1) {}
        assert_eq!(g.current.unwrap().y, 20);
        // Alternate horizontal moves; each grounded move may reset the lock
        // timer, but at most MAX_LOCK_RESETS times.
        for i in 0..20 {
            let dx = if i % 2 == 0 { -1 } else { 1 };
            assert!(g.try_move(dx, 0));
        }
        assert_eq!(g.lock_reset_count, MAX_LOCK_RESETS);
        // Past the cap, moves no longer reset the lock timer.
        g.lock_timer = 0.25;
        assert!(g.try_move(-1, 0));
        assert_eq!(g.lock_timer, 0.25);
    }

    #[test]
    fn soft_drop_scores_one_per_row() {
        let mut g = empty_game();
        g.current = Some(Piece {
            kind: PieceType::O,
            rot: 0,
            x: 4,
            y: 5,
        });
        // Level 1 gravity is 1.0 s/row, so soft drop (÷20) moves one row per
        // 0.05 s. Give the timer more than the 15 rows the piece needs to
        // reach the floor; the loop stops when the piece is blocked, so the
        // result is exact regardless of float accumulation.
        g.gravity_timer = 1.0;
        g.tick(0.0, true);
        assert_eq!(g.score, 15);
        assert_eq!(g.current.unwrap().y, 20);
    }

    #[test]
    fn hold_swaps_back_on_second_hold() {
        let mut g = empty_game();
        let first = g.current.unwrap().kind;
        g.hold_piece();
        let second = g.current.unwrap().kind;
        assert_eq!(g.hold, Some(first));
        // A fresh piece clears hold_used in spawn(); simulate that state so
        // the swap branch runs.
        g.hold_used = false;
        g.hold_piece();
        assert_eq!(g.hold, Some(second));
        assert_eq!(g.current.unwrap().kind, first);
    }

    #[test]
    fn hold_block_out_ends_game() {
        // A full row 2 blocks the held T's spawn. Swapping it in must be a
        // block-out, not a silently discarded piece.
        let mut g = empty_game();
        for c in 0..BOARD_W {
            put(&mut g, c, 2);
        }
        g.current = Some(Piece {
            kind: PieceType::O,
            rot: 0,
            x: 4,
            y: 10,
        });
        g.hold = Some(PieceType::T);
        g.hold_piece();
        assert_eq!(g.state, GameState::GameOver);
        assert!(g.events.iter().any(|e| matches!(e, GameEvent::GameOver)));
    }

    #[test]
    fn perfect_clear_tetris_scores_base_plus_bonus() {
        // Four rows filled except column 0; a vertical I into column 0 clears
        // all four and leaves an empty board: 800 base + 2000 perfect-clear
        // bonus at level 1.
        let mut g = empty_game();
        g.level = 1;
        for r in 18..22 {
            for c in 1..BOARD_W {
                put(&mut g, c, r);
            }
        }
        g.current = Some(Piece {
            kind: PieceType::I,
            rot: 1,
            x: -2,
            y: 18,
        });
        g.hard_drop();
        assert_eq!(g.score, 2800);
        match g.events.last() {
            Some(GameEvent::LineClear {
                count,
                perfect,
                points,
                ..
            }) => {
                assert_eq!(*count, 4);
                assert!(*perfect);
                assert_eq!(*points, 2800);
            }
            e => panic!("expected perfect LineClear, got {:?}", e),
        }
    }

    #[test]
    fn level_multiplier_applies_to_clears() {
        // A single at level 2 is 100 * 2. The I's other three cells leave the
        // upper rows non-empty, so this is not a perfect clear.
        let mut g = empty_game();
        g.level = 2;
        for c in 1..BOARD_W {
            put(&mut g, c, BOARD_H as i32 - 1);
        }
        g.current = Some(Piece {
            kind: PieceType::I,
            rot: 1,
            x: -2,
            y: 18,
        });
        g.hard_drop();
        assert_eq!(g.score, 200);
        match g.events.last() {
            Some(GameEvent::LineClear { count, points, .. }) => {
                assert_eq!(*count, 1);
                assert_eq!(*points, 200);
            }
            e => panic!("expected single LineClear, got {:?}", e),
        }
    }

    #[test]
    fn lock_out_ends_game() {
        // The O lies entirely in the two hidden rows above the visible field.
        // Guideline lock-out is an immediate loss, even though row 2 is full
        // (i.e. the piece is not blocking a spawn path by accident).
        let mut g = empty_game();
        for c in 0..BOARD_W {
            put(&mut g, c, 2);
        }
        g.current = Some(Piece {
            kind: PieceType::O,
            rot: 0,
            x: 4,
            y: -1,
        });
        g.lock_piece();
        assert_eq!(g.state, GameState::GameOver);
        assert!(matches!(g.events.last(), Some(GameEvent::GameOver)));
    }

    #[test]
    fn back_to_back_breaks_on_normal_clear() {
        // Establish B2B with a Tetris, then clear a normal single. The single
        // must score its base value only and clear the B2B flag.
        let mut g = empty_game();
        g.level = 1;
        // A stray block high up keeps both clears from being perfect clears,
        // so the score assertions isolate the B2B rule.
        put(&mut g, 5, 10);
        for r in 18..22 {
            for c in 1..BOARD_W {
                put(&mut g, c, r);
            }
        }
        g.current = Some(Piece {
            kind: PieceType::I,
            rot: 1,
            x: -2,
            y: 18,
        });
        g.hard_drop();
        assert_eq!(g.score, 800);
        assert!(g.b2b_active);
        g.finish_clear();
        // Isolate the B2B behavior from the consecutive-clear combo bonus.
        g.combo = -1;

        for c in 1..BOARD_W {
            put(&mut g, c, BOARD_H as i32 - 1);
        }
        g.current = Some(Piece {
            kind: PieceType::I,
            rot: 1,
            x: -2,
            y: 18,
        });
        g.hard_drop();
        assert_eq!(g.score, 900);
        assert!(!g.b2b_active);
        match g.events.last() {
            Some(GameEvent::LineClear {
                count, b2b, points, ..
            }) => {
                assert_eq!(*count, 1);
                assert!(!*b2b);
                assert_eq!(*points, 100);
            }
            e => panic!("expected single LineClear, got {:?}", e),
        }
    }

    #[test]
    fn random_play_keeps_state_consistent() {
        // Deterministic xorshift-driven play. This is not a correctness oracle
        // for scoring; it checks the invariants every action must preserve so
        // board corruption, out-of-bounds pieces, or queue drift are caught.
        let mut s: u64 = 0xDEAD_BEEF_CAFE_F00D;
        let mut next = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        let mut g = Game::new(1);
        for step in 0..200_000u32 {
            if g.state == GameState::GameOver {
                g = Game::new(next());
                continue;
            }
            match next() % 11 {
                0 => {
                    g.move_left();
                }
                1 => {
                    g.move_right();
                }
                2 => {
                    g.rotate_cw();
                }
                3 => {
                    g.rotate_ccw();
                }
                4 => {
                    g.hard_drop();
                }
                5 => {
                    g.hold_piece();
                }
                6 => {
                    g.pause();
                    g.resume();
                }
                7 => {
                    g.tick(0.016, true);
                }
                8 => {
                    g.tick(0.05, false);
                }
                9 => {
                    g.tick(0.3, false);
                }
                _ => {
                    g.hold_piece();
                    g.rotate_cw();
                    g.try_move(0, 1);
                }
            }

            assert_eq!(g.board.len(), (BOARD_W as usize) * BOARD_H);
            for (i, &v) in g.board.iter().enumerate() {
                assert!(v <= 7, "bad cell {} at index {} step {}", v, i, step);
            }
            if let Some(p) = g.current {
                for &(cx, cy) in p.kind.cells(p.rot).iter() {
                    let x = p.x + cx;
                    let y = p.y + cy;
                    assert!(
                        (0..BOARD_W).contains(&x),
                        "x out of bounds at step {}",
                        step
                    );
                    assert!(y < BOARD_H as i32, "y out of bounds at step {}", step);
                }
                if g.state == GameState::Playing {
                    assert!(!g.collides(p), "live piece collides at step {}", step);
                }
            }
            if g.state == GameState::Playing {
                assert!(
                    g.current.is_some(),
                    "playing without a piece at step {}",
                    step
                );
            }
            if !g.clearing_rows.is_empty() {
                assert!(
                    matches!(g.state, GameState::Clearing | GameState::Paused),
                    "rows marked without a clear at step {}",
                    step
                );
            }
            assert_eq!(g.queue.len(), PREVIEW_COUNT, "queue drift at step {}", step);

            // Keep the event buffer from growing across the whole run.
            g.events.clear();
        }
    }

    #[test]
    fn back_to_back_and_combo_stacking() {
        let mut g = empty_game();
        g.level = 1;
        // A stray block high up defeats any perfect-clear bonus.
        put(&mut g, 5, 10);
        // Fill rows 18-21 except column 0; a vertical I dropped into column 0
        // completes all four rows (Tetris, 800 base).
        for round in 0..2 {
            for r in 18..22 {
                for c in 1..10 {
                    put(&mut g, c, r);
                }
            }
            g.current = Some(Piece {
                kind: PieceType::I,
                rot: 1,
                x: -2,
                y: 18,
            });
            g.hard_drop();
            // Take the events this drop produced *before* finish_clear() runs;
            // clearing the vector in place would erase the very events the
            // second round asserts on.
            let events = std::mem::take(&mut g.events);
            g.finish_clear();
            if round == 0 {
                assert_eq!(g.score, 800);
            } else {
                // Second Tetris: 800 base + 400 b2b + 50 combo = 1250.
                assert_eq!(g.score, 2050);
                match events
                    .iter()
                    .find(|e| matches!(e, GameEvent::LineClear { .. }))
                {
                    Some(GameEvent::LineClear { b2b, .. }) => assert!(b2b),
                    _ => panic!("expected LineClear event"),
                }
                assert!(events.iter().any(|e| matches!(e, GameEvent::Combo(1))));
            }
        }
    }
}

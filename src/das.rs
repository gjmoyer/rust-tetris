// das.rs — Delayed Auto Shift state machine.
//
// Input polling and game actions live in main.rs; this module owns only the
// timing and direction logic, which makes the tricky cases (last-press-wins,
// releasing the armed key, ARR bursts) unit-testable without a window.

/// Delayed Auto Shift: hold time before horizontal auto-repeat starts.
pub const DAS: f32 = 0.150;
/// Auto Repeat Rate: spacing between repeated horizontal steps.
pub const ARR: f32 = 0.033;
/// Hard cap on repeats per frame so a long frame cannot produce a huge burst.
const MAX_ARR_STEPS_PER_FRAME: u32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DasInput {
    pub left_down: bool,
    pub right_down: bool,
    pub left_pressed: bool,
    pub right_pressed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DasOutput {
    /// A fresh press, or a switch to the still-held opposite key, that should
    /// move once immediately. During a line clear, buffer this as a pending
    /// move instead of acting on the departed piece.
    pub immediate_dir: i32,
    /// Auto-repeat steps due this frame. These are suppressed during a clear.
    pub repeats: u32,
    /// Direction the repeats apply to (0 when nothing is armed).
    pub repeat_dir: i32,
}

pub struct DasState {
    direction: i32, // -1 left, +1 right, 0 none
    timer: f32,
    repeating: bool,
    arr_accum: f32,
}

impl DasState {
    pub fn new() -> Self {
        DasState {
            direction: 0,
            timer: 0.0,
            repeating: false,
            arr_accum: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.direction = 0;
        self.timer = 0.0;
        self.repeating = false;
        self.arr_accum = 0.0;
    }

    #[cfg(test)]
    pub fn direction(&self) -> i32 {
        self.direction
    }

    fn arm(&mut self, dir: i32) {
        self.direction = dir;
        self.timer = 0.0;
        self.repeating = false;
        self.arr_accum = 0.0;
    }

    /// Advance the state machine by `dt` and report what should happen. The
    /// caller applies `immediate_dir` first, then `repeats` steps of
    /// `repeat_dir`.
    pub fn update(&mut self, input: DasInput, dt: f32) -> DasOutput {
        let mut out = DasOutput::default();

        // Last press wins, even while the opposite key is still held.
        if input.left_pressed {
            self.arm(-1);
            out.immediate_dir = -1;
        } else if input.right_pressed {
            self.arm(1);
            out.immediate_dir = 1;
        }

        if self.direction != 0 {
            let held = if self.direction == -1 {
                input.left_down
            } else {
                input.right_down
            };
            if !held {
                // If the opposite key is still held, re-arm for it immediately
                // instead of going dead until a fresh press.
                let other = if self.direction == -1 {
                    input.right_down
                } else {
                    input.left_down
                };
                if other {
                    let dir = -self.direction;
                    self.arm(dir);
                    out.immediate_dir = dir;
                } else {
                    self.reset();
                    return out;
                }
            }
        } else if input.left_down != input.right_down {
            // Fallback: exactly one direction is held but DAS is not armed
            // (e.g. both keys went down before input was sampled). Arm it so
            // the held direction is not ignored until a physical re-press.
            let dir = if input.left_down { -1 } else { 1 };
            self.arm(dir);
            out.immediate_dir = dir;
        }

        out.repeat_dir = self.direction;
        if self.direction == 0 {
            return out;
        }

        // A press/switch this frame resets the timer, but the real game's
        // dt (clamped to 50 ms) cannot also cross the 150 ms DAS delay. Keep
        // the arithmetic unconditional so the state machine matches the
        // in-game path exactly.
        self.timer += dt;
        if !self.repeating {
            if self.timer >= DAS {
                self.repeating = true;
                self.arr_accum = 0.0;
                out.repeats = 1;
            }
        } else {
            self.arr_accum += dt;
            let mut steps = 0;
            while self.arr_accum >= ARR && steps < MAX_ARR_STEPS_PER_FRAME {
                self.arr_accum -= ARR;
                steps += 1;
            }
            out.repeats = steps;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(left_down: bool, right_down: bool, lp: bool, rp: bool) -> DasInput {
        DasInput {
            left_down,
            right_down,
            left_pressed: lp,
            right_pressed: rp,
        }
    }

    /// One frame with only the left key held and no fresh press.
    fn left_held() -> DasInput {
        input(true, false, false, false)
    }

    #[test]
    fn press_steps_immediately_then_waits_for_das() {
        let mut das = DasState::new();
        let out = das.update(input(true, false, true, false), 0.0);
        assert_eq!(out.immediate_dir, -1);
        assert_eq!(out.repeats, 0);
        assert_eq!(das.direction(), -1);

        let out = das.update(left_held(), 0.149);
        assert_eq!(out.immediate_dir, 0);
        assert_eq!(out.repeats, 0);

        let out = das.update(left_held(), 0.002);
        assert_eq!(out.repeats, 1);
        assert_eq!(out.repeat_dir, -1);
    }

    #[test]
    fn arr_repeats_after_das() {
        let mut das = DasState::new();
        das.update(input(true, false, true, false), 0.0);
        // Push past DAS; this frame produces the first repeat.
        let out = das.update(left_held(), DAS);
        assert_eq!(out.repeats, 1);
        // 2.5 ARR intervals produce two repeats and keep the remainder.
        let out = das.update(left_held(), ARR * 2.5);
        assert_eq!(out.repeats, 2);
        // The 0.5-ARR remainder plus one full interval crosses the threshold.
        let out = das.update(left_held(), ARR);
        assert_eq!(out.repeats, 1);
    }

    #[test]
    fn opposite_press_switches_immediately() {
        let mut das = DasState::new();
        das.update(input(true, false, true, false), 0.0);
        // Right pressed while Left is still held: Right wins now.
        let out = das.update(input(true, true, false, true), 0.016);
        assert_eq!(out.immediate_dir, 1);
        assert_eq!(das.direction(), 1);
        // Right remains held; no fresh press, no extra immediate step.
        let out = das.update(input(true, true, false, false), 0.016);
        assert_eq!(out.immediate_dir, 0);
    }

    #[test]
    fn releasing_armed_key_rearms_held_opposite() {
        let mut das = DasState::new();
        das.update(input(true, true, false, true), 0.0); // right armed
        let out = das.update(input(true, false, false, false), 0.016);
        assert_eq!(out.immediate_dir, -1);
        assert_eq!(das.direction(), -1);
    }

    #[test]
    fn both_keys_held_without_press_does_nothing() {
        let mut das = DasState::new();
        let out = das.update(input(true, true, false, false), 0.2);
        assert_eq!(out, DasOutput::default());
        assert_eq!(das.direction(), 0);
    }

    #[test]
    fn arr_burst_is_capped() {
        let mut das = DasState::new();
        das.update(input(true, false, true, false), 0.0);
        das.update(left_held(), DAS); // enter repeat mode
        let out = das.update(left_held(), 10.0);
        assert_eq!(out.repeats, MAX_ARR_STEPS_PER_FRAME);
    }

    #[test]
    fn reset_clears_everything() {
        let mut das = DasState::new();
        das.update(input(true, false, true, false), 0.2);
        das.reset();
        assert_eq!(das.direction(), 0);
        // With no keys held, the fallback must not immediately re-arm.
        let out = das.update(input(false, false, false, false), 0.0);
        assert_eq!(out, DasOutput::default());
    }
}

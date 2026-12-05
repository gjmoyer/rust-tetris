# rust-tetris

A polished, commercial-grade Tetris game written in Rust, with neon
graphics and fully procedural audio. Built on
[macroquad](https://macroquad.rs).

## Features

**Gameplay (modern Tetris guideline)**

- 7-bag randomizer driven by a deterministic, seedable PRNG
- SRS rotation with full wall-kick tables
- Hold piece, 5-piece next preview, and a ghost piece
- Lock delay with move-reset (reset count is capped to prevent stalling)
- Soft drop, hard drop, and DAS/ARR auto-repeat
- Scoring for singles through tetris, T-spins (mini & full), combos,
  back-to-back bonuses, and perfect clears

**Presentation**

- Neon glow / gem-style block rendering with particle effects
- Screen shake, line-clear animations, and level-up feedback
- All audio is synthesized at build time — 13 sound effects plus a
  ~30-second looping music track, embedded straight into the binary
- A launch-time bus limiter with priority-sorted cue launching, so a
  celebration fanfare is never starved by an impact in the same frame

## Controls

| Action                  | Key(s)                                  |
| ----------------------- | --------------------------------------- |
| Move left / right       | `←` / `→`                               |
| Soft drop               | `↓`                                     |
| Hard drop               | `Space`                                 |
| Rotate clockwise        | `↑` or `X`                              |
| Rotate counter-clockwise| `Z`                                     |
| Hold piece              | `C`, `Left Shift`, or `Right Shift`     |
| Pause                   | `Esc` or `P`                            |
| Mute                    | `M`                                     |
| Start / restart         | `Enter` or `Space` (title) · `R`/`Enter` (game over) |

## Building & running

Requires Rust 1.78 or newer. macOS and Windows need no extra packages;
on Debian/Ubuntu install the audio and display development libraries
first:

```sh
sudo apt-get install -y libasound2-dev libx11-dev libxi-dev \
  libgl1-mesa-dev libxkbcommon-dev
cargo run --release
```

The optimized binary lands at `target/release/rust-tetris`.

## Development

The project has 52 unit tests, including a deterministic randomized
state-consistency test:

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

The generated WAVs are checked into `assets/` so they stay inspectable and
in sync with `build.rs`; the build script only rewrites a file when its
contents actually change.

## How it works

The game is split into a pure simulation and a presentation layer:

- `game.rs` — a deterministic simulation that emits `GameEvent`s. It has no
  rendering or audio dependencies and is fully unit-tested (30 tests).
- `pieces.rs`, `rng.rs` — the piece set and the seedable PRNG.
- `das.rs` — a pure, unit-tested delayed-auto-shift state machine.
- `theme.rs` — the shared neon palette, kept out of the renderer so texture
  generation does not depend on it.
- `main.rs`, `render.rs`, `fx.rs`, `textures.rs` — consume the events and
  draw the neon presentation.
- `title_art.rs` — bakes the animated logo into small per-letter textures so
  the title screen costs a handful of blits instead of thousands of text
  draws.
- `audio.rs` — plays the embedded sounds through the limiter.
- `build.rs` — synthesizes every WAV at compile time and embeds it with
  `include_bytes!`, so there are no runtime asset dependencies.

## License

Released under the MIT License — see [LICENSE](LICENSE).
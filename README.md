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
- A peak limiter with priority-sorted cue launching, so simultaneous
  events never clip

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

Requires a stable Rust toolchain.

```sh
cargo run --release
```

The optimized binary lands at `target/release/rust-tetris`.

## How it works

The game is split into a pure simulation and a presentation layer:

- `game.rs` — a deterministic simulation that emits `GameEvent`s. It has no
  rendering or audio dependencies and is fully unit-tested (35 tests).
- `pieces.rs`, `rng.rs` — the piece set and the seedable PRNG.
- `main.rs`, `render.rs`, `fx.rs`, `textures.rs` — consume the events and
  draw the neon presentation.
- `audio.rs` — plays the embedded sounds through a peak limiter.
- `build.rs` — synthesizes every WAV at compile time and embeds it with
  `include_bytes!`, so there are no runtime asset dependencies.

## License

Released under the MIT License — see [LICENSE](LICENSE).
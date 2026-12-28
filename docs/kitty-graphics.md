# Kitty Graphics Backend

Interactive play and observation require the [Kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/).
The terminal draws text labels, scores and banners. The board and previews use pixels.

## Layers

```text
board layer    RGB   z=0   backdrop + settled minos
motion layer   RGBA  z=1   piece, drop shadow, ghost, lock tint, flash, dim
hold preview   RGBA  z=1   HOLD piece, native size
next preview   RGBA  z=1   five NEXT pieces, native size
```

Gravity advances the piece in whole rows. Each layer has a content hash
and stable image and placement IDs. Only changed layers are retransmitted
during normal play. A full redraw invalidates all layers.

## Geometry

- **The frame hugs the pixel grid.** Twenty square minos of `side` pixels need
  `ceil(20 * side / cell_px_h)` text rows - 19 for an 8x17 cell, not 20 - and the image
  is sent at the terminal's own device resolution (160x323 px into a 20x19 cell
  box, scale factor 1). Minos are exactly 16x16 with no resampling.
- **Bands tile the box.** Each board cell fills its band edge to edge, so no
  backdrop pixel ever shows between cells.
- **One painter for both states.** The rim is drawn only where a region has no
  neighbour of the same colour, so a tetromino reads as one block and a locked
  piece is pixel identical to the same piece while falling.
- **Previews are half a board mino**, derived from the device pixel size so they
  scale with the display (8 px on an 8x17 cell, 16 px on a Retina cell), with a
  blank half slot between pieces.

`GameView::panel_layout` gives the text pass and the sprite layers the same
anchors, bottom-anchored so the combo/B2B rows never move a sprite.

## Wire decisions

| Decision | Why |
|----------|-----|
| `a=T` with pinned `p` id | A retransmission replaces one placement instead of accumulating copies. |
| `f=24` RGB board / `f=32` RGBA motion | The board is opaque; the motion layer must composite over it. |
| `o=z` zlib | 163 KB of flat colour becomes about 3 KB. |
| 4096-byte base64 chunks | Protocol limit, and a multiple of four so no quartet is split. |
| `q=2` on **every** chunk | A continuation without it makes the terminal answer `Gi=...;OK` onto the tty, which tmux prints into the prompt. |
| `C=1` | Placement must not move the cursor; the diff renderer positions it. |
| `z=0` / `z=1` | Board below, motion and previews above. |
| `a=d,d=A,q=2` on exit | Frees the terminal's image storage. |

A full-screen text redraw emits `CSI 2J`, which also clears images, so
`Graphics::invalidate()` forces the next sync to resend.

## Startup detection

On Unix, run `cargo run -- diagnostic` directly in an interactive terminal.
The game sends a [Kitty query](https://sw.kovidgoyal.net/kitty/graphics-protocol/)
for a 1×1 RGB image without displaying it, followed by a primary device attributes
request. Only a matching image ID and `OK` before the device attributes reply
confirm support. The read stops after 500 ms or 1024 bytes at most. Automatic
detection requires terminal output and a controlling tty. Play also needs pixel
metrics. `TUI_TETRIS_CELL_PX_W` and `TUI_TETRIS_CELL_PX_H` override cell size.

For tmux, enable `set -g allow-passthrough on`. The query and rendering use
the same passthrough route, with a separate envelope per command to avoid
overflowing the tmux buffer. `TUI_TETRIS_TMUX_PASSTHROUGH=off` blocks this
route in automatic mode. Terminal names and tmux settings cannot confirm
that replies reach the game.

`TUI_TETRIS_GRAPHICS=kitty` skips the probe for known compatible terminals
that filter replies or lack Unix tty support. `TUI_TETRIS_GRAPHICS=off`
disables graphics and prevents interactive play.

## Cost

| Path | Cost | Frequency |
|------|------|-----------|
| board layer | ~190 us, ~3 KB | lock or clear |
| motion layer | ~44 us, ~0.4 KB | each piece movement |
| nothing changed | 0.22 us | the common case |
| HOLD preview | ~60 B | held piece changes |
| NEXT preview | ~1 KB | once per lock |

`cargo bench --bench game_logic -- kitty_` covers the layers and the no-op path;
`tests/term_no_alloc_gate_test.rs` asserts `sync` does not allocate after warm-up.

## Verifying without a terminal

```bash
cargo run --release --example well_layers -- /tmp   # board.rgb + motion.rgba
cargo build --bin tui-tetris
python3 scripts/kitty_smoke_test.py --expect-square-minos
python3 scripts/kitty_smoke_test.py --tmux           # passthrough envelopes
python3 scripts/kitty_smoke_test.py --graphics off   # must refuse to start
```

The smoke test checks the chunking, quiet mode, envelopes, pixel formats, that
the motion layer is sparse and the board opaque, and (with
`--expect-square-minos`) that every fully opaque block is square in grid units.
Composite the dumped layers to inspect rendering by eye.

## Limits

- Each layer is a full-well image, so one changed pixel re-sends that layer. A
  per-mino sprite atlas would cut the motion layer to ~90 bytes per move, but
  needs pixel-offset arithmetic that can drift against the board, and buys
  nothing while pieces step a whole row at a time.
- No animation frames (`a=f`): the line-clear fade is driven by the existing
  16 ms tick.
- Images do not scroll with text; the well lives on the alternate screen, so
  `U=1` Unicode placeholders (the tmux scroll-safe mechanism) are not needed.
- The side panel needs 12 columns beside the frame; below that it is skipped with
  a one-line stderr hint. A compact layout for narrow terminals remains open.

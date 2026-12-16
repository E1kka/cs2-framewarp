# cs2-framewarp

Reflex-2-style frame warp for Counter-Strike 2 that never touches the game's process. Nothing is injected,
read or written: the CS2 window is captured with Windows Graphics Capture (like OBS), the picture is turned
by the mouse movement newer than the captured frame, and shown in a click-through overlay. Warp math follows
[Jaxe](https://github.com/JaxeMaster/Jaxe)'s frame warp (rotation only, turn smoothing, max-turn clamp,
inpaint edge fill).

## Use

1. CS2 in **Fullscreen Windowed**.
2. Run `cs2-framewarp.exe`, enter your CS2 resolution and sensitivity (asked once; `--setup` to change).
3. Hide CS2's crosshair (`cl_crosshairalpha 0`): the app draws a fixed one, since the game's moves with the warp.

Keys while CS2 is focused: **Insert** warp on/off (off = overlay hidden, plain game), **PageUp/PageDown**
input offset. Settings live in `cs2-framewarp.ini` next to the exe.

## Settings added in 0.2

- `filter=sharp` (default): the warped picture is looked up with a 5-tap Catmull-Rom filter, so turns stay sharp;
  `bilinear` is the softer single tap of 0.1.
- `present_interval=0` (default): each frame is shown at the next desktop composition instead of waiting for vblank
  first (less delay). `1` = the 0.1 behaviour.
- `predict_ms=0` (off): extrapolates the mouse a few ms ahead at its recent speed, to cover the time from the warp to
  the screen. Try 4-8; higher overshoots when you stop.

## Trade-off

Camera turns show up sooner; everything else (enemies, your movement, shots) arrives about one frame
later than in the plain game, because the overlay shows a captured frame. The console shows the frame age.
Compare with Insert and decide.

## Build

`cargo build --release` (Windows 10 2004+, Rust stable).

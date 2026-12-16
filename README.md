# cs2-framewarp

Reflex-2-style frame warp for Counter-Strike 2 that never touches the game's process. Nothing is injected,
read or written: the CS2 window is captured with Windows Graphics Capture (like OBS), the picture is turned
by the mouse movement newer than the captured frame, and shown in a click-through overlay. Warp math follows
[Jaxe](https://github.com/JaxeMaster/Jaxe)'s frame warp (rotation only, max-turn clamp, inpaint edge fill).

## Use

1. CS2 in **Fullscreen Windowed**.
2. Open **`CS2 FrameWarp.cmd`** (the launcher). Enter your CS2 resolution and sensitivity, pick a preset or tune the
   sliders, press **START**.
3. Turn a bit after starting: the HUD, your crosshair and gun are learned as screen-fixed within a few turns and
   then stay still while the scene warps.

Keys while CS2 is focused: **Insert** warp on/off (off = overlay hidden, plain game), **Home** latency
readout, **PageUp/PageDown** input offset.

Latency readout (`latency=on`, or Home): **WARP** is newest mouse report to the middle of the screen through the
warp, **GAME** is the age of the game's own input in the shown frame (what turns cost without the warp, and what
shots, movement and enemies always cost), **SAVED** the difference. Estimates from Windows' composition clock:
mouse hardware and monitor response are not included. Settings live in `cs2-framewarp.ini` next to the exe; running the exe directly works too
(it asks for resolution and sensitivity once, `--setup` to change).

### Launcher

Presets: **Ultra responsive** (prediction 3 ms, max warp 10°, no smoothing), **Balanced** (raw mouse, the
default), **Smooth** (30% mouse smoothing, vblank pacing, max warp 4°). Every setting is adjustable: input offset,
prediction, mouse smoothing, max warp, HUD fix, sharp filter, inpaint edges, vblank wait, drawn crosshair, and
m_yaw/m_pitch for non-default CS2 configs. Settings apply on the next START.

## Getting the most out of it

- The warp helps most when CS2 runs below your monitor's refresh rate (e.g. `fps_max 180` on 360 Hz): then it
  fills whole frames. At fps equal to refresh, CS2's frames are already nearly as new as the mouse and SAVED is small.
- Run the launcher as administrator so the overlay gets GPU priority instead of queuing behind CS2 (the console
  says whether it was granted).

## Changes in 0.4

- HUD trail removed: where the warped scene would show the HUD's second copy, it is filled from nearby scene pixels.
- HUD is only learned from turns of 2+ px (sub-pixel turns made scene edges look like HUD and smeared them).
- Prediction reads mouse speed over 16 ms (was 8, wobbled); Ultra responsive is now 2 ms offset, 3 ms prediction.
- Latency readout (Home / `latency=on`) and console latency, stamp lead and GPU priority status.

## Settings added in 0.3

- `hud=fix` (default): pixels that stay put on screen while the scene under them moves (HUD, crosshair, gun) are
  shown unwarped. Learned live from consecutive frames, so any HUD layout, scale or crosshair works. `warp` turns
  everything like 0.2.
- `mouse_smooth_percent=0` (default) replaces `smooth_percent`. 0.1/0.2 smoothed the warp itself, which carried the
  previous frame's warp onto each new frame: overshoot, then drift back, seen as ghosting/motion blur. Smoothing now
  follows the mouse position; leave it at 0 unless turns shake.
- `draw_crosshair=off` (default; replaces `crosshair`, which 0.1/0.2 saved as on): CS2's own crosshair is kept
  still by `hud=fix`. `on` adds a green one.
- Capture asks Windows for every game frame (Windows 11), not a throttled rate.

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

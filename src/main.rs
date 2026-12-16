//! cs2-framewarp: Reflex-2-style frame warp for CS2 without touching the game's process.
//!
//! The CS2 window is captured with Windows Graphics Capture (what OBS uses), the picture is turned by the
//! mouse movement newer than the captured frame, and shown in a click-through overlay on top of the game.
//! Nothing is loaded into, read from or written to CS2. Mouse comes from raw input (RIDEV_INPUTSINK).
//!
//! Warp math follows Jaxe's frame warp (crates/jaxe-gpu/src/framewarp.rs, v2026.12.15.2): rotation only,
//! no depth (exact for turns), turn smoothing, max-turn clamp, inpaint edge fill.

use std::{collections::VecDeque, io::Write, path::PathBuf, sync::Mutex, sync::OnceLock, time::Instant};
use windows::{
    core::*,
    Graphics::Capture::*,
    Graphics::DirectX::Direct3D11::IDirect3DDevice,
    Graphics::DirectX::DirectXPixelFormat,
    Win32::Foundation::*,
    Win32::Graphics::Direct3D::Fxc::*,
    Win32::Graphics::Direct3D::*,
    Win32::Graphics::Direct3D11::*,
    Win32::Graphics::DirectComposition::*,
    Win32::Graphics::Dxgi::Common::*,
    Win32::Graphics::Dxgi::*,
    Win32::Graphics::Gdi::ClientToScreen,
    Win32::System::LibraryLoader::GetModuleHandleW,
    Win32::System::Performance::*,
    Win32::System::Threading::*,
    Win32::System::WinRT::Direct3D11::*,
    Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop,
    Win32::UI::HiDpi::*,
    Win32::UI::Input::KeyboardAndMouse::*,
    Win32::UI::Input::*,
    Win32::UI::WindowsAndMessaging::*,
};

// ---------- settings ----------

struct Cfg {
    w: u32,
    h: u32,
    sens: f32,
    m_yaw: f32,
    m_pitch: f32,
    offset_ms: f32,
    smooth: f32,
    hud_fix: bool,
    max_turn_deg: f32,
    inpaint: bool,
    crosshair: bool,
    /// Catmull-Rom lookup of the captured frame (sharp) instead of one bilinear tap (soft).
    sharp: bool,
    /// 0: present for the next desktop composition (lowest latency, default); 1: wait for vblank (before).
    present_interval: u32,
    /// Mouse movement extrapolated this far past now (ms) at the recent speed: covers the time to the screen.
    predict_ms: f32,
}

fn cfg_path() -> PathBuf {
    std::env::current_exe().unwrap().with_extension("ini")
}

fn ask(q: &str) -> String {
    print!("{q}");
    std::io::stdout().flush().ok();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).ok();
    s.trim().to_string()
}

impl Cfg {
    fn load_or_ask() -> Cfg {
        let text = std::fs::read_to_string(cfg_path()).unwrap_or_default();
        let get = |k: &str| {
            text.lines().filter_map(|l| l.split_once('=')).find(|(a, _)| a.trim() == k).map(|(_, b)| b.trim().to_string())
        };
        let num = |k: &str, d: f32| get(k).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
        let mut c = Cfg {
            w: num("width", 0.0) as u32,
            h: num("height", 0.0) as u32,
            sens: num("sensitivity", 0.0),
            m_yaw: num("m_yaw", 0.022),
            m_pitch: num("m_pitch", 0.022),
            offset_ms: num("input_offset_ms", 2.0).clamp(-20.0, 20.0),
            smooth: num("mouse_smooth_percent", 0.0).clamp(0.0, 90.0),
            hud_fix: get("hud").is_none_or(|v| v != "warp"),
            max_turn_deg: num("max_turn_deg", 6.0).clamp(0.5, 20.0),
            inpaint: get("edge").is_none_or(|v| v != "stretch"),
            crosshair: get("draw_crosshair").is_some_and(|v| v == "on"), // not "crosshair": 0.1/0.2 saved that as on
            sharp: get("filter").is_none_or(|v| v != "bilinear"),
            present_interval: num("present_interval", 0.0).clamp(0.0, 1.0) as u32,
            predict_ms: num("predict_ms", 0.0).clamp(0.0, 16.0),
        };
        if c.w == 0 || c.h == 0 || c.sens <= 0.0 || std::env::args().any(|a| a == "--setup") {
            c.w = 0;
            while c.w == 0 {
                let r = ask("CS2 resolution (e.g. 1920x1080, 1280x960): ");
                if let Some((a, b)) = r.split_once(['x', 'X', '*', ' ']) {
                    if let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) {
                        if a > 0 && b > 0 {
                            (c.w, c.h) = (a, b);
                        }
                    }
                }
            }
            c.sens = 0.0;
            while c.sens <= 0.0 {
                c.sens = ask("CS2 sensitivity (e.g. 1.25): ").replace(',', ".").parse().unwrap_or(0.0);
            }
            c.save();
        }
        c
    }

    fn save(&self) {
        let text = format!(
            "width={}\nheight={}\nsensitivity={}\nm_yaw={}\nm_pitch={}\n\
             # mouse time already in the captured frame (PageUp/PageDown in game). Higher = bigger warp.\n\
             input_offset_ms={}\n\
             # smooths the mouse position the warp follows (0 = raw, sharpest; 20-40 if turns shake)\n\
             mouse_smooth_percent={}\n\
             # fix: HUD, crosshair and gun learned as screen-fixed and kept still. warp: everything turns\n\
             hud={}\n\
             # largest warp shown; bigger flicks are only partly warped\n\
             max_turn_deg={}\n\
             # inpaint or stretch: how the strip a turn uncovers at the screen edge is filled\n\
             edge={}\n\
             # on: also draw a fixed green crosshair (hud=fix already keeps CS2's own still). off: CS2's only\n\
             draw_crosshair={}\n\
             # sharp (Catmull-Rom, default) or bilinear (softer): how the captured frame is looked up when warped\n\
             filter={}\n\
             # 0: show each frame at the next desktop composition (lower latency). 1: wait for vblank (older behaviour)\n\
             present_interval={}\n\
             # extrapolate the mouse this many ms ahead at its recent speed (0 = off; try 4-8, too high overshoots)\n\
             predict_ms={}\n",
            self.w,
            self.h,
            self.sens,
            self.m_yaw,
            self.m_pitch,
            self.offset_ms,
            self.smooth,
            if self.hud_fix { "fix" } else { "warp" },
            self.max_turn_deg,
            if self.inpaint { "inpaint" } else { "stretch" },
            if self.crosshair { "on" } else { "off" },
            if self.sharp { "sharp" } else { "bilinear" },
            self.present_interval,
            self.predict_ms
        );
        if let Err(e) = std::fs::write(cfg_path(), text) {
            eprintln!("could not save {}: {e}", cfg_path().display());
        }
    }
}

// ---------- warp math ----------

/// tan of half the horizontal and vertical FOV CS2 renders at this resolution. 90° horizontal at 4:3;
/// wider screens keep 4:3's vertical FOV (Hor+), narrower ones keep 90° horizontal. Stretched or not, the
/// warp works in picture-relative coordinates, so only the render aspect matters.
fn fov_tans(w: u32, h: u32) -> (f32, f32) {
    let a = w as f32 / h as f32;
    if a >= 4.0 / 3.0 {
        (0.75 * a, 0.75)
    } else {
        (1.0, 1.0 / a)
    }
}

/// Rotation from the camera the screen should show to the one the captured frame was drawn with.
/// yaw right, pitch down, radians. Camera space: x right, y up, z forward. Assumes level view
/// (current pitch unknown from outside the game): slight error when turning while looking far up/down.
fn rotation(yaw: f32, pitch: f32) -> [[f32; 3]; 3] {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let y = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let p = [[1.0, 0.0, 0.0], [0.0, cp, -sp], [0.0, sp, cp]];
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = (0..3).map(|k| y[i][k] * p[k][j]).sum();
        }
    }
    r
}

/// CPU copy of the shader's lookup: screen uv -> uv in the captured frame.
#[cfg(test)]
fn lookup(r: [[f32; 3]; 3], tx: f32, ty: f32, uv: [f32; 2]) -> [f32; 2] {
    let d = [(uv[0] * 2.0 - 1.0) * tx, (1.0 - uv[1] * 2.0) * ty, 1.0];
    let o: Vec<f32> = r.iter().map(|row| row[0] * d[0] + row[1] * d[1] + row[2] * d[2]).collect();
    [(o[0] / o[2] / tx + 1.0) * 0.5, (1.0 - o[1] / o[2] / ty) * 0.5]
}

const SHADER: &str = r#"
cbuffer C : register(b0) { float4 r0, r1, r2, p, s; };
Texture2D<float4> pic : register(t0);
Texture2D<float> mask : register(t1);   // HUD mask: 1 = pixel stays put on screen (HUD, crosshair, gun)
Texture2D<float4> prev : register(t2);  // previous captured frame (mask pass only)
SamplerState lin : register(s0);
// Screen uv -> uv in the frame drawn with the camera rotated by r (see rotation() in main.rs).
float2 warp(float2 uv) {
    float3 d = float3((uv.x * 2 - 1) * p.x, (1 - uv.y * 2) * p.y, 1);
    float3 o = float3(dot(r0.xyz, d), dot(r1.xyz, d), dot(r2.xyz, d));
    return float2((o.x / o.z / p.x + 1) * 0.5, (1 - o.y / o.z / p.y) * 0.5);
}
// Mask pass, once per new captured frame; r = camera turn from the previous frame to this one.
// A pixel that stayed the same on screen while the scene under it moved is HUD; one that changed is scene.
// Both unchanged (flat wall, sky, no turn): no evidence, mask kept - and there warping or not looks the same.
float mask_ps(float4 pos : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    float3 cur = pic.SampleLevel(lin, uv, 0).rgb;
    float3 a = abs(cur - prev.SampleLevel(lin, uv, 0).rgb);
    float3 b = abs(cur - prev.SampleLevel(lin, warp(uv), 0).rgb);
    float still = max(a.r, max(a.g, a.b)), moved = max(b.r, max(b.g, b.b));
    float m = mask.SampleLevel(lin, uv, 0);
    if (still > 0.10) m = lerp(m, 0, 0.15);
    else if (still < 0.03 && moved > 0.10) m = lerp(m, 1, 0.25);
    return m;
}
// Mask as shown: grown by a texel so antialiased HUD edges stay put too, soft 0.3..0.7 ramp.
float hud(float2 uv) {
    float2 t; mask.GetDimensions(t.x, t.y); t = 1 / t;
    float m = mask.SampleLevel(lin, uv, 0);
    m = max(m, max(mask.SampleLevel(lin, uv + float2(t.x, 0), 0), mask.SampleLevel(lin, uv - float2(t.x, 0), 0)));
    m = max(m, max(mask.SampleLevel(lin, uv + float2(0, t.y), 0), mask.SampleLevel(lin, uv - float2(0, t.y), 0)));
    return saturate((m - 0.3) * 2.5);
}
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
V vs(uint id : SV_VertexID) {
    V o; o.uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(o.uv * float2(2, -2) + float2(-1, 1), 0, 1); return o;
}
// Sharp lookup: 5-tap Catmull-Rom (bicubic, corner taps left out), as in Jaxe's frame warp. At a texel's
// centre (no turn) it returns that texel exactly; never below zero at hard edges.
float4 sharp(float2 uv) {
    float2 size; pic.GetDimensions(size.x, size.y);
    float2 pos = uv * size, c = floor(pos - 0.5) + 0.5, f = pos - c;
    float2 w0 = f * (-0.5 + f * (1 - 0.5 * f)), w1 = 1 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2 - 1.5 * f)), w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2, t12 = (c + w2 / w12) / size, t0 = (c - 1) / size, t3 = (c + 2) / size;
    float4 r = pic.SampleLevel(lin, float2(t12.x, t0.y), 0) * (w12.x * w0.y)
             + pic.SampleLevel(lin, float2(t0.x, t12.y), 0) * (w0.x * w12.y)
             + pic.SampleLevel(lin, t12, 0) * (w12.x * w12.y)
             + pic.SampleLevel(lin, float2(t3.x, t12.y), 0) * (w3.x * w12.y)
             + pic.SampleLevel(lin, float2(t12.x, t3.y), 0) * (w12.x * w3.y);
    float ws = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return saturate(r / ws);
}
// Jaxe's inpaint edge fill: the uncovered strip from a blur of the picture's nearest edge.
float4 inpaint(float2 uv, float r) {
    float4 a = 0;
    [unroll] for (int i = 0; i < 8; i++) {
        float g = i * 0.785398;
        a += pic.SampleLevel(lin, saturate(uv + float2(cos(g), sin(g)) * r), 0);
    }
    return a / 8;
}
float4 ps(V i) : SV_Target {
    float2 suv = warp(i.uv);
    float2 out_by = max(max(-suv, suv - 1), 0);
    float od = max(out_by.x, out_by.y);
    float4 c = (p.z > 0.5 && od > 0) ? inpaint(saturate(suv), od * 0.8 + 0.003) : (p.w > 0.5 ? sharp(suv) : pic.SampleLevel(lin, suv, 0));
    if (s.w > 0.5) {
        float h = hud(i.uv);
        if (h > 0) c = lerp(c, pic.SampleLevel(lin, i.uv, 0), h); // HUD where it was drawn, unwarped
    }
    if (s.z > 0.5) {
        float2 q = abs(i.pos.xy - s.xy * 0.5);
        float u = s.y / 1080, len = 7 * u, gap = 3 * u, th = max(1, round(2 * u)) * 0.5;
        bool arm = (q.x < th && q.y >= gap && q.y < gap + len) || (q.y < th && q.x >= gap && q.x < gap + len);
        bool rim = (q.x < th + u && q.y >= gap - u && q.y < gap + len + u) || (q.y < th + u && q.x >= gap - u && q.x < gap + len + u);
        if (arm) c = float4(0, 1, 0, 1); else if (rim) c = float4(0, 0, 0, 1);
    }
    return float4(c.rgb, 1);
}
"#;

// ---------- mouse ----------

/// Cumulative raw mouse counts over time, so the warp can ask "how far has the mouse moved since t".
struct Mouse {
    hist: VecDeque<(i64, i64, i64)>,
    base: (i64, i64),
    cum: (i64, i64),
}

impl Mouse {
    fn push(&mut self, t: i64, dx: i64, dy: i64) {
        self.cum = (self.cum.0 + dx, self.cum.1 + dy);
        self.hist.push_back((t, self.cum.0, self.cum.1));
        while self.hist.len() > 1 && self.hist[1].0 < t - 10_000_000 {
            let (_, x, y) = self.hist.pop_front().unwrap();
            self.base = (x, y);
        }
    }
    fn at(&self, t: i64) -> (i64, i64) {
        self.hist.iter().rev().find(|e| e.0 <= t).map_or(self.base, |e| (e.1, e.2))
    }
}

static MOUSE: Mutex<Mouse> = Mutex::new(Mouse { hist: VecDeque::new(), base: (0, 0), cum: (0, 0) });

/// Mouse counts expected over the next `ms` at the speed of the last 8 ms (0 ms: none). Covers the time from
/// this warp to the screen; a constant-speed guess, so a stop overshoots by at most that much movement.
fn predicted(m: &Mouse, now: i64, ms: f32) -> (i64, i64) {
    if ms <= 0.0 {
        return (0, 0);
    }
    const WINDOW: i64 = 80_000; // 8 ms in 100 ns
    let (a, b) = (m.at(now), m.at(now - WINDOW));
    let k = ms as f64 * 10_000.0 / WINDOW as f64;
    (((a.0 - b.0) as f64 * k).round() as i64, ((a.1 - b.1) as f64 * k).round() as i64)
}

/// QPC time in 100 ns units, the clock capture frames are stamped with (SystemRelativeTime).
fn now_100ns() -> i64 {
    static F: OnceLock<i64> = OnceLock::new();
    let f = *F.get_or_init(|| {
        let mut f = 0;
        unsafe { QueryPerformanceFrequency(&mut f).ok() };
        f
    });
    let mut q = 0;
    unsafe { QueryPerformanceCounter(&mut q).ok() };
    (q as i128 * 10_000_000 / f as i128) as i64
}

extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_INPUT {
        let t = now_100ns();
        let mut raw = RAWINPUT::default();
        let mut size = std::mem::size_of::<RAWINPUT>() as u32;
        let n = unsafe {
            GetRawInputData(
                HRAWINPUT(l.0 as _),
                RID_INPUT,
                Some(&mut raw as *mut _ as _),
                &mut size,
                std::mem::size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        if n != u32::MAX && raw.header.dwType == RIM_TYPEMOUSE.0 {
            let m = unsafe { raw.data.mouse };
            if m.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0 == 0 && (m.lLastX != 0 || m.lLastY != 0) {
                MOUSE.lock().unwrap().push(t, m.lLastX as i64, m.lLastY as i64);
            }
        }
    }
    unsafe { DefWindowProcW(h, msg, w, l) }
}

fn spawn_input_thread(hinst: HINSTANCE) {
    let hinst = hinst.0 as usize;
    std::thread::spawn(move || unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("cs2fw"),
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(HINSTANCE(hinst as _)),
            None,
        )
        .expect("input window");
        let dev = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd };
        RegisterRawInputDevices(&[dev], std::mem::size_of::<RAWINPUTDEVICE>() as u32).expect("raw mouse input");
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    });
}

// ---------- graphics helpers ----------

fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let mut blob = None;
    let mut err = None;
    let r = unsafe {
        D3DCompile(
            SHADER.as_ptr() as _,
            SHADER.len(),
            None,
            None,
            None,
            entry,
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut blob,
            Some(&mut err),
        )
    };
    if let Err(e) = r {
        if let Some(err) = err {
            let msg = unsafe { std::slice::from_raw_parts(err.GetBufferPointer() as *const u8, err.GetBufferSize()) };
            eprintln!("{}", String::from_utf8_lossy(msg));
        }
        return Err(e);
    }
    let blob: ID3DBlob = blob.unwrap();
    Ok(unsafe { std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()) }.to_vec())
}

fn backbuffer_rtv(dev: &ID3D11Device, swap: &IDXGISwapChain2) -> Result<ID3D11RenderTargetView> {
    unsafe {
        let bb: ID3D11Texture2D = swap.GetBuffer(0)?;
        let mut rtv = None;
        dev.CreateRenderTargetView(&bb, None, Some(&mut rtv))?;
        Ok(rtv.unwrap())
    }
}

fn key_hit(vk: VIRTUAL_KEY, prev: &mut bool) -> bool {
    let down = unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000 != 0;
    let hit = down && !*prev;
    *prev = down;
    hit
}

fn client_rect(h: HWND) -> (i32, i32, i32, i32) {
    let mut rc = RECT::default();
    let mut pt = POINT::default();
    unsafe {
        let _ = GetClientRect(h, &mut rc);
        let _ = ClientToScreen(h, &mut pt);
    }
    (pt.x, pt.y, rc.right - rc.left, rc.bottom - rc.top)
}

/// Shader constants: rotation rows, then p and s (see SHADER).
fn constants(r: [[f32; 3]; 3], p: [f32; 4], s: [f32; 4]) -> [f32; 20] {
    [
        r[0][0], r[0][1], r[0][2], 0.0,
        r[1][0], r[1][1], r[1][2], 0.0,
        r[2][0], r[2][1], r[2][2], 0.0,
        p[0], p[1], p[2], p[3],
        s[0], s[1], s[2], s[3],
    ]
}

fn texture(dev: &ID3D11Device, w: u32, h: u32, format: DXGI_FORMAT, rt: bool) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView, Option<ID3D11RenderTargetView>)> {
    let d = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | if rt { D3D11_BIND_RENDER_TARGET.0 } else { 0 }) as u32,
        ..Default::default()
    };
    unsafe {
        let (mut t, mut v, mut r) = (None, None, None);
        dev.CreateTexture2D(&d, None, Some(&mut t))?;
        let t = t.unwrap();
        dev.CreateShaderResourceView(&t, None, Some(&mut v))?;
        if rt {
            dev.CreateRenderTargetView(&t, None, Some(&mut r))?;
        }
        Ok((t, v.unwrap(), r))
    }
}

/// The last two captured frames and the HUD mask (ping-pong pair), all at capture size.
struct Frames {
    size: (u32, u32),
    pic: [(ID3D11Texture2D, ID3D11ShaderResourceView); 2],
    cur: usize,
    frames: u64,
    mask: [(ID3D11RenderTargetView, ID3D11ShaderResourceView); 2],
    mask_at: usize,
}

impl Frames {
    fn new(dev: &ID3D11Device, d: D3D11_TEXTURE2D_DESC) -> Result<Frames> {
        let pic = |_| texture(dev, d.Width, d.Height, d.Format, false).map(|t| (t.0, t.1));
        // Cleared to zero by the caller: nothing known as HUD yet.
        let mask = |_| texture(dev, d.Width, d.Height, DXGI_FORMAT_R8_UNORM, true).map(|t| (t.2.unwrap(), t.1));
        Ok(Frames { size: (d.Width, d.Height), pic: [pic(0)?, pic(1)?], cur: 0, frames: 0, mask: [mask(0)?, mask(1)?], mask_at: 0 })
    }
}

// ---------- main ----------

fn main() -> Result<()> {
    let mut cfg = Cfg::load_or_ask();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let (tx, ty) = fov_tans(cfg.w, cfg.h);
    println!(
        "\ncs2-framewarp  |  {}x{}  sens {}  (FOV {:.1}° x {:.1}°)  settings: {}",
        cfg.w,
        cfg.h,
        cfg.sens,
        2.0 * tx.atan().to_degrees(),
        2.0 * ty.atan().to_degrees(),
        cfg_path().display()
    );
    println!("Run CS2 in Fullscreen Windowed.  Insert: warp on/off   PageUp/PageDown: input offset   --setup: re-enter");
    if cfg.crosshair && cfg.hud_fix {
        println!("draw_crosshair=on draws a green crosshair over CS2's; set draw_crosshair=off to see only CS2's own");
    } else if cfg.crosshair {
        println!("Drawing a fixed crosshair: hide CS2's own with  cl_crosshairalpha 0");
    }

    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst, lpszClassName: w!("cs2fw"), ..Default::default() });
    }
    spawn_input_thread(hinst);

    let mut said = false;
    let game = loop {
        if let Ok(h) = unsafe { FindWindowW(None, w!("Counter-Strike 2")) } {
            break h;
        }
        if !said {
            println!("Waiting for CS2...");
            said = true;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    };
    println!("Found CS2.");

    // D3D11 device shared by capture and overlay.
    let (dev, ctx) = unsafe {
        let mut dev = None;
        let mut ctx = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
        (dev.unwrap(), ctx.unwrap())
    };
    let dxgi: IDXGIDevice = dev.cast()?;
    unsafe {
        let _ = dxgi.SetGPUThreadPriority(7); // keep the overlay ahead of the game's GPU work (needs admin, best effort)
    }
    let rt_dev: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;

    // Capture the CS2 window.
    let item: GraphicsCaptureItem = unsafe { factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(game)? };
    let fmt = DirectXPixelFormat::B8G8R8A8UIntNormalized;
    let mut pool_size = item.Size()?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt_dev, fmt, 2, pool_size)?;
    let session = pool.CreateCaptureSession(&item)?;
    let _ = session.SetIsBorderRequired(false);
    let _ = session.SetIsCursorCaptureEnabled(false);
    // Windows 11: by default capture may deliver fewer frames than the game draws; ask for every one.
    let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 10_000 });
    session.StartCapture()?;

    // Click-through, never-focused overlay presented through DirectComposition.
    let ov = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            w!("cs2fw"),
            w!("cs2-framewarp"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinst),
            None,
        )?
    };
    unsafe { SetLayeredWindowAttributes(ov, COLORREF(0), 255, LWA_ALPHA)? };

    let (mut sw, mut sh) = (16u32, 16u32);
    let swap: IDXGISwapChain2 = unsafe {
        let fac: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: sw,
            Height: sh,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
            ..Default::default()
        };
        fac.CreateSwapChainForComposition(&dev, &desc, None)?.cast()?
    };
    unsafe { swap.SetMaximumFrameLatency(1)? };
    let waitable = unsafe { swap.GetFrameLatencyWaitableObject() };
    let dcomp: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi)? };
    let target = unsafe { dcomp.CreateTargetForHwnd(ov, true)? };
    let visual = unsafe { dcomp.CreateVisual()? };
    unsafe {
        visual.SetContent(&swap)?;
        target.SetRoot(&visual)?;
        dcomp.Commit()?;
    }
    let mut rtv = Some(backbuffer_rtv(&dev, &swap)?);

    // Pipeline.
    let (vs, ps, mask_ps, sampler, cbuf) = unsafe {
        let vsb = compile(s!("vs"), s!("vs_5_0"))?;
        let psb = compile(s!("ps"), s!("ps_5_0"))?;
        let msb = compile(s!("mask_ps"), s!("ps_5_0"))?;
        let (mut vs, mut ps, mut mps, mut smp, mut cb) = (None, None, None, None, None);
        dev.CreateVertexShader(&vsb, None, Some(&mut vs))?;
        dev.CreatePixelShader(&psb, None, Some(&mut ps))?;
        dev.CreatePixelShader(&msb, None, Some(&mut mps))?;
        dev.CreateSamplerState(
            &D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            },
            Some(&mut smp),
        )?;
        dev.CreateBuffer(
            &D3D11_BUFFER_DESC { ByteWidth: 80, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() },
            None,
            Some(&mut cb),
        )?;
        (vs.unwrap(), ps.unwrap(), mps.unwrap(), smp.unwrap(), cb.unwrap())
    };
    unsafe {
        ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.IASetInputLayout(None);
        ctx.VSSetShader(&vs, None);
        ctx.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
        ctx.PSSetConstantBuffers(0, Some(&[Some(cbuf.clone())]));
    }

    let mut cap: Option<Frames> = None;
    let mut frame_t = 0i64;
    let mut sm_cum: Option<(f64, f64)> = None;
    let mut shown = false;
    let mut on = true;
    let mut rect = (0, 0, 0, 0);
    let mut keys = [false; 3];
    let (mut n_cap, mut n_pres, mut age_sum, mut turn_max) = (0u32, 0u32, 0i64, 0f32);
    let mut stat_at = Instant::now();

    loop {
        if shown {
            unsafe { WaitForSingleObjectEx(waitable, 100, true) };
        } else {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            if !IsWindow(Some(game)).as_bool() {
                println!("\nCS2 closed.");
                return Ok(());
            }
        }
        let fg = unsafe { GetForegroundWindow() } == game;
        if fg && key_hit(VK_INSERT, &mut keys[0]) {
            on = !on;
        }
        if fg && key_hit(VK_PRIOR, &mut keys[1]) {
            cfg.offset_ms = (cfg.offset_ms + 0.5).min(20.0);
            cfg.save();
        }
        if fg && key_hit(VK_NEXT, &mut keys[2]) {
            cfg.offset_ms = (cfg.offset_ms - 0.5).max(-20.0);
            cfg.save();
        }

        // Newest captured frame into our own texture.
        let mut newest = None;
        while let Ok(f) = pool.TryGetNextFrame() {
            newest = Some(f);
        }
        if let Some(f) = newest {
            let size = f.ContentSize()?;
            if size.Width != pool_size.Width || size.Height != pool_size.Height {
                pool_size = size;
                pool.Recreate(&rt_dev, fmt, 2, size)?;
            }
            let tex: ID3D11Texture2D = unsafe { f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
            let mut d = D3D11_TEXTURE2D_DESC::default();
            unsafe { tex.GetDesc(&mut d) };
            if cap.as_ref().is_none_or(|c| c.size != (d.Width, d.Height)) {
                let c = Frames::new(&dev, d)?;
                for m in &c.mask {
                    unsafe { ctx.ClearRenderTargetView(&m.0, &[0.0; 4]) };
                }
                cap = Some(c);
            }
            let c = cap.as_mut().unwrap();
            c.cur ^= 1;
            c.frames += 1;
            unsafe { ctx.CopyResource(&c.pic[c.cur].0, &tex) };
            let prev_t = frame_t;
            frame_t = f.SystemRelativeTime()?.Duration;
            f.Close()?;
            n_cap += 1;

            // Learn which pixels are HUD from how this frame differs from the last one.
            if cfg.hud_fix && c.frames > 1 {
                let off = (cfg.offset_ms * 10_000.0) as i64;
                let (dx, dy) = {
                    let m = MOUSE.lock().unwrap();
                    let (a, b) = (m.at(frame_t - off), m.at(prev_t - off));
                    (a.0 - b.0, a.1 - b.1)
                };
                let rm = rotation((dx as f32 * cfg.sens * cfg.m_yaw).to_radians(), (dy as f32 * cfg.sens * cfg.m_pitch).to_radians());
                let (tx, ty) = fov_tans(cfg.w, cfg.h);
                let cb = constants(rm, [tx, ty, 0.0, 0.0], [0.0; 4]);
                let (new, old) = (c.mask_at ^ 1, c.mask_at);
                unsafe {
                    ctx.UpdateSubresource(&cbuf, 0, None, cb.as_ptr() as _, 0, 0);
                    ctx.PSSetShaderResources(0, Some(&[None, None, None]));
                    ctx.OMSetRenderTargets(Some(&[Some(c.mask[new].0.clone())]), None);
                    ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: c.size.0 as f32, Height: c.size.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
                    ctx.PSSetShader(&mask_ps, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(c.pic[c.cur].1.clone()), Some(c.mask[old].1.clone()), Some(c.pic[c.cur ^ 1].1.clone())]));
                    ctx.Draw(3, 0);
                    ctx.PSSetShaderResources(0, Some(&[None, None, None]));
                }
                c.mask_at = new;
            }
        }

        // Show the overlay only while warping over a focused CS2; otherwise the game shows directly.
        let want = on && fg && cap.is_some() && !unsafe { IsIconic(game) }.as_bool();
        if !want {
            if shown {
                unsafe {
                    let _ = ShowWindow(ov, SW_HIDE);
                }
                shown = false;
            }
            continue;
        }
        let r = client_rect(game);
        if r != rect || !shown {
            rect = r;
            unsafe { SetWindowPos(ov, Some(HWND_TOPMOST), r.0, r.1, r.2, r.3, SWP_NOACTIVATE | SWP_SHOWWINDOW)? };
            shown = true;
            let (w, h) = (r.2.max(1) as u32, r.3.max(1) as u32);
            if (w, h) != (sw, sh) {
                drop(rtv.take()); // ResizeBuffers fails while a view of the old buffer is alive
                unsafe {
                    swap.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT)?;
                }
                (sw, sh) = (w, h);
                rtv = Some(backbuffer_rtv(&dev, &swap)?);
            }
        }

        // Mouse movement newer than what the captured frame already shows, as a camera turn.
        let now = now_100ns();
        let (dx, dy) = {
            let m = MOUSE.lock().unwrap();
            let (a, b) = (m.at(now), m.at(frame_t - (cfg.offset_ms * 10_000.0) as i64));
            let (px, py) = predicted(&m, now, cfg.predict_ms);
            // Smoothing follows the mouse position itself, so a new frame (whose base already holds the
            // movement) never inherits the last frame's warp - that carry-over was the ghosting in 0.1/0.2.
            let target = ((a.0 + px) as f64, (a.1 + py) as f64);
            let k = cfg.smooth as f64 / 100.0;
            let sm = sm_cum.map_or(target, |s| (s.0 * k + target.0 * (1.0 - k), s.1 * k + target.1 * (1.0 - k)));
            sm_cum = Some(sm);
            (sm.0 - b.0 as f64, sm.1 - b.1 as f64)
        };
        let yaw = (dx as f32 * cfg.sens * cfg.m_yaw).to_radians();
        let pitch = (dy as f32 * cfg.sens * cfg.m_pitch).to_radians();
        let m = cfg.max_turn_deg.to_radians();
        let (yaw, pitch) = (yaw.clamp(-m, m), pitch.clamp(-m, m));
        turn_max = turn_max.max(yaw.hypot(pitch).to_degrees());

        let rm = rotation(yaw, pitch);
        let (tx, ty) = fov_tans(cfg.w, cfg.h);
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        let cb = constants(rm, [tx, ty, b(cfg.inpaint), b(cfg.sharp)], [sw as f32, sh as f32, b(cfg.crosshair), b(cfg.hud_fix)]);
        let c = cap.as_ref().unwrap();
        unsafe {
            ctx.UpdateSubresource(&cbuf, 0, None, cb.as_ptr() as _, 0, 0);
            ctx.OMSetRenderTargets(Some(&[rtv.clone()]), None);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: sw as f32, Height: sh as f32, MaxDepth: 1.0, ..Default::default() }]));
            ctx.PSSetShader(&ps, None);
            ctx.PSSetShaderResources(0, Some(&[Some(c.pic[c.cur].1.clone()), Some(c.mask[c.mask_at].1.clone())]));
            ctx.Draw(3, 0);
            swap.Present(cfg.present_interval, DXGI_PRESENT(0)).ok()?;
        }
        n_pres += 1;
        age_sum += now - frame_t;

        if stat_at.elapsed().as_secs_f32() >= 1.0 {
            print!(
                "\rwarp {}  game frames {:>3}/s  overlay {:>3}/s  frame age {:>5.1} ms  biggest warp {:>4.1}°  input offset {:+.1} ms   ",
                if on { "ON " } else { "OFF" },
                n_cap,
                n_pres,
                if n_pres > 0 { age_sum as f32 / n_pres as f32 / 10_000.0 } else { 0.0 },
                turn_max,
                cfg.offset_ms
            );
            std::io::stdout().flush().ok();
            (n_cap, n_pres, age_sum, turn_max) = (0, 0, 0, 0.0);
            stat_at = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prediction_extends_recent_speed_and_is_off_at_zero() {
        let mut m = Mouse { hist: VecDeque::new(), base: (0, 0), cum: (0, 0) };
        m.push(1_000_000, 10, -4); // 10 counts right, 4 up, 8 ms before "now"
        m.push(1_080_000, 10, -4);
        assert_eq!(predicted(&m, 1_080_000, 0.0), (0, 0));
        // 10 counts in the last 8 ms -> 5 counts in the next 4 ms.
        assert_eq!(predicted(&m, 1_080_000, 4.0), (5, -2));
    }

    #[test]
    fn turning_right_shows_what_was_right_of_centre_and_down_what_was_below() {
        let (tx, ty) = fov_tans(1920, 1080);
        let c = lookup(rotation(0.05, 0.0), tx, ty, [0.5, 0.5]);
        assert!(c[0] > 0.5 && (c[1] - 0.5).abs() < 1e-5, "{c:?}");
        let c = lookup(rotation(0.0, 0.05), tx, ty, [0.5, 0.5]);
        assert!(c[1] > 0.5 && (c[0] - 0.5).abs() < 1e-5, "{c:?}");
        let c = lookup(rotation(0.0, 0.0), tx, ty, [0.3, 0.8]);
        assert!((c[0] - 0.3).abs() < 1e-6 && (c[1] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn warp_matches_the_game_turn_in_pixels() {
        // 1 degree yaw at 16:9 must move the centre by the exact projection of 1 degree.
        let (tx, ty) = fov_tans(1920, 1080);
        let c = lookup(rotation(1f32.to_radians(), 0.0), tx, ty, [0.5, 0.5]);
        let want = (1f32.to_radians().tan() / tx + 1.0) * 0.5;
        assert!((c[0] - want).abs() < 1e-6);
    }

    #[test]
    fn cs2_fov() {
        let h = |w, h| 2.0 * fov_tans(w, h).0.atan().to_degrees();
        assert!((h(1280, 960) - 90.0).abs() < 0.01);
        assert!((h(1920, 1080) - 106.26).abs() < 0.01);
        assert!((h(2560, 1080) - 121.28).abs() < 0.05);
    }

    #[test]
    fn mouse_history() {
        let mut m = Mouse { hist: VecDeque::new(), base: (0, 0), cum: (0, 0) };
        m.push(100, 5, 1);
        m.push(200, 3, -2);
        assert_eq!(m.at(50), (0, 0));
        assert_eq!(m.at(150), (5, 1));
        assert_eq!(m.at(250), (8, -1));
        m.push(20_000_000, 1, 0); // old entries pruned, base keeps the total
        assert_eq!(m.at(1_000), (8, -1));
        assert_eq!(m.at(20_000_000), (9, -1));
    }
}

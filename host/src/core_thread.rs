//! The core runs on its own thread with its own GL 3.3 core context, shared with eframe's, paced by the wall clock.
//! Minimising the window or a stalled UI never stops the game; the UI shows the newest finished frame.
//!
//! Frames go through three shared textures: the core renders into one the UI does not show and has not been offered,
//! publishes it with a fence, and the UI hands the one it stops showing back with its own fence.

use std::ffi::{CString, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::glow::{self, HasContext};

use crate::{audio, frames, retro};

#[link(name = "opengl32")]
unsafe extern "system" {
    fn wglGetCurrentContext() -> *mut c_void;
    fn wglGetCurrentDC() -> *mut c_void;
    fn wglMakeCurrent(hdc: *mut c_void, hglrc: *mut c_void) -> i32;
    fn wglDeleteContext(hglrc: *mut c_void) -> i32;
}

type CreateContextAttribs =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const i32) -> *mut c_void;

/// A GL sync object; sync objects are shared between the two contexts.
pub struct Fence(pub glow::Fence);
// SAFETY: a GLsync is a name valid in every context of the share group, not thread-bound memory.
unsafe impl Send for Fence {}

pub struct Frame {
    pub idx: usize,
    pub fence: Fence,
    pub w: u32,
    pub h: u32,
}

#[derive(Default)]
pub struct Swap {
    /// The three colour textures and their allocated size, once the core is loaded.
    pub textures: Option<([glow::Texture; 3], u32, u32)>,
    pub aspect: f32,
    /// Newest finished frame the UI has not taken yet.
    pub ready: Option<Frame>,
    /// Texture the UI shows; the core never writes it.
    pub shown: Option<usize>,
    /// Per texture: signals when the UI's last draw from it is done.
    pub release: [Option<Fence>; 3],
    pub error: Option<String>,
}

pub struct Shared {
    pub swap: Mutex<Swap>,
    pub stop: AtomicBool,
    /// Set by the UI per physical F9 press; the core thread sends JOYPAD_L for one `retro_run`.
    pub card_pulse: AtomicBool,
}

pub struct Settings {
    pub core: PathBuf,
    pub content: CString,
    pub frames: PathBuf,
}

struct Wgl {
    hdc: usize,
    ctx: usize,
}

/// Reads eframe's current WGL context; call on the UI thread while it is current (the app creator).
pub fn spawn(
    cc: &eframe::CreationContext<'_>,
    settings: Settings,
    shared: Arc<Shared>,
) -> Result<JoinHandle<()>, String> {
    let loader = cc
        .get_proc_address
        .clone()
        .ok_or("no GL get_proc_address")?;
    let create = loader(c"wglCreateContextAttribsARB");
    if create.is_null() {
        return Err("no wglCreateContextAttribsARB".into());
    }
    let (hdc, share) = unsafe { (wglGetCurrentDC() as usize, wglGetCurrentContext() as usize) };
    if hdc == 0 || share == 0 {
        return Err("no current WGL context on the UI thread".into());
    }
    let create = unsafe { std::mem::transmute::<*const c_void, CreateContextAttribs>(create) };
    const ATTRIBS: [i32; 7] = [
        0x2091, 3, // WGL_CONTEXT_MAJOR_VERSION_ARB
        0x2092, 3, // WGL_CONTEXT_MINOR_VERSION_ARB
        0x9126, 1, // WGL_CONTEXT_PROFILE_MASK_ARB = CORE
        0,
    ];
    // Created here, where the share context is current: NVIDIA fails a share with a context current on another
    // thread (ERROR_INVALID_OPERATION, run C 2026-12-08). Same pixel format as the window; draws only into its FBO.
    let ctx = unsafe { create(hdc as *mut c_void, share as *mut c_void, ATTRIBS.as_ptr()) };
    if ctx.is_null() {
        return Err(format!(
            "core GL 3.3 core context: {}",
            std::io::Error::last_os_error()
        ));
    }
    let wgl = Wgl {
        hdc,
        ctx: ctx as usize,
    };
    let egui_ctx = cc.egui_ctx.clone();
    std::thread::Builder::new()
        .name("core".into())
        .spawn(move || {
            if let Err(e) = run(&wgl, &settings, &shared, &egui_ctx, loader) {
                retro::log(&format!("ERROR {e}"));
                shared.swap.lock().unwrap_or_else(|e| e.into_inner()).error = Some(e);
                egui_ctx.request_repaint();
            }
        })
        .map_err(|e| e.to_string())
}

fn run(
    wgl: &Wgl,
    settings: &Settings,
    shared: &Shared,
    egui_ctx: &egui::Context,
    loader: Arc<dyn Fn(&std::ffi::CStr) -> *const c_void + Send + Sync>,
) -> Result<(), String> {
    let hdc = wgl.hdc as *mut c_void;
    let ctx = wgl.ctx as *mut c_void;
    if unsafe { wglMakeCurrent(hdc, ctx) } == 0 {
        let e = std::io::Error::last_os_error();
        unsafe { wglDeleteContext(ctx) };
        return Err(format!("core GL context make current: {e}"));
    }
    let gl = unsafe { glow::Context::from_loader_function_cstr(|s| loader(s)) };
    let v = gl.version();
    retro::log(&format!(
        "core GL context {}.{} (shared with the window's)",
        v.major, v.minor
    ));
    retro::GL_VERSION.store(v.major * 100 + v.minor, Ordering::Relaxed);
    retro::set_gl_loader(Box::new(move |s| loader(s)));
    let result = run_core(&gl, settings, shared, egui_ctx);
    unsafe {
        wglMakeCurrent(std::ptr::null_mut(), std::ptr::null_mut());
        wglDeleteContext(ctx);
    }
    result
}

fn run_core(
    gl: &glow::Context,
    settings: &Settings,
    shared: &Shared,
    egui_ctx: &egui::Context,
) -> Result<(), String> {
    let mut frames = frames::FrameLog::create(&settings.frames)
        .map_err(|e| format!("{}: {e}", settings.frames.display()))?;
    let t0 = Instant::now();
    let core = unsafe { retro::Core::load(&settings.core, &settings.content)? };
    retro::log(&format!(
        "retro_load_game took {:.1} s, av {:?}",
        t0.elapsed().as_secs_f64(),
        core.av
    ));
    let rate = if core.av.sample_rate > 1000.0 {
        core.av.sample_rate.round() as u32
    } else {
        44100
    };
    let _audio = match audio::start(rate) {
        Ok(stream) => {
            retro::log(&format!("audio: {rate} Hz stereo"));
            Some(stream)
        }
        Err(e) => {
            retro::log(&format!("audio off: {e}"));
            None
        }
    };
    let fps = if core.av.fps > 1.0 { core.av.fps } else { 60.0 };
    let g = core.av.geometry;
    let (w, h) = (g.max_width.max(640), g.max_height.max(480));
    let target = unsafe { Target::new(gl, w, h)? };
    retro::FBO.store(target.fbo.0.get() as usize, Ordering::Relaxed);
    {
        let mut swap = shared.swap.lock().unwrap_or_else(|e| e.into_inner());
        swap.textures = Some((target.tex, w, h));
        swap.aspect = g.aspect_ratio;
    }
    retro::context_reset();

    let period = Duration::from_secs_f64(1.0 / fps);
    let mut next = Instant::now();
    let mut next_summary = next + Duration::from_secs(60);
    audio::summary(1.0);
    let mut card_down = false;
    while !shared.stop.load(Ordering::Relaxed) && !retro::SHUTDOWN.load(Ordering::Relaxed) {
        let now = Instant::now();
        if now < next {
            std::thread::sleep(next - now);
        }
        let now = Instant::now();
        if now > next + period * 3 {
            next = now; // after a stall run on, never catch up
        }
        next += period;

        let idx = pick_and_attach(gl, shared, &target);
        // One JOYPAD_L frame per pulse, then one frame up, so the core sees a clean edge per press.
        let card = !card_down && shared.card_pulse.swap(false, Ordering::Relaxed);
        card_down = card;
        retro::CARD.store(card, Ordering::Relaxed);
        if card {
            retro::log("card: F9 pulse sent (JOYPAD_L for one frame)");
        }
        core.run();
        let dup = retro::FRAME_DUP.load(Ordering::Relaxed);
        if !dup {
            let fence = unsafe { gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0)? };
            unsafe { gl.flush() };
            let frame = Frame {
                idx,
                fence: Fence(fence),
                w: retro::FRAME_W.load(Ordering::Relaxed),
                h: retro::FRAME_H.load(Ordering::Relaxed),
            };
            let old = shared
                .swap
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ready
                .replace(frame);
            if let Some(old) = old {
                unsafe { gl.delete_sync(old.fence.0) };
            }
            egui_ctx.request_repaint();
        }
        frames.record(now, dup);
        if now >= next_summary {
            next_summary = now + Duration::from_secs(60);
            retro::log(&format!("frames: {}", frames.summary()));
            retro::log(&audio::summary(60.0));
        }
    }
    core.shutdown();
    let mut swap = shared.swap.lock().unwrap_or_else(|e| e.into_inner());
    for fence in swap
        .ready
        .take()
        .map(|f| f.fence)
        .into_iter()
        .chain(swap.release.iter_mut().filter_map(Option::take))
    {
        unsafe { gl.delete_sync(fence.0) };
    }
    swap.textures = None;
    drop(swap);
    unsafe { target.delete(gl) };
    frames.finish();
    retro::log(&format!("core thread exit, frames: {}", frames.summary()));
    if retro::SHUTDOWN.load(Ordering::Relaxed) {
        egui_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    Ok(())
}

/// Picks the texture that is neither shown nor offered (with a dup frame the core may draw nothing, so the last
/// pick is kept while it is still free), waits for the UI to be done with it, and attaches it to the FBO.
fn pick_and_attach(gl: &glow::Context, shared: &Shared, target: &Target) -> usize {
    let (idx, release) = {
        let mut swap = shared.swap.lock().unwrap_or_else(|e| e.into_inner());
        let busy = [swap.shown, swap.ready.as_ref().map(|f| f.idx)];
        let idx = (0..3).find(|i| !busy.contains(&Some(*i))).unwrap_or(0);
        (idx, swap.release[idx].take())
    };
    unsafe {
        if let Some(f) = release {
            if gl.client_wait_sync(f.0, glow::SYNC_FLUSH_COMMANDS_BIT, 100_000_000)
                == glow::TIMEOUT_EXPIRED
            {
                retro::log("display fence wait timed out (100 ms)");
            }
            gl.delete_sync(f.0);
        }
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(target.tex[idx]),
            0,
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    }
    idx
}

/// Three colour textures, one depth-stencil renderbuffer and the FBO the core renders into.
struct Target {
    fbo: glow::Framebuffer,
    tex: [glow::Texture; 3],
    depth: glow::Renderbuffer,
}

impl Target {
    unsafe fn new(gl: &glow::Context, w: u32, h: u32) -> Result<Self, String> {
        unsafe {
            let mut tex = Vec::new();
            for _ in 0..3 {
                let t = gl.create_texture()?;
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    w as i32,
                    h as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                for (p, v) in [
                    (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
                }
                tex.push(t);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            let tex: [glow::Texture; 3] = tex.try_into().map_err(|_| "texture count")?;
            let depth = gl.create_renderbuffer()?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::DEPTH24_STENCIL8,
                w as i32,
                h as i32,
            );
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            let fbo = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(tex[0]),
                0,
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_STENCIL_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            retro::log(&format!(
                "render target 3 x {w}x{h} fbo={} status={status:#x}",
                fbo.0
            ));
            if status != glow::FRAMEBUFFER_COMPLETE {
                return Err(format!("framebuffer incomplete: {status:#x}"));
            }
            Ok(Self { fbo, tex, depth })
        }
    }

    /// Leaves the textures alone: the UI may still be drawing one, and egui's painter owns them once registered and
    /// deletes them after `on_exit`. Never registered (exit before the first frame), they go with the GL contexts.
    unsafe fn delete(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.fbo);
            gl.delete_renderbuffer(self.depth);
        }
    }
}

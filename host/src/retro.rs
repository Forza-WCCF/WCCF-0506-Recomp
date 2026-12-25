//! Minimal libretro frontend: the environment callback, the other core callbacks and the core's entry points.
//! libretro callbacks carry no user pointer, so the frontend state lives in statics.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::floats;

pub const ENV_SET_ROTATION: u32 = 1;
pub const ENV_GET_CAN_DUPE: u32 = 3;
pub const ENV_SET_MESSAGE: u32 = 6;
pub const ENV_SHUTDOWN: u32 = 7;
pub const ENV_SET_PERFORMANCE_LEVEL: u32 = 8;
pub const ENV_GET_SYSTEM_DIRECTORY: u32 = 9;
pub const ENV_SET_PIXEL_FORMAT: u32 = 10;
pub const ENV_SET_INPUT_DESCRIPTORS: u32 = 11;
pub const ENV_SET_HW_RENDER: u32 = 14;
pub const ENV_GET_VARIABLE: u32 = 15;
pub const ENV_SET_VARIABLES: u32 = 16;
pub const ENV_GET_VARIABLE_UPDATE: u32 = 17;
pub const ENV_GET_LOG_INTERFACE: u32 = 27;
pub const ENV_GET_SAVE_DIRECTORY: u32 = 31;
pub const ENV_SET_SYSTEM_AV_INFO: u32 = 32;
pub const ENV_SET_CONTROLLER_INFO: u32 = 35;
pub const ENV_SET_GEOMETRY: u32 = 37;
pub const ENV_GET_FASTFORWARDING: u32 = 49 | 0x10000;
pub const ENV_GET_PREFERRED_HW_RENDER: u32 = 56;

pub const HW_OPENGL: u32 = 1;
pub const HW_OPENGL_CORE: u32 = 3;
#[cfg(test)]
const HW_DIRECT3D: u32 = 7;

pub const DEVICE_JOYPAD: u32 = 1;
pub const JOYPAD_B: u32 = 0;
pub const JOYPAD_Y: u32 = 1;
pub const JOYPAD_START: u32 = 3;
pub const JOYPAD_UP: u32 = 4;
pub const JOYPAD_DOWN: u32 = 5;
pub const JOYPAD_LEFT: u32 = 6;
pub const JOYPAD_RIGHT: u32 = 7;
pub const JOYPAD_A: u32 = 8;
pub const JOYPAD_X: u32 = 9;
pub const JOYPAD_L: u32 = 10;
const JOYPAD_MASK: u32 = 256;

/// `struct retro_hw_render_callback` (libretro.h).
#[repr(C)]
#[derive(Default)]
pub struct HwRenderCallback {
    pub context_type: u32,
    pub context_reset: Option<unsafe extern "C" fn()>,
    pub get_current_framebuffer: Option<unsafe extern "C" fn() -> usize>,
    pub get_proc_address: Option<unsafe extern "C" fn(*const c_char) -> *const c_void>,
    pub depth: bool,
    pub stencil: bool,
    pub bottom_left_origin: bool,
    pub version_major: u32,
    pub version_minor: u32,
    pub cache_context: bool,
    pub context_destroy: Option<unsafe extern "C" fn()>,
    pub debug_context: bool,
}

#[repr(C)]
pub struct Variable {
    pub key: *const c_char,
    pub value: *const c_char,
}

#[repr(C)]
struct Message {
    msg: *const c_char,
    frames: u32,
}

/// `struct retro_log_callback`; see [`core_log`] for why the function is not variadic here.
#[repr(C)]
struct LogCallback {
    log: unsafe extern "C" fn(u32, *const c_char, *const c_char),
}

#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
pub struct GameGeometry {
    pub base_width: u32,
    pub base_height: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub aspect_ratio: f32,
}

#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
pub struct SystemAvInfo {
    pub geometry: GameGeometry,
    pub fps: f64,
    pub sample_rate: f64,
}

#[repr(C)]
struct GameInfo {
    path: *const c_char,
    data: *const c_void,
    size: usize,
    meta: *const c_char,
}

pub struct Config {
    pub system_dir: CString,
    pub save_dir: CString,
    pub options: HashMap<String, CString>,
}

pub type ProcLoader = Box<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

struct HwCallbacks {
    reset: Option<unsafe extern "C" fn()>,
    destroy: Option<unsafe extern "C" fn()>,
}

static CONFIG: OnceLock<Config> = OnceLock::new();
static GL_LOADER: OnceLock<ProcLoader> = OnceLock::new();
/// Host GL context version as major * 100 + minor; 0 until main sets it.
pub static GL_VERSION: AtomicU32 = AtomicU32::new(0);
pub static FBO: AtomicUsize = AtomicUsize::new(0);
static HW: Mutex<Option<HwCallbacks>> = Mutex::new(None);
/// Joypad bits (1 << RETRO_DEVICE_ID_JOYPAD_*) of port 0.
pub static KEYS: AtomicU32 = AtomicU32::new(0);
/// JOYPAD_L (card insert) of port 0, set by the core thread for one `retro_run` per F9 press.
pub static CARD: AtomicBool = AtomicBool::new(false);
pub static SHUTDOWN: AtomicBool = AtomicBool::new(false);
/// Size of the last frame the core presented; `FRAME_DUP` tells whether the last video call was a dupe.
pub static FRAME_W: AtomicU32 = AtomicU32::new(0);
pub static FRAME_H: AtomicU32 = AtomicU32::new(0);
pub static FRAME_DUP: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<Option<(File, Option<Instant>)>> = Mutex::new(None);
static UNHANDLED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub fn configure(config: Config) {
    let _ = CONFIG.set(config);
}

pub fn set_gl_loader(loader: ProcLoader) {
    let _ = GL_LOADER.set(loader);
}

pub fn open_log(path: &Path) -> std::io::Result<()> {
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((File::create(path)?, Some(Instant::now())));
    Ok(())
}

/// One line in the host log: seconds since start, then `msg`.
pub fn log(msg: &str) {
    let mut guard = LOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((file, start)) = guard.as_mut() {
        let t = start.map_or(0.0, |s| s.elapsed().as_secs_f64());
        let _ = writeln!(file, "{t:10.3} {}", msg.trim_end());
    }
}

/// Core options the host sets unless `WCCF_CORE_OPTIONS` overrides them: threaded rendering lets the emu thread
/// free-run (one game draw per `retro_run`, 2-3x speed); vblank pacing keeps it at the game's own rate.
pub const DEFAULT_CORE_OPTIONS: &str =
    "reicast_threaded_rendering=disabled;reicast_vblank_pacing=enabled";

/// The default options, then `env` (`WCCF_CORE_OPTIONS`) on top.
pub fn core_options(env: &str) -> HashMap<String, CString> {
    let mut options = parse_options(DEFAULT_CORE_OPTIONS);
    options.extend(parse_options(env));
    options
}

/// `k=v;k=v` -> core option map.
pub fn parse_options(s: &str) -> HashMap<String, CString> {
    s.split(';')
        .filter_map(|kv| kv.split_once('='))
        .filter_map(|(k, v)| Some((k.trim().to_owned(), CString::new(v.trim()).ok()?)))
        .collect()
}

/// shortcut: the core logs through `retro_log_printf_t`, a C variadic. Under the Win64 ABI a variadic call passes
/// its first arguments like a plain call, so this reads the one argument of Flycast's `"%s"` calls and writes any
/// other format unformatted; replace it with a C shim around vsnprintf if a core needs real formatting.
unsafe extern "C" fn core_log(level: u32, fmt: *const c_char, arg0: *const c_char) {
    if level == 0 || fmt.is_null() {
        return; // RETRO_LOG_DEBUG: Flycast's libretro log manager sends everything at debug verbosity
    }
    let fmt = unsafe { CStr::from_ptr(fmt) }.to_string_lossy();
    if fmt == "%s" && !arg0.is_null() {
        log(&unsafe { CStr::from_ptr(arg0) }.to_string_lossy());
    } else {
        log(&format!("(unformatted) {fmt}"));
    }
}

unsafe extern "C" fn current_framebuffer() -> usize {
    FBO.load(Ordering::Relaxed)
}

unsafe extern "C" fn proc_address(sym: *const c_char) -> *const c_void {
    match GL_LOADER.get() {
        Some(load) if !sym.is_null() => load(unsafe { CStr::from_ptr(sym) }),
        _ => std::ptr::null(),
    }
}

fn set_hw_render(hw: &mut HwRenderCallback) -> bool {
    let have = GL_VERSION.load(Ordering::Relaxed);
    let want = hw.version_major * 100 + hw.version_minor;
    let ok = matches!(hw.context_type, HW_OPENGL | HW_OPENGL_CORE) && have != 0 && have >= want;
    log(&format!(
        "SET_HW_RENDER type={} version={}.{} host={}.{} -> {ok}",
        hw.context_type,
        hw.version_major,
        hw.version_minor,
        have / 100,
        have % 100
    ));
    if ok {
        hw.get_current_framebuffer = Some(current_framebuffer);
        hw.get_proc_address = Some(proc_address);
        *HW.lock().unwrap_or_else(|e| e.into_inner()) = Some(HwCallbacks {
            reset: hw.context_reset,
            destroy: hw.context_destroy,
        });
    }
    ok
}

/// `retro_environment_t`.
///
/// # Safety
/// `data` must point to the type libretro.h documents for `cmd`.
pub unsafe extern "C" fn environment(cmd: u32, data: *mut c_void) -> bool {
    let config = CONFIG.get();
    unsafe {
        match cmd {
            ENV_GET_CAN_DUPE => {
                *data.cast::<bool>() = true;
                true
            }
            ENV_SET_ROTATION
            | ENV_SET_PERFORMANCE_LEVEL
            | ENV_SET_PIXEL_FORMAT
            | ENV_SET_INPUT_DESCRIPTORS
            | ENV_SET_VARIABLES
            | ENV_SET_CONTROLLER_INFO => true,
            ENV_SET_SYSTEM_AV_INFO | ENV_SET_GEOMETRY => {
                // shortcut: the FBO keeps the size of the first av info; resize it if a core grows max_width
                log(&format!("env {cmd}: av info / geometry change ignored"));
                true
            }
            ENV_SET_MESSAGE => {
                let m = &*data.cast::<Message>();
                if !m.msg.is_null() {
                    log(&format!(
                        "core message: {}",
                        CStr::from_ptr(m.msg).to_string_lossy()
                    ));
                }
                true
            }
            ENV_SHUTDOWN => {
                SHUTDOWN.store(true, Ordering::Relaxed);
                true
            }
            ENV_GET_SYSTEM_DIRECTORY | ENV_GET_SAVE_DIRECTORY => match config {
                Some(c) => {
                    let dir = if cmd == ENV_GET_SYSTEM_DIRECTORY {
                        &c.system_dir
                    } else {
                        &c.save_dir
                    };
                    *data.cast::<*const c_char>() = dir.as_ptr();
                    true
                }
                None => false,
            },
            ENV_GET_LOG_INTERFACE => {
                *data.cast::<LogCallback>() = LogCallback { log: core_log };
                true
            }
            ENV_GET_VARIABLE => {
                let var = &mut *data.cast::<Variable>();
                let value = (!var.key.is_null())
                    .then(|| config?.options.get(CStr::from_ptr(var.key).to_str().ok()?))
                    .flatten();
                var.value = value.map_or(std::ptr::null(), |v| v.as_ptr());
                value.is_some()
            }
            ENV_GET_VARIABLE_UPDATE | ENV_GET_FASTFORWARDING => {
                *data.cast::<bool>() = false;
                true
            }
            ENV_GET_PREFERRED_HW_RENDER => {
                *data.cast::<u32>() = HW_OPENGL_CORE;
                true
            }
            ENV_SET_HW_RENDER => set_hw_render(&mut *data.cast::<HwRenderCallback>()),
            _ => {
                let mut seen = UNHANDLED.lock().unwrap_or_else(|e| e.into_inner());
                if !seen.contains(&cmd) {
                    seen.push(cmd);
                    log(&format!("env cmd {cmd:#x} not handled"));
                }
                false
            }
        }
    }
}

unsafe extern "C" fn video_refresh(data: *const c_void, width: u32, height: u32, _pitch: usize) {
    // RETRO_HW_FRAME_BUFFER_VALID is (void*)-1; NULL is a dupe.
    let dup = data.is_null();
    FRAME_DUP.store(dup, Ordering::Relaxed);
    if !dup {
        FRAME_W.store(width, Ordering::Relaxed);
        FRAME_H.store(height, Ordering::Relaxed);
    }
}

unsafe extern "C" fn audio_sample(l: i16, r: i16) {
    crate::audio::push(&[l, r]);
}

unsafe extern "C" fn audio_batch(data: *const i16, frames: usize) -> usize {
    if !data.is_null() {
        crate::audio::push(unsafe { std::slice::from_raw_parts(data, frames * 2) });
    }
    frames
}

unsafe extern "C" fn input_poll() {}

unsafe extern "C" fn input_state(port: u32, device: u32, index: u32, id: u32) -> i16 {
    if port != 0 || device != DEVICE_JOYPAD || index != 0 {
        return 0;
    }
    let keys = KEYS.load(Ordering::Relaxed) | u32::from(CARD.load(Ordering::Relaxed)) << JOYPAD_L;
    match id {
        JOYPAD_MASK => (keys & 0xffff) as i16,
        0..16 => ((keys >> id) & 1) as i16,
        _ => 0,
    }
}

/// Calls the core's `context_reset` (after the FBO exists, with the GL context current).
pub fn context_reset() {
    let reset = HW
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|h| h.reset);
    if let Some(reset) = reset {
        floats::call(|| unsafe { reset() });
    }
}

pub fn context_destroy() {
    let destroy = HW
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|h| h.destroy);
    if let Some(destroy) = destroy {
        floats::call(|| unsafe { destroy() });
    }
}

pub struct Core {
    _lib: libloading::Library,
    run: unsafe extern "C" fn(),
    unload_game: unsafe extern "C" fn(),
    deinit: unsafe extern "C" fn(),
    pub av: SystemAvInfo,
}

impl Core {
    /// Loads the core DLL, wires the callbacks and loads `content` (a full path; Flycast needs no data copy).
    ///
    /// # Safety
    /// Runs the core's initialisers; the GL context must be current and [`configure`] called first.
    pub unsafe fn load(dll: &Path, content: &CStr) -> Result<Self, String> {
        unsafe {
            let lib = libloading::Library::new(dll)
                .map_err(|e| format!("load {}: {e}", dll.display()))?;
            macro_rules! sym {
                ($name:literal, $ty:ty) => {
                    *lib.get::<$ty>($name)
                        .map_err(|e| format!("{}: {e}", String::from_utf8_lossy($name)))?
                };
            }
            let api_version = sym!(b"retro_api_version", unsafe extern "C" fn() -> u32);
            let set_environment = sym!(
                b"retro_set_environment",
                unsafe extern "C" fn(unsafe extern "C" fn(u32, *mut c_void) -> bool)
            );
            let set_video = sym!(
                b"retro_set_video_refresh",
                unsafe extern "C" fn(unsafe extern "C" fn(*const c_void, u32, u32, usize))
            );
            let set_audio = sym!(
                b"retro_set_audio_sample",
                unsafe extern "C" fn(unsafe extern "C" fn(i16, i16))
            );
            let set_audio_batch = sym!(
                b"retro_set_audio_sample_batch",
                unsafe extern "C" fn(unsafe extern "C" fn(*const i16, usize) -> usize)
            );
            let set_poll = sym!(
                b"retro_set_input_poll",
                unsafe extern "C" fn(unsafe extern "C" fn())
            );
            let set_state = sym!(
                b"retro_set_input_state",
                unsafe extern "C" fn(unsafe extern "C" fn(u32, u32, u32, u32) -> i16)
            );
            let init = sym!(b"retro_init", unsafe extern "C" fn());
            let load_game = sym!(
                b"retro_load_game",
                unsafe extern "C" fn(*const GameInfo) -> bool
            );
            let get_av = sym!(
                b"retro_get_system_av_info",
                unsafe extern "C" fn(*mut SystemAvInfo)
            );
            let run = sym!(b"retro_run", unsafe extern "C" fn());
            let unload_game = sym!(b"retro_unload_game", unsafe extern "C" fn());
            let deinit = sym!(b"retro_deinit", unsafe extern "C" fn());

            let v = api_version();
            if v != 1 {
                return Err(format!("libretro API version {v}, expected 1"));
            }
            set_environment(environment);
            set_video(video_refresh);
            set_audio(audio_sample);
            set_audio_batch(audio_batch);
            set_poll(input_poll);
            set_state(input_state);
            floats::call(|| init());
            let info = GameInfo {
                path: content.as_ptr(),
                data: std::ptr::null(),
                size: 0,
                meta: std::ptr::null(),
            };
            if !floats::call(|| load_game(&info)) {
                floats::call(|| deinit());
                return Err("retro_load_game failed (see the host log)".into());
            }
            let mut av = SystemAvInfo::default();
            floats::call(|| get_av(&mut av));
            Ok(Self {
                _lib: lib,
                run,
                unload_game,
                deinit,
                av,
            })
        }
    }

    pub fn run(&self) {
        floats::call(|| unsafe { (self.run)() })
    }

    /// Unloads the game, lets the core free its GL objects, then deinitialises it.
    pub fn shutdown(&self) {
        floats::call(|| unsafe { (self.unload_game)() });
        context_destroy();
        floats::call(|| unsafe { (self.deinit)() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn noop() {}

    #[test]
    fn env_cb_hw_render() {
        configure(Config {
            system_dir: c"sys".into(),
            save_dir: c"save".into(),
            options: parse_options(
                "reicast_threaded_rendering=enabled; reicast_internal_resolution=1280x960",
            ),
        });
        let call = |cmd, data: *mut c_void| unsafe { environment(cmd, data) };

        // Preferred context: GL core.
        let mut preferred = 0u32;
        assert!(call(
            ENV_GET_PREFERRED_HW_RENDER,
            (&raw mut preferred).cast()
        ));
        assert_eq!(preferred, HW_OPENGL_CORE);

        // SET_HW_RENDER: a GL core 3.2 request on a 3.3 host is accepted and gets both callbacks.
        GL_VERSION.store(303, Ordering::Relaxed);
        let mut hw = HwRenderCallback {
            context_type: HW_OPENGL_CORE,
            version_major: 3,
            version_minor: 2,
            context_reset: Some(noop),
            ..Default::default()
        };
        assert!(call(ENV_SET_HW_RENDER, (&raw mut hw).cast()));
        FBO.store(7, Ordering::Relaxed);
        assert_eq!(
            unsafe { hw.get_current_framebuffer.expect("framebuffer cb")() },
            7
        );
        assert!(hw.get_proc_address.is_some());
        context_reset(); // calls `noop` through the stored pointer

        // 4.3 (Flycast's OIT renderer) on a 3.3 host and D3D11 are refused.
        let mut oit = HwRenderCallback {
            context_type: HW_OPENGL_CORE,
            version_major: 4,
            version_minor: 3,
            ..Default::default()
        };
        assert!(!call(ENV_SET_HW_RENDER, (&raw mut oit).cast()));
        assert!(oit.get_current_framebuffer.is_none());
        let mut d3d = HwRenderCallback {
            context_type: HW_DIRECT3D,
            version_major: 11,
            ..Default::default()
        };
        assert!(!call(ENV_SET_HW_RENDER, (&raw mut d3d).cast()));
        GL_VERSION.store(406, Ordering::Relaxed);
        assert!(call(ENV_SET_HW_RENDER, (&raw mut oit).cast()));

        // GET_VARIABLE: a configured key answers its value, an unknown key answers false and NULL.
        let mut var = Variable {
            key: c"reicast_internal_resolution".as_ptr(),
            value: std::ptr::null(),
        };
        assert!(call(ENV_GET_VARIABLE, (&raw mut var).cast()));
        assert_eq!(unsafe { CStr::from_ptr(var.value) }, c"1280x960");
        let mut var = Variable {
            key: c"reicast_unknown".as_ptr(),
            value: c"stale".as_ptr(),
        };
        assert!(!call(ENV_GET_VARIABLE, (&raw mut var).cast()));
        assert!(var.value.is_null());

        // Directories come from the config.
        let mut dir: *const c_char = std::ptr::null();
        assert!(call(ENV_GET_SYSTEM_DIRECTORY, (&raw mut dir).cast()));
        assert_eq!(unsafe { CStr::from_ptr(dir) }, c"sys");
    }

    #[test]
    fn default_core_options() {
        let o = core_options("");
        assert_eq!(o["reicast_threaded_rendering"].as_c_str(), c"disabled");
        assert_eq!(o["reicast_vblank_pacing"].as_c_str(), c"enabled");
        let o =
            core_options("reicast_threaded_rendering=enabled;reicast_internal_resolution=1280x960");
        assert_eq!(o["reicast_threaded_rendering"].as_c_str(), c"enabled");
        assert_eq!(o["reicast_vblank_pacing"].as_c_str(), c"enabled");
        assert_eq!(o.len(), 3);
    }

    #[test]
    fn info_level_core_lines_reach_the_log() {
        // Flycast's LogManager sends LINFO as RETRO_LOG_INFO through a "%s" format (shell/libretro/LogManager.cpp),
        // so the host must write it; level 0 (RETRO_LOG_DEBUG) is the only one dropped.
        let path = std::env::temp_dir().join(format!("wccf-host-info-{}.log", std::process::id()));
        open_log(&path).expect("open the test log");
        unsafe { core_log(1, c"%s".as_ptr(), c"Card inserted".as_ptr()) };
        unsafe { core_log(0, c"%s".as_ptr(), c"debug line".as_ptr()) };
        let text = std::fs::read_to_string(&path).expect("read the test log");
        *LOG.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let _ = std::fs::remove_file(&path);
        assert!(text.contains("Card inserted"), "log: {text:?}");
        assert!(!text.contains("debug line"), "log: {text:?}");
    }

    #[test]
    fn input_state_maps_keys() {
        KEYS.store(1 << JOYPAD_L, Ordering::Relaxed);
        assert_eq!(unsafe { input_state(0, DEVICE_JOYPAD, 0, JOYPAD_L) }, 1);
        assert_eq!(unsafe { input_state(0, DEVICE_JOYPAD, 0, JOYPAD_START) }, 0);
        assert_eq!(unsafe { input_state(1, DEVICE_JOYPAD, 0, JOYPAD_L) }, 0);
    }
}

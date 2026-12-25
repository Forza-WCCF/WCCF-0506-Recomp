//! Phase 2 spike / Flycast oracle harness: Flycast's libretro core runs on its own thread and GL context (shared with
//! eframe's), paced by the wall clock; the newest frame is shown as one egui image in one window.
//!
//! wccf-host --core <flycast_libretro.dll> --content <wccf420e.zip> [--system <dir>] [--save <dir>]
//!           [--log <file>] [--frames <file>]
//! Environment: WCCF_SERVER and WCCF_NODE (read by the patched core; WCCF_SERVER is required), WCCF_CORE_OPTIONS
//! (`key=value;key=value` answered to GET_VARIABLE, on top of `retro::DEFAULT_CORE_OPTIONS`).

mod audio;
mod card;
mod core_thread;
mod floats;
mod frames;
mod retro;

use std::ffi::CString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use eframe::egui::{self, Color32, Key, Rect, pos2, vec2};
use eframe::glow::{self, HasContext};

struct Args {
    core: PathBuf,
    content: PathBuf,
    system: Option<PathBuf>,
    save: Option<PathBuf>,
    log: PathBuf,
    frames: PathBuf,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        core: PathBuf::new(),
        content: PathBuf::new(),
        system: None,
        save: None,
        log: "wccf-host.log".into(),
        frames: "wccf-host-frames.tsv".into(),
    };
    let mut it = std::env::args_os().skip(1);
    while let Some(flag) = it.next() {
        let value = PathBuf::from(
            it.next()
                .ok_or_else(|| format!("{} needs a value", flag.to_string_lossy()))?,
        );
        match flag.to_str() {
            Some("--core") => a.core = value,
            Some("--content") => a.content = value,
            Some("--system") => a.system = Some(value),
            Some("--save") => a.save = Some(value),
            Some("--log") => a.log = value,
            Some("--frames") => a.frames = value,
            _ => return Err(format!("unknown argument {}", flag.to_string_lossy())),
        }
    }
    if a.core.as_os_str().is_empty() || a.content.as_os_str().is_empty() {
        return Err("usage: wccf-host --core <dll> --content <zip> [--system <dir>] [--save <dir>] [--log <file>] [--frames <file>]".into());
    }
    Ok(a)
}

fn cstring(p: &std::path::Path) -> CString {
    CString::new(p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// RetroPad bit for each key of the September keyboard mapping (Return START, X/C/S/D, arrows); F9 (card) goes
/// through `card::CardKey`.
const KEYMAP: [(Key, u32); 9] = [
    (Key::Enter, retro::JOYPAD_START),
    (Key::X, retro::JOYPAD_B),
    (Key::C, retro::JOYPAD_A),
    (Key::S, retro::JOYPAD_Y),
    (Key::D, retro::JOYPAD_X),
    (Key::ArrowUp, retro::JOYPAD_UP),
    (Key::ArrowDown, retro::JOYPAD_DOWN),
    (Key::ArrowLeft, retro::JOYPAD_LEFT),
    (Key::ArrowRight, retro::JOYPAD_RIGHT),
];

struct Spike {
    gl: Arc<glow::Context>,
    shared: Arc<core_thread::Shared>,
    thread: Option<JoinHandle<()>>,
    tex_ids: Option<[egui::TextureId; 3]>,
    frame_wh: (u32, u32),
    card: card::CardKey,
    minimized: bool,
    error: Option<String>,
}

impl Spike {
    fn new(cc: &eframe::CreationContext<'_>, args: &Args) -> Result<Self, String> {
        let gl = cc
            .gl
            .clone()
            .ok_or("no glow context (eframe must run the glow renderer)")?;
        let shared = Arc::new(core_thread::Shared {
            swap: Default::default(),
            stop: AtomicBool::new(false),
            card_pulse: AtomicBool::new(false),
        });
        let mut spike = Self {
            gl,
            shared,
            thread: None,
            tex_ids: None,
            frame_wh: (0, 0),
            card: Default::default(),
            minimized: false,
            error: None,
        };
        match spike.start(cc, args) {
            Ok(t) => spike.thread = Some(t),
            Err(e) => {
                retro::log(&format!("ERROR {e}"));
                spike.error = Some(e);
            }
        }
        Ok(spike)
    }

    fn start(
        &self,
        cc: &eframe::CreationContext<'_>,
        args: &Args,
    ) -> Result<JoinHandle<()>, String> {
        let gl = &self.gl;
        let v = gl.version();
        let (renderer, version) = unsafe {
            (
                gl.get_parameter_string(glow::RENDERER),
                gl.get_parameter_string(glow::VERSION),
            )
        };
        retro::log(&format!(
            "host GL {}.{} es={} renderer={renderer} version={version}",
            v.major, v.minor, v.is_embedded
        ));
        if v.is_embedded || v.major * 100 + v.minor < 303 {
            return Err(format!("needs desktop OpenGL 3.3 or newer, got {version}"));
        }
        if std::env::var_os("WCCF_SERVER").is_none() {
            // Without it the game connects to the cabinet LAN's server address (SPIKE-ROUTE.md risk 5).
            return Err("WCCF_SERVER is not set: refusing to start the game".into());
        }
        let content_dir = args.content.parent().map(PathBuf::from).unwrap_or_default();
        retro::configure(retro::Config {
            system_dir: cstring(args.system.as_deref().unwrap_or(&content_dir)),
            save_dir: cstring(args.save.as_deref().unwrap_or(&content_dir)),
            options: retro::core_options(&std::env::var("WCCF_CORE_OPTIONS").unwrap_or_default()),
        });
        retro::log(&format!(
            "WCCF_SERVER={:?} WCCF_NODE={:?}",
            std::env::var("WCCF_SERVER").ok(),
            std::env::var("WCCF_NODE").ok()
        ));
        let settings = core_thread::Settings {
            core: args.core.clone(),
            content: cstring(&args.content),
            frames: args.frames.clone(),
        };
        core_thread::spawn(cc, settings, self.shared.clone())
    }

    /// Keys for the core: held keys from egui's state, F9 as one pulse per physical press.
    fn input(&mut self, ctx: &egui::Context) {
        let (keys, presses) = ctx.input(|i| {
            let keys = KEYMAP
                .iter()
                .filter(|(k, _)| i.key_down(*k))
                .fold(0, |m, (_, b)| m | 1 << b);
            let presses = i
                .events
                .iter()
                .filter(|e| match e {
                    egui::Event::Key {
                        key: Key::F9,
                        pressed,
                        repeat,
                        ..
                    } => self.card.event(*pressed, *repeat, i.time),
                    egui::Event::WindowFocused(false) => self.card.event(false, false, i.time),
                    _ => false,
                })
                .count();
            (keys, presses)
        });
        retro::KEYS.store(keys, Ordering::Relaxed);
        if presses > 0 {
            retro::log(&format!(
                "card: F9 press -> 1 pulse ({presses} press events this pass)"
            ));
            self.shared.card_pulse.store(true, Ordering::Relaxed);
        }
    }

    /// Takes the newest finished frame from the core thread; hands the one it stops showing back with a fence that
    /// covers this context's earlier draws from it.
    fn take_frame(&mut self) {
        let mut swap = self.shared.swap.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = &swap.error {
            self.error.get_or_insert_with(|| e.clone());
        }
        let Some(f) = swap.ready.take() else { return };
        let gl = &self.gl;
        unsafe {
            gl.wait_sync(f.fence.0, 0, glow::TIMEOUT_IGNORED);
            gl.delete_sync(f.fence.0);
            if let Some(old) = swap.shown.filter(|&o| o != f.idx)
                && let Ok(fence) = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0)
                && let Some(prev) = swap.release[old].replace(core_thread::Fence(fence))
            {
                gl.delete_sync(prev.0);
            }
        }
        swap.shown = Some(f.idx);
        self.frame_wh = (f.w, f.h);
    }
}

impl eframe::App for Spike {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if minimized != self.minimized {
            self.minimized = minimized;
            retro::log(if minimized {
                "window minimized (core keeps running)"
            } else {
                "window restored"
            });
            if minimized {
                retro::KEYS.store(0, Ordering::Relaxed);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.input(&ctx);
        self.take_frame();
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        if let Some(e) = &self.error {
            ui.painter().text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                e,
                egui::FontId::proportional(18.0),
                Color32::LIGHT_RED,
            );
            return;
        }
        let (textures, tw, th, aspect, shown) = {
            let swap = self.shared.swap.lock().unwrap_or_else(|e| e.into_inner());
            let Some((textures, tw, th)) = swap.textures else {
                return;
            };
            (textures, tw, th, swap.aspect, swap.shown)
        };
        let ids = *self
            .tex_ids
            .get_or_insert_with(|| textures.map(|t| frame.register_native_glow_texture(t)));
        let (w, h) = self.frame_wh;
        let Some(shown) = shown.filter(|_| w > 0 && h > 0) else {
            return;
        };
        let aspect = if aspect > 0.0 {
            aspect
        } else {
            w as f32 / h as f32
        };
        let size = if area.width() / area.height() > aspect {
            vec2(area.height() * aspect, area.height())
        } else {
            vec2(area.width(), area.width() / aspect)
        };
        let rect = Rect::from_center_size(area.center(), size);
        // GL rows start at the bottom: v runs from the frame's top row (h / H) down to 0.
        let uv = Rect::from_min_max(
            pos2(0.0, h as f32 / th as f32),
            pos2(w as f32 / tw as f32, 0.0),
        );
        ui.painter().image(ids[shown], rect, uv, Color32::WHITE);
    }

    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        retro::log("exit");
    }
}

fn main() -> eframe::Result {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = retro::open_log(&args.log) {
        eprintln!("{}: {e}", args.log.display());
        std::process::exit(2);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("wccf-host (phase 2 spike)")
            .with_inner_size([1280.0, 960.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "wccf-host",
        options,
        Box::new(move |cc| Ok(Box::new(Spike::new(cc, &args)?))),
    )
}

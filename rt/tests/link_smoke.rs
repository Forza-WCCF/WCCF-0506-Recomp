// SPDX-License-Identifier: GPL-2.0-only
//! Gemini review 2 C1: rt-core, rt-pvr and rt-aica link into one binary and initialise side by side.
//! Before the shared shim rt-core, rt-pvr and rt-aica each defined `settings`, and rt-pvr and rt-aica
//! each defined `asic_RaiseInterrupt`, so this test failed to link (LNK2005 on those two symbols).
//! It also checks that no library's init overwrites another's `settings` fields (review deepseek A3).
//! Its own process: it owns the three inits.
use std::ffi::{CStr, c_char, c_void};
use wccf_rt as rt;

#[repr(C)]
struct RtPvrConfig {
    vram: *mut u8,
    vram_size: usize,
    regs: *mut u8,
    irq: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    user: *mut c_void,
    prim_restart: i32,
}

#[repr(C)]
struct RtAicaConfig {
    sound_ram: *mut u8,
    sound_ram_size: u32,
    irq: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    samples: Option<unsafe extern "C" fn(*mut c_void, *const i16, u32)>,
    user: *mut c_void,
}

/// The first fields of rt-shim's `settings_t` (`rt-shim/include/rt_shim_settings.h`, `platform`).
#[repr(C)]
struct Platform {
    system: i32,
    ram_size: u32,
    ram_mask: u32,
    vram_size: u32,
    vram_mask: u32,
    aram_size: u32,
    aram_mask: u32,
}

unsafe extern "C" {
    /// `settings_t settings;` in rt-shim/src/rt_shim.cpp, a C++ global: MSVC's decorated name.
    #[link_name = "?settings@@3Usettings_t@@A"]
    static mut SETTINGS: Platform;
    fn rt_pvr_init(cfg: *const RtPvrConfig) -> i32;
    fn rt_pvr_term();
    fn rt_pvr_last_error() -> *const c_char;
    fn rt_aica_init(cfg: *const RtAicaConfig) -> i32;
    fn rt_aica_term();
}

const VRAM_SIZE: usize = 8 << 20;
// RT_AICA_RAM_MIN: not the 8 MB default, so a reset of `settings` shows.
const ARAM_SIZE: u32 = 2 << 20;
const ARAM_GUARD: usize = 32 << 10;

#[test]
fn link_smoke() {
    rt::init(rt::RAM_SIZE).unwrap();
    let mut vram = vec![0u8; VRAM_SIZE];
    let mut aram = vec![0u8; ARAM_SIZE as usize + ARAM_GUARD];
    let pvr = RtPvrConfig {
        vram: vram.as_mut_ptr(),
        vram_size: VRAM_SIZE,
        regs: std::ptr::null_mut(),
        irq: None,
        user: std::ptr::null_mut(),
        prim_restart: 0,
    };
    let aica = RtAicaConfig {
        sound_ram: aram.as_mut_ptr(),
        sound_ram_size: ARAM_SIZE,
        irq: None,
        samples: None,
        user: std::ptr::null_mut(),
    };
    let s = &raw mut SETTINGS;
    unsafe {
        assert_eq!(rt_aica_init(&aica), 0);
        let e = rt_pvr_init(&pvr);
        assert_eq!(e, 0, "{:?}", CStr::from_ptr(rt_pvr_last_error()));
        // rt_pvr_init used to reset the whole struct after rt_aica_init had set the sound RAM size
        assert_eq!(((*s).aram_size, (*s).aram_mask), (ARAM_SIZE, ARAM_SIZE - 1));
        assert_eq!((*s).ram_size, rt::RAM_SIZE);
        assert_eq!(
            ((*s).vram_size as usize, (*s).vram_mask as usize),
            (VRAM_SIZE, VRAM_SIZE - 1)
        );
        assert_eq!((*s).system, 2, "DC_PLATFORM_NAOMI");

        // rt-core and rt-pvr only ever write the defaults: stand non-default values in, init the others
        const RAM_MARK: u32 = 0x5EED_0001;
        const VRAM_MARK: u32 = 0x5EED_0002;
        (*s).ram_size = RAM_MARK;
        (*s).vram_size = VRAM_MARK;
        rt_aica_term();
        assert_eq!(rt_aica_init(&aica), 0);
        assert_eq!(((*s).ram_size, (*s).vram_size), (RAM_MARK, VRAM_MARK));
        // rt-core's init is one-shot (a second call returns early), so only rt-pvr's re-init is left
        assert_eq!(rt_pvr_init(&pvr), 0);
        assert_eq!((*s).ram_size, RAM_MARK);
        assert_eq!((*s).aram_size, ARAM_SIZE);
        assert_eq!((*s).vram_size as usize, VRAM_SIZE);
        (*s).ram_size = rt::RAM_SIZE;

        rt_pvr_term();
        rt_aica_term();
    }
    assert_eq!(rt::ram().len(), rt::RAM_SIZE as usize);
}

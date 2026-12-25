//! The Win64 non-volatile float state, saved and restored around calls into the core.
//!
//! Flycast's SH4 dynarec allocates XMM6-XMM15 as its own guest FPU registers (`core/rec-x64/x64_regalloc.h`:
//! `alloc_fregs = { 6 ..= 15 }`, "XMM6 to XMM15 are callee-saved in Windows") and a compiled block neither saves
//! nor restores them (`core/rec-x64/rec_x64.cpp`: `sub(rsp, STACK_ALIGN)` is the whole prologue). It also writes the
//! guest FPSCR rounding and denormal bits straight into MXCSR (`core/hw/sh4/sh4_core_regs.cpp`,
//! `setHostRoundingMode`, `_controlfp`) and leaves them changed. All of that state is callee-saved in the Win64 ABI,
//! so rustc may legally keep host values in it across `retro_run`: run C logged `audio: pushed_fps=inf`/`NaN`
//! because LLVM held the 60.0 divisor in XMM8 across the call (`movsd xmm8, [60.0]` before the loop) and the core
//! returned with the register zeroed. Restoring the state after every core call keeps host float math exact.

use std::arch::asm;

/// XMM6-XMM15, MXCSR and the x87 control word: the float state a Win64 callee must preserve.
pub struct FloatState {
    /// 16-byte slots, `movups` needs no alignment.
    xmm: [u128; 10],
    mxcsr: u32,
    x87_control: u16,
}

impl FloatState {
    /// Reads the live state. The asm blocks name XMM6-XMM15 as outputs, so rustc keeps its own values out of them
    /// across a save, the core call and the restore.
    ///
    /// Always inlined into [`call`]: a separate function would restore its own incoming (post-call) registers on
    /// return and undo the reload.
    #[inline(always)]
    pub fn save() -> Self {
        let mut xmm = [0u128; 10];
        let mut mxcsr = 0u32;
        let mut x87_control = 0u16;
        unsafe {
            asm!(
                "movups [{p}], xmm6",
                "movups [{p} + 16], xmm7",
                "movups [{p} + 32], xmm8",
                "movups [{p} + 48], xmm9",
                "movups [{p} + 64], xmm10",
                "movups [{p} + 80], xmm11",
                "movups [{p} + 96], xmm12",
                "movups [{p} + 112], xmm13",
                "movups [{p} + 128], xmm14",
                "movups [{p} + 144], xmm15",
                p = in(reg) xmm.as_mut_ptr(),
                out("xmm6") _,
                out("xmm7") _,
                out("xmm8") _,
                out("xmm9") _,
                out("xmm10") _,
                out("xmm11") _,
                out("xmm12") _,
                out("xmm13") _,
                out("xmm14") _,
                out("xmm15") _,
                options(nostack, preserves_flags),
            );
            asm!(
                "stmxcsr [{p}]",
                p = in(reg) &raw mut mxcsr,
                options(nostack, preserves_flags),
            );
            asm!(
                "fnstcw [{p}]",
                p = in(reg) &raw mut x87_control,
                options(nostack, preserves_flags),
            );
        }
        Self {
            xmm,
            mxcsr,
            x87_control,
        }
    }

    /// Puts the saved state back. Always inlined into [`call`] for the reason above.
    #[inline(always)]
    pub fn restore(self) {
        unsafe {
            asm!(
                "movups xmm6, [{p}]",
                "movups xmm7, [{p} + 16]",
                "movups xmm8, [{p} + 32]",
                "movups xmm9, [{p} + 48]",
                "movups xmm10, [{p} + 64]",
                "movups xmm11, [{p} + 80]",
                "movups xmm12, [{p} + 96]",
                "movups xmm13, [{p} + 112]",
                "movups xmm14, [{p} + 128]",
                "movups xmm15, [{p} + 144]",
                p = in(reg) self.xmm.as_ptr(),
                out("xmm6") _,
                out("xmm7") _,
                out("xmm8") _,
                out("xmm9") _,
                out("xmm10") _,
                out("xmm11") _,
                out("xmm12") _,
                out("xmm13") _,
                out("xmm14") _,
                out("xmm15") _,
                options(nostack, preserves_flags),
            );
            asm!(
                "ldmxcsr [{p}]",
                p = in(reg) &raw const self.mxcsr,
                options(nostack, preserves_flags),
            );
            asm!(
                "fldcw [{p}]",
                p = in(reg) &raw const self.x87_control,
                options(nostack, preserves_flags),
            );
        }
    }
}

/// Runs `f`, a call into the core, with the Win64 float state preserved: the core's dynarec clobbers
/// XMM6-XMM15 and MXCSR without restoring them, so host values living there must survive it.
#[inline(always)]
pub fn call<R>(f: impl FnOnce() -> R) -> R {
    let saved = FloatState::save();
    let result = f();
    saved.restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The double the host keeps across a core call, as run C's loop kept its 60 s divisor in XMM8.
    const SECS: f64 = 60.0;
    const PUSHED: u64 = 2_646_000;

    // A foreign function that clobbers XMM6-XMM15 and the MXCSR control bits and returns, like a Flycast SH4
    // block. Written in global asm because any Rust function would save and restore the registers in its own
    // prologue and epilogue, hiding exactly what the test is about.

    core::arch::global_asm!(
        ".text",
        ".globl wccf_test_core_clobber",
        "wccf_test_core_clobber:",
        "pxor xmm6, xmm6",
        "pxor xmm7, xmm7",
        "pxor xmm8, xmm8",
        "pxor xmm9, xmm9",
        "pxor xmm10, xmm10",
        "pxor xmm11, xmm11",
        "pxor xmm12, xmm12",
        "pxor xmm13, xmm13",
        "pxor xmm14, xmm14",
        "pxor xmm15, xmm15",
        "sub rsp, 8",
        "stmxcsr [rsp]",
        "xor dword ptr [rsp], 0xe040", // FTZ and DAZ on, round toward zero, as `_controlfp` leaves it
        "ldmxcsr [rsp]",
        "add rsp, 8",
        "ret",
    );

    unsafe extern "C" {
        fn wccf_test_core_clobber();
    }

    // Inlined: a Rust function that clobbers XMM restores them in its own epilogue.

    #[inline(always)]
    fn read_xmm8() -> u128 {
        let mut v = 0u128;
        unsafe {
            asm!(
                "movups [{p}], xmm8",
                p = in(reg) &raw mut v,
                out("xmm8") _,
                options(nostack, preserves_flags),
            );
        }
        v
    }

    #[inline(always)]
    fn write_xmm8(v: u128) {
        unsafe {
            asm!(
                "movups xmm8, [{p}]",
                p = in(reg) &v,
                out("xmm8") _,
                options(nostack, preserves_flags),
            );
        }
    }

    #[inline(always)]
    fn mxcsr() -> u32 {
        let mut v = 0u32;
        unsafe {
            asm!(
                "stmxcsr [{p}]",
                p = in(reg) &raw mut v,
                options(nostack, preserves_flags),
            );
        }
        v
    }

    #[inline(always)]
    fn set_mxcsr(v: u32) {
        unsafe {
            asm!(
                "ldmxcsr [{p}]",
                p = in(reg) &v,
                options(nostack, preserves_flags),
            );
        }
    }

    /// Fails on the old code: the core's registers land in the host's and are not put back.
    #[test]
    fn core_call_keeps_the_host_float_state() {
        let mxcsr_at_entry = mxcsr();
        write_xmm8(SECS.to_bits() as u128);

        // Unwrapped: what the core leaves in XMM8 reaches the host (run C's `pushed_fps=NaN`).
        unsafe { wccf_test_core_clobber() };
        assert_ne!(
            read_xmm8(),
            SECS.to_bits() as u128,
            "the fake core must clobber XMM8"
        );

        // Wrapped: the host value and the control bits survive the call.
        write_xmm8(SECS.to_bits() as u128);
        let before = mxcsr() & 0xffc0;
        call(|| unsafe { wccf_test_core_clobber() });
        assert_eq!(read_xmm8(), SECS.to_bits() as u128);
        assert_eq!(mxcsr() & 0xffc0, before);

        set_mxcsr(mxcsr_at_entry);
    }

    /// The run C failure itself: the divisor the summary divides by lived in XMM8 across `retro_run`, so
    /// `pushed as f64 / secs` printed `inf` (pushed != 0) or `NaN` (0 / 0).
    #[test]
    fn summary_math_after_a_core_call() {
        let mxcsr_at_entry = mxcsr();
        write_xmm8(SECS.to_bits() as u128);
        call(|| unsafe { wccf_test_core_clobber() });
        let secs = f64::from_bits(read_xmm8() as u64);
        let pushed_fps = PUSHED as f64 / secs;
        set_mxcsr(mxcsr_at_entry);
        assert_eq!(pushed_fps, 44_100.0, "secs={secs}");
    }
}

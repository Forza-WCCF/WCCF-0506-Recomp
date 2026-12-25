// SPDX-License-Identifier: GPL-2.0-or-later
//! The machine around rt-core: devices answer non-RAM accesses and raise interrupts through rt-core's
//! `RtBus`. With a replay open the trace stays the source and every device read and interrupt point
//! is checked against it (`device_replay`); without one the devices run the machine.

use crate::holly::{self, Asic, Group};
use crate::maple::Maple;
use crate::naomi::{self, Naomi};
use crate::net_replay::{self, NetReplay};
use crate::netdimm::{self, NetDimm};
use crate::onchip::{self, Dev, OnChip, Time};
use crate::sb::{self, Sb};
use crate::spg::{self, Spg};
use crate::ta::Ta;
use crate::trace::key;
use std::collections::{BTreeMap, HashSet};
use std::ffi::c_void;
use std::sync::Mutex;

/// Agreement of one device with the trace
#[derive(Clone, Debug, Default)]
pub struct Check {
    /// reads (or interrupt points) compared
    pub compared: u64,
    /// of those, equal to the trace
    pub matched: u64,
    /// differences on registers the trace never wrote before (state from before the snapshot)
    pub cold: u64,
    /// the first differences, "addr/size trace=.. device=.. at now"
    pub first: Vec<String>,
}

impl Check {
    pub fn warm_mismatches(&self) -> u64 {
        self.compared - self.matched - self.cold
    }

    fn note(&mut self, ok: bool, cold: bool, what: impl FnOnce() -> String) {
        self.compared += 1;
        if ok {
            self.matched += 1;
        } else {
            if cold {
                self.cold += 1;
            }
            if self.first.len() < 8 {
                self.first.push(what());
            }
        }
    }
}

/// Guest system RAM the devices write (GD-DMA data, NetDIMM pokes): area 3, any P0-P3 mirror, masked
/// to its size (a power of two). None while a replay is open, whose 'M' events carry the oracle's
/// device writes, and in a devices-only feed: then device writes are dropped.
/// A raw pointer, not a `&mut [u8]`: rt-core's C++ code writes the same RAM while the machine holds it.
#[derive(Default)]
pub struct Ram(Option<(*mut u8, usize)>);

// SAFETY: the machine and rt-core run on one thread at a time (the MACHINE mutex is held per bus call)
unsafe impl Send for Ram {}

impl Ram {
    /// The whole of rt-core's RAM (after `rt::init`), for a free run
    pub fn core() -> Self {
        let r = crate::ram();
        Ram(Some((r.as_mut_ptr(), r.len())))
    }

    /// RAM the caller keeps alive for the machine's lifetime; its length must be a power of two
    pub fn new(ram: &'static mut [u8]) -> Self {
        assert!(ram.len().is_power_of_two());
        Ram(Some((ram.as_mut_ptr(), ram.len())))
    }

    /// The RAM bytes, for checks; None when the machine has no RAM
    pub fn bytes(&self) -> Option<&[u8]> {
        // SAFETY: the pointer and length came from a live 'static slice; no write runs during the borrow
        self.0
            .map(|(p, n)| unsafe { std::slice::from_raw_parts(p.cast_const(), n) })
    }

    fn offset(addr: u32) -> Option<usize> {
        (addr < 0xe000_0000 && addr & 0x1c00_0000 == 0x0c00_0000).then_some(addr as usize)
    }

    pub fn write(&mut self, addr: u32, bytes: &[u8]) {
        let (Some((p, n)), Some(a)) = (self.0, Self::offset(addr)) else {
            return;
        };
        for (i, b) in bytes.iter().enumerate() {
            // SAFETY: masked to the allocation's power-of-two length
            unsafe { *p.add((a + i) & (n - 1)) = *b };
        }
    }

    /// `n` bytes at `addr`, or None without RAM or outside area 3
    pub fn read(&self, addr: u32, len: usize) -> Option<Vec<u8>> {
        let (b, a) = (self.bytes()?, Self::offset(addr)?);
        Some((0..len).map(|i| b[(a + i) & (b.len() - 1)]).collect())
    }

    pub fn write32(&mut self, addr: u32, v: u32) {
        self.write(addr, &v.to_le_bytes());
    }
}

pub struct Machine {
    pub onchip: OnChip,
    pub asic: Asic,
    /// the NAOMI board registers (G1 bus) and the NetDIMM command registers
    pub naomi: Naomi,
    pub netdimm: NetDimm,
    /// the board's battery-backed SRAM: the BIOS's and the game's records
    /// shortcut: starts empty and is not saved, load and save it when a host keeps the player's settings
    pub sram: Box<[u8]>,
    /// Holly system-bus registers (system block, G1, PVR-DMA)
    pub sb: Sb,
    /// the maple DMA with the JVS bridge and the camera
    pub maple: Maple,
    /// scanline timing: vblank and hblank interrupts
    pub spg: Spg,
    /// the TA input (store queue, ch2-DMA, TA registers) into rt-pvr, and the per-frame TA hash
    pub ta: Ta,
    /// the AICA sound chip (rt-aica): register file, sound RAM, ARM7, sample stream
    pub aica: crate::aica::Aica,
    pub ram: Ram,
    /// the one piece of the boot ROM the game reads, at `ROM_TEXT`
    pub rom_text: [u8; 112],
    /// the oracle's network replies, for a free run compared with it (`set_net_replay`)
    pub net: Option<NetReplay>,
    /// per device, plus `None` for the interrupt controller's choice
    pub checks: BTreeMap<Option<Dev>, Check>,
    written: HashSet<u32>,
    /// compare IRL interrupts (Holly's) too; off while some Holly event sources (TA list
    /// and render ends) have no device and the SPG phase before the trace's first SPG write is
    /// unknown, so the trace's IRL events are skipped
    pub check_irl: bool,
}

impl Machine {
    pub fn new() -> Self {
        Machine {
            onchip: OnChip::default(),
            asic: Asic::default(),
            naomi: Naomi::new(),
            netdimm: NetDimm::new(),
            sram: vec![0; naomi::SRAM_SIZE].into(),
            sb: Sb::default(),
            maple: Maple::default(),
            spg: Spg::default(),
            ta: Ta::default(),
            aica: crate::aica::Aica::default(),
            ram: Ram::default(),
            rom_text: [0; 112],
            net: None,
            checks: BTreeMap::new(),
            written: HashSet::new(),
            check_irl: false,
        }
    }

    /// A free run from a snapshot: `cycles` is the clock of the first slice-end tick after the snapshot
    /// (`(snapshot slice + 1) * 448`), where the device clocks start; `devices` is the trace's device
    /// block (`Trace::devices`, empty before version 3), loaded after the power-on reset so nothing
    /// resets it; its scheduler keys (render-done, GD-DMA) set those events' due cycles. A machine built at cycle 0 would fire every line and timer event between 0 and the
    /// snapshot in one tick. Returns the number of entries a device took.
    pub fn start_at(&mut self, cycles: u64, devices: &[(u32, u64)]) -> usize {
        let t = Time::at(cycles, 0);
        self.onchip = OnChip::new(t);
        self.ta.free_run = true;
        let (mut line, mut next, mut taken) = (None, None, 0);
        for &(a, v) in devices {
            let ok = match a {
                key::SPG_LINE => line.replace(v as u32).is_none(),
                key::SPG_NEXT_LINE => next.replace(v as i64).is_none(),
                key::RENDER_DONE => {
                    self.ta.render_due = t.slice.saturating_add_signed(v as i64);
                    true
                }
                key::GD_DMA => {
                    self.sb.gd_due = t.slice.saturating_add_signed(v as i64);
                    true
                }
                key::MAPLE_DMA => true, // `resume_maple`
                _ => self.restore(a, v, t),
            };
            taken += usize::from(ok);
        }
        self.resume_maple(t.slice, devices);
        match (line, next) {
            (Some(l), Some(n)) => self.spg.resume(l, t.slice as i64 + n),
            _ => self.spg.start_at(t.slice),
        }
        taken
    }

    /// One register of the device block, set as the device holds it (no write side effects: a status
    /// write-to-clear, a DMA start or an SPG restart); true when a modelled device took it
    fn restore(&mut self, addr: u32, v: u64, t: Time) -> bool {
        if let Some(a) = holly::decode(addr) {
            return self.asic.restore(a, v as u32, &mut self.onchip.intc);
        }
        if let Some(a) = sb::decode(addr) {
            self.sb.set(a, v as u32);
            return true;
        }
        if let Some((Dev::Tmu, off @ (0x0c | 0x18 | 0x24))) = onchip::decode(addr) {
            // TCNT as the oracle computed it at the snapshot (negative: an underflow not yet seen)
            self.onchip
                .tmu
                .restore_tcnt((off as usize - 0x0c) / 12, v as i64, t.now);
            return true;
        }
        let spg = self.spg.restore(addr, v as u32);
        let pvr = self.ta.restore(addr, v as u32);
        spg || pvr || self.onchip.write(addr, 4, v, t)
    }

    /// The device that owns `addr`
    pub fn device_of(addr: u32) -> Option<Dev> {
        if netdimm::decode(addr).is_some() {
            return Some(Dev::Netdimm);
        }
        if naomi::decode(addr).is_some() {
            return Some(Dev::Naomi);
        }
        if sb::decode(addr).is_some() {
            return Some(Dev::Sb);
        }
        if addr < 0xe000_0000 && canon(addr) == spg::STATUS {
            return Some(Dev::Pvr);
        }
        if crate::aica::decode(addr) {
            return Some(Dev::Aica);
        }
        onchip::decode(addr)
            .map(|(d, _)| d)
            .or_else(|| holly::decode(addr).map(|_| Dev::Asic))
    }

    pub fn read(&mut self, addr: u32, size: u32, t: Time) -> Option<u64> {
        // sized like the trace's value (Naomi::read and OnChip::read do the same)
        let sized = |v: u64| v & (u64::MAX >> (64 - 8 * size.clamp(1, 8)));
        if let Some(off) = netdimm::decode(addr) {
            return self.netdimm.read(off, &self.asic).map(sized);
        }
        if let Some(off) = naomi::decode(addr) {
            return self.naomi.read(off, size);
        }
        if let Some(o) = naomi::sram_decode(addr) {
            let bytes = self.sram[o..].iter().take(size as usize);
            return Some(bytes.rev().fold(0, |v, &b| v << 8 | u64::from(b)));
        }
        if let Some(v) = self.net.as_ref().and_then(|n| n.rtc(addr, t.slice)) {
            return Some(v);
        }
        if let Some(a) = sb::decode(addr) {
            return self.sb.read(a).map(sized);
        }
        if let Some(v) = self.spg.read(addr) {
            return Some(sized(v));
        }
        if let Some(v) = self.ta.read_reg(addr, size) {
            return Some(v);
        }
        if addr < 0xe000_0000 && canon(addr).wrapping_sub(ROM_TEXT) < self.rom_text.len() as u32 {
            let text = &self.rom_text[(canon(addr) - ROM_TEXT) as usize..];
            return Some(sized(
                text.iter().take(8).rfold(0, |v, &b| v << 8 | u64::from(b)),
            ));
        }
        if let Some(v) = self.aica_read(addr, size, t.now) {
            return Some(sized(v));
        }
        match holly::decode(addr) {
            Some(a) => self.asic.read(a).map(sized),
            None => self.onchip.read(addr, size, t),
        }
    }

    pub fn write(&mut self, addr: u32, size: u32, v: u64, t: Time) -> bool {
        // seen, not taken: the PVR registers and VRAM stay with the replay (SPG_STATUS aside)
        if self.spg.write(addr, size, v, t.slice) {
            self.written.insert(spg::STATUS);
        }
        if self.ta.write(addr, size, v, t.slice / 448, t.slice) {
            self.take_ta_irqs();
        }
        let taken = if self.net_command(addr, v, t) {
            true
        } else if let Some(off) = netdimm::decode(addr) {
            self.netdimm.write(
                off,
                size,
                v,
                t,
                &mut self.asic,
                &mut self.onchip.intc,
                &mut self.ram,
            )
        } else if let Some(off) = naomi::decode(addr) {
            self.naomi.write(off, size, v)
        } else if let Some(o) = naomi::sram_decode(addr) {
            for (to, b) in self.sram[o..]
                .iter_mut()
                .zip(&v.to_le_bytes()[..size as usize])
            {
                *to = *b;
            }
            true
        } else if let Some(a) = sb::decode(addr) {
            self.sb_write(a, v, t)
        } else if self.aica_write(addr, size, v, t.now) {
            true
        } else {
            match holly::decode(addr) {
                Some(a) => self.asic.write(a, v, &mut self.onchip.intc),
                None => self.onchip.write(addr, size, v, t),
            }
        };
        if taken {
            self.written.insert(canon(addr));
        }
        taken
    }

    /// A store-queue burst to `target` outside RAM: the TA FIFO's poly path goes to the TA
    pub fn sq(&mut self, target: u32, data: &[u8; 32]) {
        if Ta::is_fifo(target) {
            self.ta.data(data);
            self.take_ta_irqs();
        }
    }

    /// Raises the TA's list-end (and overflow) interrupts in the ASIC
    pub(crate) fn take_ta_irqs(&mut self) {
        for id in Ta::take_irqs() {
            let group = match id >> 8 {
                0 => Group::Normal,
                1 => Group::External,
                _ => Group::Error,
            };
            self.asic.raise(group, id & 0xff, &mut self.onchip.intc);
        }
    }

    /// Network commands get `net`'s recorded replies from now on
    pub fn set_net_replay(&mut self, mut net: NetReplay) {
        net.fill(&mut self.naomi.rom);
        self.netdimm.set_reply([net.command, 0, 0, 0]);
        self.net = Some(net);
    }

    /// A NetDIMM status write that runs a network command with a recorded reply; false: the board
    /// takes the write
    fn net_command(&mut self, addr: u32, v: u64, t: Time) -> bool {
        let cmd = self.netdimm.command();
        let Some(net) = &mut self.net else {
            return false;
        };
        if netdimm::decode(addr) != Some(netdimm::STATUS)
            || v & 1 != 0
            || !net_replay::is_network(cmd)
            || !net.command(cmd, &self.naomi.rom, t.slice)
        {
            return false;
        }
        let now = net.due <= t.slice;
        if v & 0x100 != 0 {
            self.asic.cancel(Group::External, 3, &mut self.onchip.intc);
        }
        if now {
            self.net_arrive();
        } else {
            // the oracle's board polls its sockets instead of peeking until the reply is in
            self.netdimm.next_peek = net.due + netdimm::SH4_MAIN_CLOCK;
        }
        true
    }

    /// The network reply in flight arrives, with the DIMM's interrupt
    fn net_arrive(&mut self) {
        let net = self.net.as_mut();
        if let Some(r) = net.and_then(|x| x.arrive(&mut self.naomi.rom)) {
            self.netdimm.set_reply(r);
            self.asic.raise(Group::External, 3, &mut self.onchip.intc);
        }
    }

    /// Cycle of the next timed event (TMU underflow, SPG line, maple or GD-DMA step, NetDIMM peek or network reply),
    /// or MAX: a free run can run the CPU up to it
    pub fn next_event(&self) -> u64 {
        self.onchip
            .tmu
            .due()
            .min(self.spg.due)
            .min(self.sb.gd_due)
            .min(self.maple.due)
            .min(self.ta.render_due)
            .min(self.netdimm.due())
            .min(self.net.as_ref().map_or(u64::MAX, |x| x.due))
    }

    /// End of a timeslice at `t.slice`: the events due by then fire in cycle order, as the oracle's
    /// scheduler fires them at the end of the slice they fall in (one due after the boundary waits for
    /// the next tick even when the last block overshot to `t.now`); each keeps its own cycle
    pub fn tick(&mut self, t: Time) {
        self.aica_tick(t.now);
        loop {
            let at = self.next_event();
            if at > t.slice {
                break;
            }
            if self.onchip.tmu.due() == at {
                // the oracle reloads with the count at the slice end
                self.onchip.tmu.tick(&mut self.onchip.intc, t.now);
            } else if self.spg.due == at {
                self.spg.fire(&mut self.asic, &mut self.onchip.intc);
            } else if self.sb.gd_due == at {
                self.gd_step(at);
            } else if self.maple.due == at {
                self.maple_end(t.slice);
            } else if self.net.as_ref().is_some_and(|x| x.due == at) {
                self.net_arrive();
            } else if self.ta.render_due == at {
                // Flycast's rend_end_render: VD, ISP and TSP render-done (ISTNRM bits 0-2)
                self.ta.render_due = u64::MAX;
                for bit in 0..=2 {
                    self.asic.raise(Group::Normal, bit, &mut self.onchip.intc);
                }
            } else {
                self.netdimm.tick(t, &mut self.asic, &mut self.onchip.intc);
            }
        }
        // SCIF keeps its own deadlines
        self.onchip.scif.tick(&mut self.onchip.intc, t);
    }

    /// A device read the replay served: compare with the trace. A register the trace has not written
    /// yet holds state from before the snapshot: its difference counts as cold, and the trace's value
    /// is adopted (written) so later reads compare warm.
    pub fn check_read(&mut self, addr: u32, size: u32, trace: u64, device: u64, t: Time) {
        let Some(dev) = Self::device_of(addr) else {
            return;
        };
        let cold = !self.written.contains(&canon(addr));
        self.checks
            .entry(Some(dev))
            .or_default()
            .note(trace == device, cold, || {
                format!(
                    "{addr:08x}/{size} trace={trace:x} device={device:x} at {}",
                    t.now
                )
            });
        // status registers with write-to-clear or FIFO semantics cannot take a value by a write;
        // SPG_STATUS (pvr) can, but a value fixes no line phase: the model keeps its own
        if trace != device
            && cold
            && !matches!(
                dev,
                Dev::Scif | Dev::Asic | Dev::Naomi | Dev::Netdimm | Dev::Sb | Dev::Pvr | Dev::Aica
            )
        {
            self.write(addr, size, trace, t);
        }
    }

    /// An interrupt point in the replay: the event the oracle took (0 = none) against the device's
    pub fn check_intc(&mut self, trace: u32, device: u32, t: Time) {
        // the interrupt wrote INTEVT on both sides: later reads of it compare warm
        if trace != 0 {
            self.written.insert(canon(INTEVT));
        }
        // IRL 0x200-0x3c0 come from Holly events, some of which have no device yet (`check_irl`)
        if !self.check_irl && ((0x200..0x400).contains(&trace) || (0x200..0x400).contains(&device))
        {
            return;
        }
        self.checks
            .entry(None)
            .or_default()
            .note(trace == device, false, || {
                format!("interrupt trace={trace:x} device={device:x} at {}", t.now)
            });
    }
}

impl Machine {
    /// Feeds a whole trace to the devices without the CPU: writes go in, reads are compared. Time is
    /// only known at the slice ends that carry effects, so time-dependent reads (TMU counters, SCIF
    /// timing) can differ where the CPU replay would agree; interrupts are counted, not compared (SR is
    /// CPU state). Returns (events, interrupts taken in the trace).
    pub fn feed_trace(&mut self, trace: crate::trace::Trace) -> (u64, u64) {
        use crate::trace::Event;
        let (mut events, mut interrupts) = (0, 0);
        let mut t = Time::at(trace.start_slice * 448, 0);
        for ev in trace {
            events += 1;
            self.netdimm.tick(t, &mut self.asic, &mut self.onchip.intc);
            match ev {
                Event::Write { size, addr, value } => {
                    self.write(addr, size.into(), value, t);
                }
                Event::Read { size, addr, value } => {
                    if let Some(d) = self.read(addr, size.into(), t) {
                        self.check_read(addr, size.into(), value, d, t);
                    }
                }
                Event::SliceEnd(s) => {
                    t = Time::at((s + 1) * 448, 0);
                    self.tick(t);
                }
                Event::Interrupt { .. } => interrupts += 1,
                Event::End(_) => break,
                _ => {}
            }
        }
        (events, interrupts)
    }

    /// One line per checked device: "tmu: 12 compared, 12 matched, 0 cold, 0 warm mismatches [first..]"
    pub fn report(&self) -> Vec<String> {
        self.checks
            .iter()
            .map(|(d, c)| {
                let name = d.map_or("interrupts".to_owned(), |d| format!("{d:?}").to_lowercase());
                format!(
                    "{name}: {} compared, {} matched, {} cold, {} warm mismatches {:?}",
                    c.compared,
                    c.matched,
                    c.cold,
                    c.warm_mismatches(),
                    c.first
                )
            })
            .collect()
    }
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

/// The BIOS's copyright text in the boot ROM (area 0)
const ROM_TEXT: u32 = 0x001f_fd00;
/// CCN INTEVT, written by rt-core when it takes an interrupt
const INTEVT: u32 = 0xFF00_0028;

fn canon(addr: u32) -> u32 {
    addr & 0x1fff_ffff
}

static MACHINE: Mutex<Option<Machine>> = Mutex::new(None);

/// Runs `f` on the attached machine
pub fn with_machine<R>(f: impl FnOnce(&mut Machine) -> R) -> Option<R> {
    MACHINE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .map(f)
}

fn time(now: u64, slice: u64) -> Time {
    Time { now, slice }
}

#[repr(C)]
struct RtBus {
    user: *mut c_void,
    read: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u64, u64, *mut u64) -> i32>,
    write: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u64, u64, u64) -> i32>,
    pending: Option<unsafe extern "C" fn(*mut c_void, u32, u64) -> u32>,
    tick: Option<unsafe extern "C" fn(*mut c_void, u64, u64)>,
    check_read: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u64, u64, u64)>,
    check_intc: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u64)>,
    sq: Option<unsafe extern "C" fn(*mut c_void, u32, *const u8, u64)>,
}

unsafe extern "C" {
    fn rt_set_bus(bus: *const RtBus);
}

unsafe extern "C" fn bus_read(
    _: *mut c_void,
    addr: u32,
    size: u32,
    now: u64,
    slice: u64,
    out: *mut u64,
) -> i32 {
    match with_machine(|m| m.read(addr, size, time(now, slice))).flatten() {
        Some(v) => {
            // SAFETY: rt-core passes a valid out pointer
            unsafe { *out = v };
            1
        }
        None => 0,
    }
}

unsafe extern "C" fn bus_write(
    _: *mut c_void,
    addr: u32,
    size: u32,
    v: u64,
    now: u64,
    slice: u64,
) -> i32 {
    with_machine(|m| m.write(addr, size, v, time(now, slice))).unwrap_or(false) as i32
}

unsafe extern "C" fn bus_pending(_: *mut c_void, sr: u32, _now: u64) -> u32 {
    with_machine(|m| m.onchip.pending(sr)).unwrap_or(0)
}

unsafe extern "C" fn bus_tick(_: *mut c_void, now: u64, slice: u64) {
    with_machine(|m| m.tick(time(now, slice)));
}

unsafe extern "C" fn bus_check_read(
    _: *mut c_void,
    addr: u32,
    size: u32,
    trace: u64,
    device: u64,
    now: u64,
) {
    let slice = crate::slice_index() * 448; // rt-core's sliceStart(), as bus_read gets it
    with_machine(|m| m.check_read(addr, size, trace, device, time(now, slice)));
}

unsafe extern "C" fn bus_check_intc(_: *mut c_void, trace: u32, device: u32, now: u64) {
    with_machine(|m| m.check_intc(trace, device, time(now, now)));
}

unsafe extern "C" fn bus_sq(_: *mut c_void, target: u32, data: *const u8, _now: u64) {
    // SAFETY: rt-core passes its 32-byte store-queue buffer
    let d = unsafe { &*data.cast::<[u8; 32]>() };
    with_machine(|m| m.sq(target, d));
}

/// Attaches `m` as rt-core's bus (replacing any machine attached before)
pub fn attach(m: Machine) {
    *MACHINE.lock().unwrap_or_else(|e| e.into_inner()) = Some(m);
    let bus = RtBus {
        user: std::ptr::null_mut(),
        read: Some(bus_read),
        write: Some(bus_write),
        pending: Some(bus_pending),
        tick: Some(bus_tick),
        check_read: Some(bus_check_read),
        check_intc: Some(bus_check_intc),
        sq: Some(bus_sq),
    };
    // SAFETY: rt-core copies the struct
    unsafe { rt_set_bus(&bus) };
}

/// Detaches the bus and returns the machine
pub fn detach() -> Option<Machine> {
    // SAFETY: NULL detaches
    unsafe { rt_set_bus(std::ptr::null()) };
    MACHINE.lock().unwrap_or_else(|e| e.into_inner()).take()
}

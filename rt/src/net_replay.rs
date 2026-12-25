// SPDX-License-Identifier: GPL-2.0-or-later
//! The oracle's network replies for a free run compared with it (`rt-replay --net-replay`): the trace is
//! read once, and each NetDIMM network command gets the next recorded reply to a command of its kind (its
//! registers, its delay, and the received bytes the oracle's GD-DMAs then read from DIMM memory).
//! A command without a recorded reply gets the board's own answer (a failure, `NetDimm`); that and a
//! command whose arguments differ from the oracle's are counted and the first ones kept for `report`.
//! The oracle's clock comes along (`rtc`), because rt has none.

use crate::netdimm::SH4_MAIN_CLOCK;
use crate::trace::{Event, Trace};
use std::collections::{HashMap, VecDeque};

/// DIMM memory of the wccf board, and its last 16 MB, which hold the network buffers
const DIMM_SIZE: usize = 512 << 20;
const BUFFERS: usize = 0x1f00_0000;
/// Command arguments: 0x1000 bytes per low command byte
const ARGS: usize = BUFFERS + 0x80_0000;
/// First argument word of a receive command
const RECV: u32 = 9;

#[derive(Default)]
struct Reply {
    cmd: u16,
    args: [u32; 4],
    /// command, offset, parameter low and high as the interrupt handler read them
    regs: [u16; 4],
    /// cycles from the command to the interrupt, 0 for a reply in the command's slice
    delay: u64,
    /// (DIMM address, bytes) the oracle's DMAs read from the receive buffer after this reply
    data: Vec<(u32, Vec<u8>)>,
}

pub struct NetReplay {
    /// by command register and first argument word
    queues: HashMap<(u16, u32), VecDeque<Reply>>,
    /// the reply in flight, and the cycle it is due at (MAX while none is)
    busy: Option<Reply>,
    pub due: u64,
    /// buffer bytes the oracle read before any reply filled them
    initial: Vec<(u32, Vec<u8>)>,
    /// the command register at the snapshot (the trace's device block holds 0)
    pub command: u16,
    pub served: u64,
    /// commands without a recorded reply, commands with other arguments than the oracle's, and replies
    /// replaced by a new command before they arrived
    pub missing: u64,
    pub differ: u64,
    pub dropped: u64,
    /// commands in the trace without a reply there
    unanswered: u64,
    first: Vec<String>,
    /// the oracle's clock at its cycle 0; None when the game never read it
    rtc: Option<u32>,
    /// the trace's first slice, and the oracle's cycles before this run's cycle 0: 0 for a run from the
    /// snapshot, `start_slice * 448` for a boot
    pub start_slice: u64,
    pub epoch: u64,
}

/// The AICA's clock: seconds, the high half in the first register and the low half in the second
const RTC: u32 = 0x0071_0000;

impl NetReplay {
    pub fn load(path: &str) -> Result<Self, String> {
        let mut t = Trace::open(path)?;
        let mut all: Vec<Reply> = Vec::new();
        let (mut pending, mut unanswered) = (None::<Reply>, 0);
        let mut initial = Vec::new();
        let mut seen = [false; 4]; // the registers the last reply's handler has read
        let (mut rtc_high, mut rtc) = (0, None);
        let mut last_recv: HashMap<u32, usize> = HashMap::new(); // buffer (DIMM address >> 16) -> reply
        let (mut slice, mut cmd_slice, mut ticked) = (t.start_slice, 0, false);
        let (mut pio, mut cmd, mut command) = (Vec::<u16>::new(), 0u16, None::<u16>);
        let (mut offset, mut star, mut len, mut to_ram) = (0u32, 0u32, 0u32, false);
        let mut dma = (0u32, 0u32, 0u32); // DIMM address, RAM address, bytes left
        while let Some(e) = t.next() {
            match e {
                Event::SliceEnd(s) => (slice, ticked) = (s, true),
                Event::Write { addr, value, .. } if addr < 0xe000_0000 => {
                    match addr & 0x1fff_ffff {
                        0x5f_7000 => pio.clear(),
                        0x5f_7008 => pio.push(value as u16),
                        0x5f_700c => offset = offset & 0xffff | (value as u32 & 0x7fff) << 16,
                        0x5f_7010 => offset = offset & 0xffff_0000 | value as u32 & 0xffff,
                        0x5f_703c => {
                            cmd = value as u16;
                            command.get_or_insert(0); // the snapshot's value is gone unread
                        }
                        0x5f_704c if value & 1 == 0 && is_network(cmd) => {
                            let w = |j: usize| u32::from(pio.get(j).copied().unwrap_or(0));
                            unanswered += u64::from(pending.is_some());
                            pending = Some(Reply {
                                cmd,
                                args: std::array::from_fn(|i| w(2 * i) | w(2 * i + 1) << 16),
                                ..Default::default()
                            });
                            (cmd_slice, ticked) = (slice, false);
                        }
                        0x5f_7404 => star = value as u32 & 0x1fff_ffe0,
                        0x5f_7408 => len = value as u32,
                        0x5f_740c => to_ram = value & 1 == 1,
                        0x5f_7418 if value & 1 == 1 && to_ram => {
                            dma = (offset, star, len.wrapping_add(31) & !31);
                        }
                        _ => {}
                    }
                }
                // the DIMM's interrupt
                Event::Interrupt { event: 0x3a0, .. } => {
                    let Some(mut r) = pending.take() else {
                        continue;
                    };
                    if ticked {
                        r.delay = (slice - cmd_slice) * 448;
                    }
                    if r.args[0] == RECV {
                        last_recv.insert(r.args[2] >> 16, all.len());
                    }
                    all.push(r);
                    seen = [false; 4];
                }
                Event::Read { addr, value, .. } if addr < 0xe000_0000 => {
                    let i = match addr & 0x1fff_ffff {
                        RTC => {
                            rtc_high = (value as u32) << 16;
                            continue;
                        }
                        a if a == RTC + 4 => {
                            let ticks = (slice * 448 / SH4_MAIN_CLOCK) as u32;
                            rtc.get_or_insert((rtc_high | value as u32).wrapping_sub(ticks));
                            continue;
                        }
                        0x5f_703c => 0,
                        0x5f_7040 => 1,
                        0x5f_7044 => 2,
                        0x5f_7048 => 3,
                        _ => continue,
                    };
                    if i == 0 {
                        command.get_or_insert(value as u16);
                    }
                    // the first read is the handler's; later ones can see a peek's registers
                    if let Some(r) = all.last_mut().filter(|_| pending.is_none() && !seen[i]) {
                        r.regs[i] = value as u16;
                        seen[i] = true;
                    }
                }
                Event::RamWrite { addr, len } if dma.2 != 0 && addr & 0x1fff_ffff == dma.1 => {
                    let chunk = (dma.0, t.ram.clone());
                    match last_recv.get(&(dma.0 >> 16)) {
                        Some(&i) => all[i].data.push(chunk),
                        None => initial.push(chunk),
                    }
                    dma = (dma.0 + len, dma.1 + len, dma.2.saturating_sub(len));
                }
                _ => {}
            }
        }
        unanswered += u64::from(pending.is_some());
        let mut queues: HashMap<_, VecDeque<_>> = HashMap::new();
        for r in all {
            if r.regs[0] == 0 {
                unanswered += 1; // the trace ends before the handler read the reply
            } else {
                queues.entry((r.cmd, r.args[0])).or_default().push_back(r);
            }
        }
        Ok(NetReplay {
            queues,
            busy: None,
            due: u64::MAX,
            initial,
            command: command.unwrap_or(0),
            served: 0,
            missing: 0,
            differ: 0,
            dropped: 0,
            unanswered,
            first: Vec::new(),
            rtc,
            start_slice: t.start_slice,
            epoch: 0,
        })
    }

    /// Grows `dimm` (`Naomi::rom`, empty without an image) to the board's memory and puts in the bytes
    /// the buffers held at the snapshot
    pub fn fill(&mut self, dimm: &mut Vec<u8>) {
        let mut b = vec![0; DIMM_SIZE];
        let n = dimm.len().min(DIMM_SIZE);
        b[..n].copy_from_slice(&dimm[..n]);
        *dimm = b;
        put(dimm, &std::mem::take(&mut self.initial));
    }

    /// The game runs network command `cmd` in the slice that started at cycle `at`: takes the next recorded
    /// reply of its kind, due at `due`; false when none is left
    pub fn command(&mut self, cmd: u16, dimm: &[u8], at: u64) -> bool {
        let a = ARGS + 0x1000 * usize::from(cmd & 0xff);
        let args: [u32; 4] =
            std::array::from_fn(|i| u32::from_le_bytes(dimm[a + 4 * i..][..4].try_into().unwrap()));
        let slice = at / 448;
        if self.busy.take().is_some() {
            self.dropped += 1;
            self.note(format!(
                "slice {slice}: command {cmd:x} before the last reply"
            ));
        }
        self.due = u64::MAX;
        let Some(r) = self
            .queues
            .get_mut(&(cmd, args[0]))
            .and_then(VecDeque::pop_front)
        else {
            self.missing += 1;
            self.note(format!("slice {slice}: no reply to {cmd:x} {args:x?}"));
            return false;
        };
        self.served += 1;
        if r.args != args {
            self.differ += 1;
            self.note(format!(
                "slice {slice}: {cmd:x} {args:x?}, the oracle's {:x?}",
                r.args
            ));
        }
        self.due = at + r.delay;
        self.busy = Some(r);
        true
    }

    /// The reply in flight arrives: its bytes go to DIMM memory, its registers to the caller
    pub fn arrive(&mut self, dimm: &mut [u8]) -> Option<[u16; 4]> {
        self.due = u64::MAX;
        let r = self.busy.take()?;
        put(dimm, &r.data);
        Some(r.regs)
    }

    /// A read of the clock in the slice that started at cycle `at`
    pub fn rtc(&self, addr: u32, at: u64) -> Option<u64> {
        let now = self
            .rtc?
            .wrapping_add(((self.epoch + at) / SH4_MAIN_CLOCK) as u32);
        match addr & 0x1fff_ffff {
            _ if addr >= 0xe000_0000 => None,
            RTC => Some(u64::from(now >> 16)),
            a if a == RTC + 4 => Some(u64::from(now & 0xffff)),
            _ => None,
        }
    }

    fn note(&mut self, s: String) {
        if self.first.len() < 8 {
            self.first.push(s);
        }
    }

    /// One line for the run's log
    pub fn report(&self) -> String {
        format!(
            "{} served, {} missing, {} with other arguments, {} dropped, {} not used, {} unanswered in the trace {:?}",
            self.served,
            self.missing,
            self.differ,
            self.dropped,
            self.queues.values().map(VecDeque::len).sum::<usize>(),
            self.unanswered,
            self.first
        )
    }
}

/// A command register value of the network group
pub fn is_network(cmd: u16) -> bool {
    cmd >> 13 & 3 == 1
}

fn put(dimm: &mut [u8], chunks: &[(u32, Vec<u8>)]) {
    for (a, b) in chunks {
        let a = *a as usize & (DIMM_SIZE - 1);
        // the image below the buffers is not network data
        if let Some(d) = dimm.get_mut(a..a + b.len()).filter(|_| a >= BUFFERS) {
            d.copy_from_slice(b);
        }
    }
}

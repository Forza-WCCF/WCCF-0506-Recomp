// SPDX-License-Identifier: GPL-2.0-or-later
//! Reader for the oracle's MMIO trace (WCCFTRC1, Flycast patch aot-mmio-trace; format in
//! rt-core/src/rt_core.cpp): the header, then the events in CPU order. The snapshot is skipped; a version 3
//! trace's device block (register values at the snapshot, for a free run) is read into `devices`.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Read {
        size: u8,
        addr: u32,
        value: u64,
    },
    Write {
        size: u8,
        addr: u32,
        value: u64,
    },
    StoreQueue {
        addr: u32,
        target: u32,
        hash: u32,
    },
    /// end of this slice, with device effects after it
    SliceEnd(u64),
    Interrupt {
        event: u16,
        pc: u32,
        cycle_counter: i32,
    },
    /// a device wrote `len` bytes of RAM at `addr` (the bytes are in `Trace::ram`)
    RamWrite {
        addr: u32,
        len: u32,
    },
    SchedNext(i32),
    /// the cycle counter after a slice-end tick (the oracle's frontend zeroes it at every frame stop)
    CycleCounter(i32),
    End(u64),
}

/// Device-block keys below 0x100 are scheduler state, not registers (no register lives in the boot ROM)
pub mod key {
    /// SPG: the scanline of the oracle's last SPG event (prv_cur_scanline)
    pub const SPG_LINE: u32 = 1;
    /// SPG: signed cycles from the snapshot's slice-end tick to the start of the line after `SPG_LINE`
    pub const SPG_NEXT_LINE: u32 = 2;
    /// Scheduler events pending at the snapshot, each as signed cycles from the slice-end tick to its
    /// due time; absent when not scheduled (and in traces from cores before the key)
    /// render-done (spg.cpp render_end_schid): ISTNRM bits 0-2
    pub const RENDER_DONE: u32 = 3;
    /// the NAOMI GD-DMA's next step (naomi.cpp dmaSchedId)
    pub const GD_DMA: u32 = 4;
    /// the maple DMA end (maple_if.cpp maple_schid): `Machine::resume_maple`
    pub const MAPLE_DMA: u32 = 5;
}

pub struct Trace {
    r: BufReader<File>,
    pub start_slice: u64,
    /// version 3: (guest address or `key`, value) at the snapshot, in the oracle's order; empty before
    pub devices: Vec<(u32, u64)>,
    /// the bytes of the last `RamWrite`
    pub ram: Vec<u8>,
}

impl Trace {
    pub fn open(path: &str) -> Result<Self, String> {
        let f = File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let mut r = BufReader::with_capacity(1 << 20, f);
        let mut h = [0u8; 40];
        r.read_exact(&mut h).map_err(|e| format!("{path}: {e}"))?;
        // version 2 changes only the slice digest, not the events; version 3 adds the device block
        let version = u32le(&h[8..]);
        if &h[..8] != b"WCCFTRC1" || !matches!(version, 1..=3) {
            return Err(format!("{path}: not a WCCFTRC1 version 1, 2 or 3 trace"));
        }
        let skip =
            u64::from(u32le(&h[12..])) + u64::from(u32le(&h[16..])) + u64::from(u32le(&h[20..]));
        r.seek(SeekFrom::Current(skip as i64))
            .map_err(|e| e.to_string())?;
        let mut t = Trace {
            r,
            start_slice: u64::from_le_bytes(h[24..32].try_into().unwrap()),
            devices: Vec::new(),
            ram: Vec::new(),
        };
        if version >= 3 {
            let truncated = || format!("{path}: device block is truncated");
            let n = u32::from_le_bytes(t.bytes::<4>().ok_or_else(truncated)?);
            for _ in 0..n {
                let b = t.bytes::<12>().ok_or_else(truncated)?;
                t.devices
                    .push((u32le(&b), u64::from_le_bytes(b[4..].try_into().unwrap())));
            }
        }
        Ok(t)
    }

    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut b = [0u8; N];
        self.r.read_exact(&mut b).ok().map(|_| b)
    }
}

fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}

impl Iterator for Trace {
    type Item = Event;

    /// None at the end of the file or at a truncated or unknown event
    fn next(&mut self) -> Option<Event> {
        let [t] = self.bytes::<1>()?;
        Some(match t {
            b'R' | b'W' => {
                let b = self.bytes::<13>()?;
                let (size, addr, value) = (
                    b[0],
                    u32le(&b[1..]),
                    u64::from_le_bytes(b[5..].try_into().unwrap()),
                );
                if t == b'R' {
                    Event::Read { size, addr, value }
                } else {
                    Event::Write { size, addr, value }
                }
            }
            b'Q' => {
                let b = self.bytes::<12>()?;
                Event::StoreQueue {
                    addr: u32le(&b),
                    target: u32le(&b[4..]),
                    hash: u32le(&b[8..]),
                }
            }
            b'T' => Event::SliceEnd(u64::from_le_bytes(self.bytes::<8>()?)),
            b'E' => Event::End(u64::from_le_bytes(self.bytes::<8>()?)),
            b'I' => {
                let b = self.bytes::<10>()?;
                Event::Interrupt {
                    event: u16::from_le_bytes([b[0], b[1]]),
                    pc: u32le(&b[2..]),
                    cycle_counter: u32le(&b[6..]) as i32,
                }
            }
            b'N' => Event::SchedNext(i32::from_le_bytes(self.bytes::<4>()?)),
            b'C' => Event::CycleCounter(i32::from_le_bytes(self.bytes::<4>()?)),
            b'M' => {
                let b = self.bytes::<8>()?;
                let (addr, len) = (u32le(&b), u32le(&b[4..]));
                self.ram.clear();
                let n = (&mut self.r)
                    .take(len.into())
                    .read_to_end(&mut self.ram)
                    .ok()?;
                if n != len as usize {
                    return None;
                }
                Event::RamWrite { addr, len }
            }
            _ => return None,
        })
    }
}

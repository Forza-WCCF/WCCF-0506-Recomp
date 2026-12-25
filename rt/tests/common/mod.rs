// SPDX-License-Identifier: GPL-2.0-or-later
//! A game image written by hand: the header fields the boot reads and a program at 0x0C020000
use wccf_rt as rt;

pub const ENTRY: u32 = 0x0c02_1000;

/// `program` stands at the entry, 0x1000 bytes into the only region
pub fn image(program: &[u16]) -> Vec<u8> {
    let mut v = vec![0u8; 0x2_2000];
    v[..5].copy_from_slice(b"NAOMI");
    v[0x134..0x138].copy_from_slice(b"TEST");
    let mut put = |at: usize, w: u32| v[at..at + 4].copy_from_slice(&w.to_le_bytes());
    for (i, w) in [0x1_0000, 0x0c02_0000, 0x1_2000, u32::MAX]
        .iter()
        .enumerate()
    {
        put(0x360 + 4 * i, *w);
    }
    put(0x420, ENTRY);
    for (i, op) in program.iter().enumerate() {
        v[0x1_1000 + 2 * i..][..2].copy_from_slice(&op.to_le_bytes());
    }
    v
}

#[allow(dead_code)]
pub fn code(at: u32, ops: &[u16]) {
    for (i, op) in ops.iter().enumerate() {
        rt::write_mem(at + 2 * i as u32, 2, (*op).into()).unwrap();
    }
}

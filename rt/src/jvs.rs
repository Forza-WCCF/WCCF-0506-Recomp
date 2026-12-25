// SPDX-License-Identifier: GPL-2.0-or-later
//! The maple-to-JVS bridge (MIE, maple bus 0) with its EEPROM and the one JVS I/O board behind it
//! (837-13844). Only the commands the game sends are here: `None` or a JVS error status, counted in
//! `Unknown`, answers anything else.
//!
//! Ported from Flycast core/hw/maple/maple_jvs.cpp and core/hw/naomi/naomi_flashrom.cpp:
//!   Copyright 2020 flyinghead
//!   flycast is free software: you can redistribute it and/or modify it under the terms of the GNU
//!   General Public License as published by the Free Software Foundation, either version 2 of the
//!   License, or (at your option) any later version. It is distributed WITHOUT ANY WARRANTY; without
//!   even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See
//!   <https://www.gnu.org/licenses/>.

use crate::maple::Unknown;

/// What the player and the cabinet do, set by the host; the default is nothing pressed
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    pub test: bool,
    /// per player, 1 = pressed: 15 start, 14 service, 13-10 up down left right, 9-2 buttons 1-8
    pub switches: [u16; 2],
    /// coins inserted since power-on, per slot
    pub coins: [u16; 2],
}

/// Player 2 switch bits that are card dispenser signals here: its sensor off, on standby
const DISPENSER_IDLE: u16 = 0x0500;
/// Longest answer the bridge keeps for a channel
const RECEIVE_MAX: usize = 258;

pub struct Mie {
    pub inputs: Inputs,
    /// shortcut: starts as the oracle's default and is not saved, save it when settings must persist
    pub eeprom: [u8; 128],
    /// the stored request a transmit with repeat adds, for node 1
    repeat: Vec<u8>,
    /// answers waiting for the next receive, per channel
    received: [Vec<u8>; 32],
}

impl Default for Mie {
    fn default() -> Self {
        Mie {
            inputs: Inputs::default(),
            eeprom: default_eeprom(),
            repeat: Vec::new(),
            received: Default::default(),
        }
    }
}

/// The bridge's own reply header, then `body`; `words` is the length it claims
fn reply(code: u8, words: u8, body: &[u8]) -> Vec<u8> {
    [&[code, 0, 0x20, words][..], body].concat()
}

impl Mie {
    /// The reply to one frame (header word, then data); None for an unknown command. `maker` is the
    /// maker's name as the units send it (`maple::MAKER`).
    pub fn command(&mut self, f: &[u8], maker: &[u8], log: &mut Unknown) -> Option<Vec<u8>> {
        let d = &f[4..];
        Some(match f[0] {
            0x01 => vec![0x05, f[2], f[1], 0],
            0x03 => vec![0x07, f[2], f[1], 0],
            0x80 if d.get(1) == Some(&0xff) => {
                // end of the firmware upload. The bytes are dropped: this game's firmware speaks the
                // plain protocol below (the oracle switches protocol by its hash for other games)
                self.repeat.clear();
                reply(0x07, 0, &[])
            }
            0x80 => {
                let sum = d.get(..0x1c)?.iter().fold(0u8, |s, b| s.wrapping_add(*b));
                [reply(0x80, 1, &[sum, 0, 0, 0]), reply(0x07, 0, &[])].concat()
            }
            0x82 => {
                let id = [&b"315-6149    COPYRIGHT "[..], maker, b" CO,LTD.  1998"].concat();
                [reply(0x83, 7, &id[..28]), reply(0x83, 5, &id[28..48])].concat()
            }
            0x86 => return self.jvs(d, maker, log),
            _ => return None,
        })
    }

    /// Command 0x86; `d` starts at the sub-command
    fn jvs(&mut self, d: &[u8], maker: &[u8], log: &mut Unknown) -> Option<Vec<u8>> {
        Some(match *d.first()? {
            0x01 => reply(0x87, 1, &[2, 0, 0, 0]),
            0x03 => {
                let from = usize::from(*d.get(1)?) % self.eeprom.len();
                reply(0x87, 32, &self.eeprom[from..])
            }
            0x0b => {
                let to = usize::from(*d.get(1)?) % self.eeprom.len();
                let n = usize::from(*d.get(2)?).min(self.eeprom.len() - to);
                self.eeprom[to..to + n].copy_from_slice(d.get(4..4 + n)?);
                reply(0x87, 1, &self.eeprom[..4])
            }
            0x13 => {
                let (node, len) = (*d.get(1)?, *d.get(2)?);
                let request = d.get(3..3 + usize::from(len))?;
                if node == 1 && len > 0 {
                    self.repeat = request.to_vec();
                }
                reply(0x87, 1, &[0x14, 0, len.wrapping_add(1), 0])
            }
            0x15 => self.receive(*d.get(1)? & 0x1f),
            sub @ (0x17 | 0x21) => {
                let (channel, node, len) = (*d.get(5)? & 0x1f, *d.get(6)?, *d.get(7)?);
                let mut request = d.get(8..8 + usize::from(len))?.to_vec();
                if sub == 0x21 && node != 0xff {
                    request.extend(&self.repeat);
                }
                let answer = if matches!(node, 1 | 0xff) {
                    self.board(&request, maker, log)
                } else {
                    Vec::new()
                };
                let r = &mut self.received[usize::from(channel)];
                r.clear();
                if answer.len() + 3 > RECEIVE_MAX {
                    log.note(format!("JVS answer of {} bytes dropped", answer.len()), &[]);
                } else if !answer.is_empty() {
                    r.extend([1, 0, answer.len() as u8]); // node, status, length
                    r.extend(answer);
                }
                // the sense line is low (0x8e) at the last board; 0x17 always says so
                let sense = if sub == 0x17 { 0x8e } else { sense(node) };
                reply(0x87, 1, &[0x18, channel, sense, 0])
            }
            0x31 => {
                let mut b = [0; 20]; // DIP switches, VGA
                b[..8].copy_from_slice(&[0x32, 0xff, 0xff, 0xff, 0, 0xff, 0xf9, 0xff]);
                reply(0x87, 5, &b)
            }
            _ => return None,
        })
    }

    fn receive(&mut self, channel: u8) -> Vec<u8> {
        let r = std::mem::take(&mut self.received[usize::from(channel)]);
        let mut b = vec![0x16, 0xff, 0xff, 0xff, 0, 0xff, 0xff, 0xff];
        b.resize(17, 0);
        if r.is_empty() {
            b[0] = 0x32; // no answer
            b.resize(20, 0);
            return reply(0x87, 5, &b);
        }
        b.extend([channel, sense(r[0])]);
        b.extend(&r);
        let words = (r.len() + 22) / 4 + 1;
        b.resize(words * 4 - 4, 0);
        reply(0x87, words as u8, &b)
    }

    /// The I/O board's answer to one JVS message; empty when it sends none
    fn board(&mut self, m: &[u8], maker: &[u8], log: &mut Unknown) -> Vec<u8> {
        let mut o = vec![0xe0, 0, 0, 1]; // sync, to the master, length, status OK
        match *m {
            [0xf0, ..] => return Vec::new(),
            [0xf1, 1, ..] => o.extend([1, 5]),
            [0xf1, ..] => return Vec::new(),
            [0x10, ..] => {
                o.push(1);
                o.extend(maker);
                o.extend(b",LTD.;837-13844-01 I/O CNTL BD2 ;Ver1.00;99/07\0");
            }
            [0x11, ..] => o.extend([1, 0x11]),
            [0x12, ..] => o.extend([1, 0x20]),
            [0x13, ..] => o.extend([1, 0x10]),
            // 2 players with 12 switches, 2 coin slots, 8 analog channels of 16 bits, 22 outputs
            [0x14, ..] => o.extend([1, 1, 2, 12, 0, 2, 2, 0, 0, 3, 8, 0x10, 0, 0x12, 22, 0, 0, 0]),
            [0x20..=0x22 | 0x32, ..] => self.io(m, &mut o, log),
            _ => {
                log.note("JVS command".into(), m);
                o[3] = 2;
            }
        }
        o[2] = (o.len() - 2) as u8;
        o.push(o[1..].iter().fold(0, |s, b| s.wrapping_add(*b)));
        o
    }

    /// A message of input and output requests: one report each
    fn io(&mut self, m: &[u8], o: &mut Vec<u8>, log: &mut Unknown) {
        let mut i = 0;
        while i < m.len() {
            let arg = |k: usize| m.get(i + k).copied().unwrap_or(0);
            let n = usize::from(arg(1));
            match m[i] {
                0x20 => {
                    o.extend([1, if self.inputs.test { 0x80 } else { 0 }]);
                    let [p1, p2] = self.inputs.switches;
                    for p in 0..n {
                        let s = [p1, p2 | DISPENSER_IDLE].get(p).copied().unwrap_or(0);
                        o.push((s >> 8) as u8);
                        if arg(2) == 2 {
                            o.push(s as u8);
                        }
                    }
                    i += 3;
                }
                0x21 => {
                    o.push(1);
                    for slot in 0..n {
                        let c = self.inputs.coins.get(slot).copied().unwrap_or(0);
                        o.extend((c & 0x3fff).to_be_bytes());
                    }
                    i += 2;
                }
                0x22 => {
                    o.push(1);
                    o.extend([0x80, 0].repeat(n)); // nothing moves the axes
                    i += 2;
                }
                0x32 => {
                    if n >= 3 && (arg(2) & 1 != 0 || arg(4) & 0x80 != 0) {
                        log.note("JVS output: card dispenser or card solenoid".into(), m);
                    }
                    o.push(1);
                    i += n + 2;
                }
                c => {
                    log.note(format!("JVS request {c:02x}"), m);
                    o.push(2); // command error; the rest of the message is dropped
                    return;
                }
            }
        }
    }
}

/// Bit 0 is high while boards after `node` still need an address; there is one board
fn sense(node: u8) -> u8 {
    if node == 1 { 0x8e } else { 0x8f }
}

/// The oracle's EEPROM for this game: BIOS defaults with free play, stored twice with a CRC
fn default_eeprom() -> [u8; 128] {
    // attract sound; game id; 9; 1-player cabinet; coin setting 27 (free play); 1 coin per credit,
    // chute multipliers 1, 1; no bonus adder; the coin sequences
    let record = *b"\x10BEG0\x09\0\x1a\x01\x01\x01\0\x11\x11\x11\x11";
    let mut e = [0; 128];
    for copy in [0, 18] {
        e[copy..copy + 2].copy_from_slice(&eeprom_crc(&record).to_le_bytes());
        e[copy + 2..copy + 18].copy_from_slice(&record);
    }
    e
}

/// CRC-16-CCITT with the BIOS's seed and one more round for a null byte
fn eeprom_crc(b: &[u8]) -> u16 {
    let mut n = 0xdebd_eb00u32;
    for b in b.iter().chain([&0]) {
        n = (n & 0xffff_ff00) + u32::from(*b);
        for _ in 0..8 {
            let carry = n >> 31 != 0;
            n <<= 1;
            if carry {
                n = n.wrapping_add(0x1021_0000);
            }
        }
    }
    (n >> 16) as u16
}

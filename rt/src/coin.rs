// SPDX-License-Identifier: GPL-2.0-or-later
//! The BIOS's coin and credit accounting (syscalls 4, 6 to 9), native and fresh. The behaviour was read from
//! the BIOS and is checked against it in tests/hle_bios_compare.rs. Pointers are guest addresses.
//!
//! Three guest structures, all words: the settings (`SET`: word offsets below), the coin state (`ST`), and
//! the bookkeeping totals the game keeps. Names are ours, from what the code does with each word.

use crate::hle::{r32, w8, w32};

/// Settings
mod set {
    pub const MAX_CREDITS: u32 = 0x00;
    /// highest player index
    pub const LAST_PLAYER: u32 = 0x04;
    /// 0: the chutes feed player 0's credits; else each player has a chute (1: and a credit display)
    pub const CHUTES: u32 = 0x08;
    /// 1: free play
    pub const FREE_PLAY: u32 = 0x0c;
    /// the operator's coin assignment, 0..=27; 26 is free play
    pub const ASSIGNMENT: u32 = 0x10;
    /// credits a start needs, by cost index
    pub const COST: u32 = 0x14;
    /// coins one insertion counts as, by chute
    pub const COIN_VALUE: u32 = 0x34;
    /// a bonus coin every this many coins; 0 none
    pub const BONUS: u32 = 0x3c;
    pub const COINS_PER_CREDIT: u32 = 0x40;
}

/// Coin state; the four-word arrays go by player or chute
mod st {
    /// cost index
    pub const COST_INDEX: u32 = 0x00;
    pub const CREDITS: u32 = 0x10;
    pub const COINS: u32 = 0x20;
    pub const BONUS: u32 = 0x30;
    pub const PENDING: u32 = 0x40;
    /// service presses since the last coin
    pub const SERVICE_RUN: u32 = 0x50;
    /// calls a switch has been closed for
    pub const HELD: u32 = 0x54;
    pub const CHUTE_COUNT: u32 = 0x64;
    /// 16-entry ring of sounds to play (1 coin, 2 credit)
    pub const RING: u32 = 0x74;
    pub const RING_HEAD: u32 = 0xb4;
    pub const RING_TAIL: u32 = 0xb8;
    pub const NEW_COINS: u32 = 0xbc;
    pub const SWITCHES: u32 = 0xcc;
    pub const SWITCHES_OLD: u32 = 0xd0;
    pub const PRESSED: u32 = 0xd4;
    pub const RELEASED: u32 = 0xd8;
}

/// Bookkeeping totals
mod total {
    pub const CREDITS: u32 = 0x00;
    pub const CREDITS_ADDED: u32 = 0x10;
    pub const COINS: u32 = 0x20;
    pub const ALL_COINS: u32 = 0x30;
    pub const COIN_CREDITS: u32 = 0x34;
    pub const SERVICE_CREDITS: u32 = 0x38;
    pub const ALL_CREDITS: u32 = 0x3c;
}

/// Service presses in a row that still count, without a coin between them
const SERVICE_LIMIT: u32 = 9;
/// Calls a coin switch stays closed before it counts as a jam (a service press)
const HELD_LIMIT: u32 = 7;

/// Syscall 4: settles the settings at `s` for the operator's `chute_type` and checks them. 0 when they are good, else
/// a bit per bad word, and the settings are the defaults.
pub fn check_settings(s: u32, chute_type: u32) -> u32 {
    let assignment = r32(s + set::ASSIGNMENT);
    w32(s + set::FREE_PLAY, u32::from(assignment == 26));
    if chute_type < 8 {
        let max = if matches!(chute_type, 1 | 2) { 24 } else { 9 };
        w32(s + set::MAX_CREDITS, max);
    }
    let costs = (0..8).map(|i| (set::COST + 4 * i, 1..=5));
    let ranges = [
        (set::MAX_CREDITS, 9..=24),
        (set::LAST_PLAYER, 0..=3),
        (set::CHUTES, 0..=1),
        (set::FREE_PLAY, 0..=1),
        (set::COIN_VALUE, 1..=9),
        (set::COIN_VALUE + 4, 1..=9),
        (set::BONUS, 0..=9),
        (set::COINS_PER_CREDIT, 1..=9),
    ];
    let mut bad = u32::from(assignment >= 28);
    for (bit, (at, range)) in (1..).zip(ranges.into_iter().chain(costs)) {
        // the BIOS compares the two counts signed: a negative one passes
        let signed = matches!(at, set::LAST_PLAYER | set::CHUTES) && (r32(s + at) as i32) < 0;
        bad |= u32::from(!signed && !range.contains(&r32(s + at))) << bit;
    }
    if bad != 0 {
        for at in (0..=set::COINS_PER_CREDIT).step_by(4) {
            let v = match at {
                set::MAX_CREDITS => 9,
                set::CHUTES | set::FREE_PLAY | set::ASSIGNMENT | set::BONUS => 0,
                _ => 1,
            };
            w32(s + at, v);
        }
    }
    bad
}

/// Syscall 7: caps the four `credits` at `max`; how many were over it
pub fn cap_credits(max: u32, credits: u32) -> u32 {
    let over = (0..4).filter(|i| r32(credits + 4 * i) > max);
    over.map(|i| w32(credits + 4 * i, max)).count() as u32
}

/// Syscall 6: an empty coin state at `d` that keeps the four `credits`, and the display's head bytes at `out`
pub fn reset(s: u32, d: u32, credits: u32, out: u32) -> u32 {
    for i in 0..4 {
        let kept = r32(credits + 4 * i);
        w32(d + st::CREDITS + 4 * i, kept);
        for a in [st::COST_INDEX, st::COINS, st::BONUS] {
            w32(d + a + 4 * i, 0);
        }
    }
    for a in [st::PENDING, st::CHUTE_COUNT, st::HELD, st::NEW_COINS] {
        (0..4).for_each(|i| w32(d + a + 4 * i, 0));
    }
    for a in [
        st::SERVICE_RUN,
        st::RING_HEAD,
        st::RING_TAIL,
        st::SWITCHES,
        st::SWITCHES_OLD,
        st::PRESSED,
        st::RELEASED,
    ] {
        w32(d + a, 0);
    }
    let own_chutes = if r32(s + set::CHUTES) != 0 { 0x80 } else { 0 };
    w8(out + 0x10, r32(s + set::LAST_PLAYER) as u8 | own_chutes);
    w8(out + 0x11, r32(s + set::FREE_PLAY) as u8);
    w8(out + 0x12, 2);
    w8(out + 0x13, 1);
    1
}

fn add(addr: u32, n: u32) -> u32 {
    let v = r32(addr).wrapping_add(n);
    w32(addr, v);
    v
}

/// Player indices 0..=last (none when the setting is negative)
fn players(s: u32) -> std::ops::Range<u32> {
    0..(r32(s + set::LAST_PLAYER) as i32).saturating_add(1).max(0) as u32
}

/// Syscall 8: the credit display bytes at `out`. Per player: credits, coins, coins per credit, and 0 (nothing
/// inserted), 1 (not enough) or 2 (can start); with one shared display the first three stand once.
pub fn display(s: u32, d: u32, out: u32) {
    let shared = r32(s + set::CHUTES) != 1;
    let head = |out: u32, i: u32| {
        w8(out, r32(d + st::CREDITS + 4 * i) as u8);
        w8(out + 1, r32(d + st::COINS + 4 * i) as u8);
        w8(out + 2, r32(s + set::COINS_PER_CREDIT) as u8);
    };
    if shared {
        head(out, 0);
    }
    for i in players(s) {
        let from = if shared { 0 } else { 4 * i };
        if !shared {
            head(out + 4 * i, i);
        }
        let credits = r32(d + st::CREDITS + from) as u8;
        let coins = r32(d + st::COINS + from) as u8;
        let state = if r32(s + set::FREE_PLAY) == 1 {
            2
        } else if credits | coins == 0 {
            0
        } else {
            let cost = r32(s + set::COST + 4 * r32(d + st::COST_INDEX + 4 * i)) as i32;
            1 + u8::from(i32::from(credits) >= cost)
        };
        w8(out + 4 * i + 3, state);
    }
}

fn sound(d: u32, v: u32) {
    let head = r32(d + st::RING_HEAD);
    let next = (head + 1) & 0xf;
    if next != r32(d + st::RING_TAIL) {
        w32(d + st::RING + 4 * head, v);
        w32(d + st::RING_HEAD, next);
    }
}

/// One coin of `chute` for `player`: the credits it added
fn coin(s: u32, d: u32, player: u32, chute: u32) -> u32 {
    let (credits, coins) = (d + st::CREDITS + 4 * player, d + st::COINS + 4 * player);
    let bonus = d + st::BONUS + 4 * player;
    let max = r32(s + set::MAX_CREDITS);
    let mut added = 0;
    w32(d + st::SERVICE_RUN, 0);
    if r32(credits) < max && r32(s + set::FREE_PLAY) != 1 {
        let value = r32(s + set::COIN_VALUE + 4 * chute);
        add(coins, value);
        let every = r32(s + set::BONUS);
        if every != 0 {
            add(bonus, value);
            while r32(bonus) >= every {
                w32(bonus, r32(bonus) - every);
                add(coins, 1);
            }
        }
        let per = r32(s + set::COINS_PER_CREDIT);
        while r32(coins) >= per {
            added += 1;
            if add(credits, 1) == max {
                w32(coins, 0);
                w32(bonus, 0);
                break;
            }
            w32(coins, r32(coins) - per);
        }
        sound(d, if added != 0 { 2 } else { 1 });
    }
    let split =
        r32(s + set::CHUTES) == 0 && r32(s + set::COIN_VALUE) != r32(s + set::COIN_VALUE + 4);
    add(d + st::CHUTE_COUNT + if split { 4 * chute } else { 0 }, 1);
    added
}

/// One service credit for `player` when there is room; 1 when it was added
fn service(s: u32, d: u32, player: u32) -> u32 {
    let credits = d + st::CREDITS + 4 * player;
    let max = r32(s + set::MAX_CREDITS);
    if r32(credits) >= max || r32(s + set::FREE_PLAY) == 1 {
        return 0;
    }
    if add(credits, 1) == max {
        w32(d + st::COINS + 4 * player, 0);
    }
    w32(d + st::BONUS + 4 * player, 0);
    sound(d, 2);
    1
}

/// Syscall 9: one call's coin counts (`new_coins`: four words) and switches (`switches`: service in bits 4-7)
/// into the coin state, the totals and the display bytes. 1 when a coin or a service press counted.
pub fn account(s: u32, d: u32, out: u32, switches: u32, new_coins: u32, t: u32) -> u32 {
    let before: Vec<u32> = (0..4).map(|i| r32(d + st::CREDITS + 4 * i)).collect();
    let old = r32(d + st::SWITCHES);
    w32(d + st::SWITCHES_OLD, old);
    w32(d + st::SWITCHES, switches);
    w32(d + st::PRESSED, !old & switches);
    w32(d + st::RELEASED, !switches & old);
    let mut serviced = 0;
    for i in 0..4 {
        w32(d + st::PENDING + 4 * i, 0);
        w32(d + st::NEW_COINS + 4 * i, r32(new_coins + 4 * i));
        let (held, bit) = (d + st::HELD + 4 * i, 0x10 << i);
        let n = match r32(held) {
            0 => u32::from(r32(d + st::PRESSED) & bit != 0),
            n if switches & bit != 0 => n.wrapping_add(1),
            _ => 0,
        };
        w32(held, if n >= HELD_LIMIT { 0 } else { n });
        if n >= HELD_LIMIT {
            serviced |= 1 << i;
        }
    }
    let two_chutes = r32(s + set::CHUTES) == 0;
    let chutes = if two_chutes { 0..4 } else { players(s) };
    for i in chutes {
        let n = u32::from(r32(d + st::RELEASED) & (1 << i) != 0);
        add(
            d + st::PENDING + 4 * i,
            n.wrapping_add(r32(d + st::NEW_COINS + 4 * i)),
        );
    }

    let (mut counted, mut coin_credits, mut service_credits) = (0, 0, 0);
    let chutes = if two_chutes {
        4
    } else {
        r32(s + set::LAST_PLAYER).min(3) + 1
    };
    for i in 0..chutes {
        if r32(d + st::PENDING + 4 * i) == 0 {
            continue;
        }
        w32(d + st::PENDING + 4 * i, r32(d + st::PENDING + 4 * i) - 1);
        coin_credits += if two_chutes {
            coin(s, d, 0, i & 1)
        } else {
            coin(s, d, i, 0)
        };
        counted = 1;
        add(t + total::ALL_COINS, 1);
        add(t + total::COINS + 4 * i, 1);
    }
    let room = |i: u32| r32(d + st::CREDITS + 4 * i) < r32(s + set::MAX_CREDITS);
    if serviced != 0 && r32(d + st::SERVICE_RUN) < SERVICE_LIMIT {
        // shortcut: syscall 0xD's per-player service limit is not here; the game turns it off (on is unserved)
        let served = if two_chutes { 0..1 } else { players(s) };
        counted = 1;
        if served.clone().any(room) {
            add(d + st::SERVICE_RUN, 1);
        }
        for i in served {
            service_credits += service(s, d, i);
        }
    }
    add(t + total::SERVICE_CREDITS, service_credits);
    add(t + total::COIN_CREDITS, coin_credits);
    add(t + total::ALL_CREDITS, coin_credits + service_credits);
    if counted == 1 {
        for (i, b) in (0..4).zip(before) {
            let now = r32(d + st::CREDITS + 4 * i);
            w32(t + total::CREDITS + 4 * i, now);
            add(t + total::CREDITS_ADDED + 4 * i, now.wrapping_sub(b));
        }
    }
    display(s, d, out);
    for i in 0..4 {
        w32(d + st::NEW_COINS + 4 * i, 0);
    }
    counted
}

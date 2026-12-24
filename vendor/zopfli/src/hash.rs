// Modified for Rustroller: compact distance links and two rolling hash chains.
use crate::util::{MASK, WINDOW};

pub struct Hash {
    head: Vec<u16>,
    back: Vec<u16>,
    pub same: Vec<u16>,
    base: usize,
    hash: u16,
}

impl Hash {
    pub fn new() -> Self {
        Self { head: vec![0; 2 * WINDOW], back: vec![0; 2 * WINDOW], same: vec![0; WINDOW], base: usize::MAX, hash: 0 }
    }

    pub fn reset_for(&mut self, data: &[u8], start: usize) {
        // Old links become unreachable as soon as we clear the heads.
        if self.base != usize::MAX {
            self.head.fill(0);
        }
        self.base = start.saturating_sub(WINDOW);
        self.same[self.base.wrapping_sub(1) & MASK] = 0;
        self.hash = 0;
        for &byte in data[self.base..].iter().take(2) {
            self.hash = self.hash << 5 ^ u16::from(byte);
        }
        for i in self.base..start {
            self.update(data, i);
        }
    }

    #[inline]
    pub fn update(&mut self, data: &[u8], pos: usize) {
        let slot = pos & MASK;
        if pos - self.base == WINDOW {
            // Rebase every window to keep positions in 16 bits.
            for entry in self.head.iter_mut() {
                *entry = entry.saturating_sub(WINDOW as u16);
            }
            self.base += WINDOW;
        }
        // Unset heads contain zero, so their distance terminates the chain.
        let time = (pos - self.base + WINDOW) as u16;
        let next = data.get(pos + 2).copied().unwrap_or(0);
        self.hash = (self.hash << 5 ^ u16::from(next)) & MASK as u16;
        self.back[2 * slot] = time - std::mem::replace(&mut self.head[2 * self.hash as usize], time);

        // Consecutive equal bytes after this one. The second chain uses
        // the run length to skip unproductive comparisons in repetitive data.
        let mut run = self.same[pos.wrapping_sub(1) & MASK].saturating_sub(1);
        while run < u16::MAX && data.get(pos + run as usize + 1) == Some(&data[pos]) {
            run += 1;
        }
        self.same[slot] = run;
        // XOR by 253 permutes the secondary buckets. For the common zero
        // run case, both heads land next to each other on one cache line.
        let secondary = self.hash ^ (run.wrapping_sub(3) & 255) ^ 253;
        self.back[2 * slot + 1] = time - std::mem::replace(&mut self.head[2 * secondary as usize + 1], time);
    }

    pub fn distance(&self, slot: usize, secondary: bool) -> usize {
        self.back[2 * slot + secondary as usize] as usize
    }
}

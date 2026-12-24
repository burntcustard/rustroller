// Rustroller generates the RFC 1951 length tables together at compile time.
// The final length (258) has its own symbol, without the five extra bits.
pub const LENGTHS: [(u16, u8, u8); 259] = {
    let mut table = [(0, 0, 0); 259];
    let mut n = 3;
    let mut symbol = 257;
    while n < 258 {
        let bits = length_symbol_extra_bits(symbol);
        let mut extra = 0;
        while extra < 1 << bits && n < 258 {
            table[n] = (symbol as u16, bits as u8, extra);
            extra += 1;
            n += 1;
        }
        symbol += 1;
    }
    table[258] = (285, 0, 0);
    table
};

pub const fn length_symbol(n: usize) -> usize {
    LENGTHS[n].0 as usize
}

pub const fn length_symbol_extra_bits(s: usize) -> u32 {
    if s == 285 { 0 } else { s.saturating_sub(261) as u32 / 4 }
}

pub const fn dist_symbol_extra_bits(s: usize) -> u32 {
    s.saturating_sub(2) as u32 / 2
}

pub const fn dist_symbol(dist: u16) -> u16 {
    if dist < 5 {
        return dist.wrapping_sub(1);
    }
    let l = (dist - 1).ilog2();
    l as u16 * 2 + (((dist - 1) >> (l - 1)) & 1)
}

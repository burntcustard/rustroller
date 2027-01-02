// Modified for Rustroller: pre-reverse canonical Huffman codes so the
// bit writer can append both symbols and extra fields least significant bit first.
#[derive(Clone, Copy, Default)]
pub struct Code {
    pub value: u32,
    pub bits: u32,
}

pub fn codes<const N: usize>(lengths: &[u32]) -> [Code; N] {
    let mut next = [0_u32; 16];
    for &len in lengths {
        next[len as usize] += 1;
    }
    let mut code = 0;
    for count in &mut next[1..] {
        let n = *count;
        *count = code;
        code = (code + n) << 1;
    }
    std::array::from_fn(|i| {
        let bits = lengths[i];
        if bits == 0 {
            return Code::default();
        }
        let entry = &mut next[bits as usize];
        let value = entry.reverse_bits() >> (32 - bits);
        *entry += 1;
        Code { value, bits }
    })
}

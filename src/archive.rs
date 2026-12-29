//! Deterministic ZIP32 with one DEFLATE stream named index.html.
//! Validate each stream against the exact page before writing the archive.

use miniz_oxide::inflate::{
    TINFLStatus,
    core::{DecompressorOxide, decompress, inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF},
};

pub const OVERHEAD: usize = 118;
const NAME: &[u8] = b"index.html";

pub fn archive(page: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
    let length = u32::try_from(page.len()).map_err(|_| "page too large for ZIP32")?;
    let compressed = u32::try_from(raw.len()).map_err(|_| "stream too large for ZIP32")?;
    let central_offset = compressed.checked_add(40).ok_or("ZIP32 offset overflow")?;

    let mut decoder = Box::<DecompressorOxide>::default();
    let mut decoded = vec![0; page.len()];
    let result = decompress(&mut decoder, raw, &mut decoded, 0, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF);
    if result != (TINFLStatus::Done, raw.len(), page.len()) || decoded != page {
        return Err("DEFLATE verification failed".into());
    }

    let mut out = Vec::with_capacity(raw.len() + OVERHEAD);
    let mut fields = Vec::with_capacity(26);
    for n in [20u16, 0, 8, 0, 33] {
        fields.extend(n.to_le_bytes());
    }
    for n in [crc32fast::hash(page), compressed, length] {
        fields.extend(n.to_le_bytes());
    }
    fields.extend((NAME.len() as u16).to_le_bytes());
    fields.extend(0u16.to_le_bytes());

    out.extend(*b"PK\x03\x04");
    out.extend_from_slice(&fields);
    out.extend_from_slice(NAME);
    out.extend_from_slice(raw);

    out.extend(*b"PK\x01\x02");
    out.extend(20u16.to_le_bytes());
    out.extend_from_slice(&fields);
    out.extend([0; 14]);
    out.extend_from_slice(NAME);

    out.extend(*b"PK\x05\x06");
    out.extend([0; 4]);
    out.extend([1, 0, 1, 0]);
    out.extend(56u32.to_le_bytes());
    out.extend(central_offset.to_le_bytes());
    out.extend([0; 2]);

    debug_assert_eq!(out.len(), raw.len() + OVERHEAD);
    Ok(out)
}

#[test]
fn verifies_the_winning_stream() {
    let mut raw = zopfli::PrefixCache::default().plan(b"abc").encode(b"abc");
    assert!(archive(b"xyz", &raw).is_err());
    assert!(archive(b"abc\0", &raw).is_err());

    let zip = archive(b"abc", &raw).unwrap();
    assert_eq!(zip.len(), OVERHEAD + raw.len());
    assert_eq!(&zip[30..40], NAME);
    assert_eq!(&zip[40..40 + raw.len()], raw);
    assert!(archive(b"abc", &raw[..raw.len() - 1]).is_err());
    raw.push(0);
    assert!(archive(b"abc", &raw).is_err());
}

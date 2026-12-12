//! NARC: the numbered-file archive most DS games pack their data in.

use crate::{bytes, Error, Result};

/// Returns the archive's members in order.
pub fn parse(data: &[u8]) -> Result<Vec<&[u8]>> {
    const WHAT: &str = "NARC archive";
    if bytes::slice(data, 0, 4, WHAT)? != b"NARC" {
        return Err(Error::Invalid(WHAT));
    }
    let header_len = bytes::u16(data, 12, WHAT)? as usize;

    // Three chunks follow: allocation table, names, file data.
    let chunk = |at: usize, magic: &[u8; 4]| -> Result<(usize, usize)> {
        if bytes::slice(data, at, 4, WHAT)? != magic {
            return Err(Error::Invalid(WHAT));
        }
        let size = bytes::u32(data, at + 4, WHAT)? as usize;
        if size < 8 {
            return Err(Error::Invalid(WHAT));
        }
        bytes::slice(data, at, size, WHAT)?;
        Ok((at, size))
    };
    let (fat, fat_size) = chunk(header_len, b"BTAF")?;
    let (names, names_size) = chunk(fat + fat_size, b"BTNF")?;
    let (image, image_size) = chunk(names + names_size, b"GMIF")?;
    let body = &data[image + 8..image + image_size];

    let count = bytes::u16(data, fat + 8, WHAT)? as usize;
    (0..count)
        .map(|i| {
            let start = bytes::u32(data, fat + 12 + i * 8, WHAT)? as usize;
            let end = bytes::u32(data, fat + 16 + i * 8, WHAT)? as usize;
            body.get(start..end).ok_or(Error::OutOfBounds(WHAT))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_members() {
        let mut d = b"NARC\xFE\xFF\x00\x01".to_vec();
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(&[16, 0, 3, 0]);
        d.extend_from_slice(b"BTAF");
        for v in [28u32, 2, 0, 3, 4, 6] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(b"BTNF");
        d.extend_from_slice(&8u32.to_le_bytes());
        d.extend_from_slice(b"GMIF");
        d.extend_from_slice(&16u32.to_le_bytes());
        d.extend_from_slice(b"abc.de..");
        assert_eq!(super::parse(&d).unwrap(), [&b"abc"[..], b"de"]);
    }
}

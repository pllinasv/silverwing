//! "Backward LZ" compression used for the ARM9 binary and overlays. It is
//! unpacked from the end towards the start, so it can be done in place.

use crate::{bytes, Error, Result};

pub fn decompress(packed: &[u8]) -> Result<Vec<u8>> {
    const WHAT: &str = "compressed data";
    let len = packed.len();
    if len < 8 {
        return Err(Error::Invalid(WHAT));
    }
    // Trailer: packed length (24 bits), trailer length (8 bits), size increase.
    let info = bytes::u32(packed, len - 8, WHAT)?;
    let extra = bytes::u32(packed, len - 4, WHAT)? as usize;
    if extra == 0 {
        return Ok(packed.to_vec());
    }
    let packed_len = (info & 0x00FF_FFFF) as usize;
    let trailer_len = (info >> 24) as usize;
    if trailer_len < 8 || trailer_len > packed_len || packed_len > len || extra > 0x100_0000 {
        return Err(Error::Invalid(WHAT));
    }

    let stop = len - packed_len; // everything before this is stored as is
    let mut src = len - trailer_len;
    let mut dst = len + extra;
    let mut out = packed.to_vec();
    out.resize(dst, 0);

    let take = |out: &[u8], src: &mut usize| -> Result<u8> {
        if *src <= stop {
            return Err(Error::Invalid(WHAT));
        }
        *src -= 1;
        Ok(out[*src])
    };

    while src > stop {
        let flags = take(&out, &mut src)?;
        for bit in (0..8).rev() {
            if src <= stop {
                break;
            }
            if flags & (1 << bit) == 0 {
                let byte = take(&out, &mut src)?;
                if dst <= src {
                    return Err(Error::Invalid(WHAT));
                }
                dst -= 1;
                out[dst] = byte;
            } else {
                let high = take(&out, &mut src)?;
                let low = take(&out, &mut src)?;
                let code = usize::from(high) << 8 | usize::from(low);
                let count = (code >> 12) + 3;
                let distance = (code & 0x0FFF) + 3;
                for _ in 0..count {
                    if dst <= stop || dst - 1 + distance >= out.len() {
                        return Err(Error::Invalid(WHAT));
                    }
                    dst -= 1;
                    out[dst] = out[dst + distance];
                }
            }
        }
    }
    if dst != stop {
        return Err(Error::Invalid(WHAT));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_a_long_run() {
        // "HD" kept, then 3 literals and two 18-byte copies: 41 bytes.
        let stream = [0b0001_1000u8, b'C', b'B', b'A', 0xF0, 0x00, 0xF0, 0x00];
        let trailer_len = 8u32;
        let mut packed = b"HD".to_vec();
        packed.extend(stream.iter().rev());
        let packed_len = stream.len() as u32 + trailer_len;
        packed.extend_from_slice(&(trailer_len << 24 | packed_len).to_le_bytes());
        let unpacked_len = 2 + 3 + 18 + 18;
        let extra = unpacked_len - (packed.len() as u32 + 4);
        packed.extend_from_slice(&extra.to_le_bytes());

        let out = decompress(&packed).unwrap();
        assert_eq!(&out[..2], b"HD");
        assert_eq!(out.len(), unpacked_len as usize);
        for (i, &byte) in out[2..].iter().rev().enumerate() {
            assert_eq!(byte, b"CBA"[i % 3]);
        }
    }

    #[test]
    fn zero_increase_means_not_compressed() {
        let data = [1, 2, 3, 4, 0, 0, 0, 0];
        assert_eq!(decompress(&data).unwrap(), data);
    }

    #[test]
    fn rejects_bad_trailer() {
        let mut data = vec![0; 16];
        data[8..12].copy_from_slice(&0x08FF_FFFFu32.to_le_bytes());
        data[12] = 1;
        assert!(decompress(&data).is_err());
    }
}

/// CRC-16 as used by the DS header and BIOS (reflected polynomial 0xA001).
pub fn crc16(data: &[u8]) -> u16 {
    crc16_from(0xFFFF, data)
}

/// The same checksum with another starting value.
pub fn crc16_from(mut crc: u16, data: &[u8]) -> u16 {
    for &byte in data {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            let carry = crc & 1;
            crc >>= 1;
            if carry != 0 {
                crc ^= 0xA001;
            }
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_value() {
        // Standard check value of CRC-16/MODBUS.
        assert_eq!(super::crc16(b"123456789"), 0x4B37);
    }
}

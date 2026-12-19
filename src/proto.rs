//! Tiny pure-Rust protobuf wire decoder for Antigravity conversation blobs.

#[derive(Debug, Clone)]
pub enum WireValue<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

pub fn read_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut val: u64 = 0;
    let mut shift: u32 = 0;
    while *pos < buf.len() {
        let b = buf[*pos];
        *pos += 1;
        val |= u64::from(b & 0x7f).checked_shl(shift)?;
        if b & 0x80 == 0 {
            return Some(val);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

pub fn decode_fields(buf: &[u8]) -> Vec<(u32, WireValue<'_>)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < buf.len() {
        let Some(tag) = read_varint(buf, &mut pos) else {
            break;
        };
        let field = (tag >> 3) as u32;
        if field == 0 {
            break;
        }
        match tag & 7 {
            0 => {
                let Some(v) = read_varint(buf, &mut pos) else {
                    break;
                };
                out.push((field, WireValue::Varint(v)));
            }
            1 => {
                if pos + 8 > buf.len() {
                    break;
                }
                pos += 8;
            }
            2 => {
                let Some(len) = read_varint(buf, &mut pos) else {
                    break;
                };
                let len = len as usize;
                let Some(end) = pos.checked_add(len) else {
                    break;
                };
                if end > buf.len() {
                    break;
                }
                out.push((field, WireValue::Bytes(&buf[pos..end])));
                pos = end;
            }
            5 => {
                if pos + 4 > buf.len() {
                    break;
                }
                pos += 4;
            }
            _ => break,
        }
    }
    out
}

/// Decodes a google.protobuf.Duration or Timestamp message ({f1: seconds, f2: nanos}) into ms.
pub fn decode_duration_ms(buf: &[u8]) -> Option<i64> {
    let mut secs: i64 = 0;
    let mut nanos: i64 = 0;
    let mut saw_any = false;
    for (f, v) in decode_fields(buf) {
        if let WireValue::Varint(n) = v {
            match f {
                1 => {
                    secs = n as i64;
                    saw_any = true;
                }
                2 => {
                    nanos = n as i64;
                    saw_any = true;
                }
                _ => {}
            }
        }
    }
    if !saw_any {
        return None;
    }
    Some(secs.saturating_mul(1000).saturating_add(nanos / 1_000_000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_duration_and_fields() {
        // f1=3 (varint), f2=73509800 (varint) => 3073ms
        let mut msg = Vec::new();
        msg.extend_from_slice(&[0x08, 0x03, 0x10]);
        let mut n = 73_509_800u64;
        while n >= 0x80 {
            msg.push(((n & 0x7f) as u8) | 0x80);
            n >>= 7;
        }
        msg.push(n as u8);
        assert_eq!(decode_duration_ms(&msg), Some(3073));
    }

    #[test]
    fn handles_truncated_safely() {
        assert!(decode_fields(&[0x12, 0x20, 0x01]).is_empty());
        assert_eq!(decode_duration_ms(&[]), None);
    }
}

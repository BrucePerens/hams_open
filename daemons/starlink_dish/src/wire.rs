// SPDX-License-Identifier: AGPL-3.0-or-later
//! Minimal protobuf wire reader and writer (varint, 64/32-bit, length-delimited).

// [@ANCHOR: starlink_dish_struct_value]
/// One decoded field value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value<'a> {
    /// Varint (ints, bools, enums).
    Varint(u64),
    /// Fixed 64-bit (double, fixed64).
    Fixed64(u64),
    /// Length-delimited (string, bytes, sub-message).
    Bytes(&'a [u8]),
    /// Fixed 32-bit (float, fixed32).
    Fixed32(u32),
}

impl Value<'_> {
    /// The value as a float (float or double fields).
    // [@ANCHOR: starlink_dish_wire_as_f64]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Fixed32(v) => Some(f32::from_bits(*v) as f64),
            Value::Fixed64(v) => Some(f64::from_bits(*v)),
            _ => None,
        }
    }
}

/// Split a message into (field number, value) pairs; None if it is not valid wire format.
// [@ANCHOR: starlink_dish_wire_fields]
pub fn fields(mut b: &[u8]) -> Option<Vec<(u32, Value<'_>)>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let (key, n) = varint(b)?;
        b = &b[n..];
        let num = u32::try_from(key >> 3).ok()?;
        let v = match key & 7 {
            0 => {
                let (v, n) = varint(b)?;
                b = &b[n..];
                Value::Varint(v)
            }
            1 => {
                let (head, rest) = b.split_at_checked(8)?;
                b = rest;
                Value::Fixed64(u64::from_le_bytes(head.try_into().ok()?))
            }
            2 => {
                let (len, n) = varint(b)?;
                b = &b[n..];
                let (head, rest) = b.split_at_checked(usize::try_from(len).ok()?)?;
                b = rest;
                Value::Bytes(head)
            }
            5 => {
                let (head, rest) = b.split_at_checked(4)?;
                b = rest;
                Value::Fixed32(u32::from_le_bytes(head.try_into().ok()?))
            }
            _ => return None,
        };
        out.push((num, v));
    }
    Some(out)
}

// [@ANCHOR: starlink_dish_wire_varint]
fn varint(b: &[u8]) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for (i, byte) in b.iter().enumerate().take(10) {
        v |= u64::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

/// Append a varint.
// [@ANCHOR: starlink_dish_wire_put_varint]
pub fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Append a varint field.
pub fn put_field_varint(out: &mut Vec<u8>, num: u32, v: u64) {
    put_varint(out, u64::from(num) << 3);
    put_varint(out, v);
}

/// Append a length-delimited field.
// [@ANCHOR: starlink_dish_wire_put_field_bytes]
pub fn put_field_bytes(out: &mut Vec<u8>, num: u32, data: &[u8]) {
    put_varint(out, u64::from(num) << 3 | 2);
    put_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

//! Unpacking of GRIB2 data sections: simple packing (template 5.0), complex packing (5.2) and
//! complex packing with spatial differencing (5.3), which GFS uses.
//!
//! The `grib` crate reads these too, but a single damaged byte made version 0.21.1 panic or ask
//! for 17 GB. This reader never holds more than the expected number of points. Octets are numbered
//! from one, as in the WMO tables.

/// The unsigned number in `count` octets starting at `first`.
pub fn uint(section: &[u8], first: usize, count: usize) -> Result<u32, String> {
    let bytes = section.get(first - 1..first - 1 + count).ok_or_else(|| format!("section ends before octet {first}"))?;
    Ok(bytes.iter().fold(0, |n, b| n << 8 | u32::from(*b)))
}

/// GRIB writes negative numbers as a sign bit followed by the magnitude.
pub fn int(section: &[u8], first: usize, count: usize) -> Result<i32, String> {
    let raw = uint(section, first, count)?;
    let sign = 1u32 << (count * 8 - 1);
    let magnitude = (raw & (sign - 1)) as i32;
    Ok(if raw & sign == 0 { magnitude } else { -magnitude })
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn take(&mut self, width: u32) -> Result<u32, String> {
        let mut out = 0u64;
        let mut left = width as usize;
        while left > 0 {
            let byte = *self.data.get(self.at / 8).ok_or("packed data ends early")?;
            let free = 8 - self.at % 8;
            let n = free.min(left);
            out = out << n | (u64::from(byte) >> (free - n) & ((1 << n) - 1));
            self.at += n;
            left -= n;
        }
        Ok(out as u32)
    }

    fn take_many(&mut self, count: usize, width: u32) -> Result<Vec<u32>, String> {
        let v = (0..count).map(|_| self.take(width)).collect::<Result<_, _>>()?;
        self.at = self.at.next_multiple_of(8);
        Ok(v)
    }
}

/// Unpacks sections 5 to 7 into `points` values; missing ones are NaN.
pub fn unpack(s5: &[u8], s6: &[u8], s7: &[u8], points: usize) -> Result<Vec<f32>, String> {
    let bitmap = match uint(s6, 6, 1)? {
        255 => None,
        0 => Some(s6.get(6..6 + points.div_ceil(8)).ok_or("bitmap ends early")?),
        n => return Err(format!("bitmap indicator {n} is not supported")),
    };
    let present = |i: usize| bitmap.is_none_or(|b| b[i / 8] >> (7 - i % 8) & 1 == 1);
    let packed = uint(s5, 6, 4)? as usize;
    if packed != (0..points).filter(|i| present(*i)).count() {
        return Err(format!("{packed} packed values do not fit the grid"));
    }
    let bits = uint(s5, 20, 1)?;
    if bits > 32 {
        return Err(format!("{bits} bits per value"));
    }
    let data = s7.get(5..).ok_or("data section is empty")?;
    let integers = match uint(s5, 10, 2)? {
        0 => {
            let mut b = Bits { data, at: 0 };
            (0..packed).map(|_| b.take(bits).map(|v| Some(i64::from(v)))).collect::<Result<Vec<_>, _>>()?
        }
        2 => groups(s5, data, packed, bits)?,
        3 => differences(s5, data, packed, bits)?,
        n => return Err(format!("packing {n} is not supported")),
    };
    let reference = f64::from(f32::from_bits(uint(s5, 12, 4)?));
    let (binary, decimal) = (int(s5, 16, 2)?, int(s5, 18, 2)?);
    // Beyond these limits a value could turn into NaN and pass for a missing one.
    if !reference.is_finite() || binary.abs() > 128 || decimal.abs() > 64 {
        return Err("scale factors are out of range".into());
    }
    let (binary, decimal) = (2f64.powi(binary), 10f64.powi(-decimal));
    let mut values = integers.into_iter().map(|x| x.map_or(f32::NAN, |x| ((reference + x as f64 * binary) * decimal) as f32));
    Ok((0..points).map(|i| if present(i) { values.next().unwrap_or(f32::NAN) } else { f32::NAN }).collect())
}

/// Complex packing: runs of values, each with its own reference and bit width.
fn groups(s5: &[u8], data: &[u8], packed: usize, bits: u32) -> Result<Vec<Option<i64>>, String> {
    let missing_kinds = uint(s5, 23, 1)?;
    if uint(s5, 22, 1)? != 1 || missing_kinds > 2 {
        return Err("this form of group splitting is not supported".into());
    }
    let count = uint(s5, 32, 4)? as usize;
    let (width_base, width_bits) = (uint(s5, 36, 1)?, uint(s5, 37, 1)?);
    let (length_base, length_step, last_length) = (uint(s5, 38, 4)?, uint(s5, 42, 1)?, uint(s5, 43, 4)?);
    let length_bits = uint(s5, 47, 1)?;
    if count == 0 || count > packed || width_bits > 32 || length_bits > 32 {
        return Err("group sizes are out of range".into());
    }
    let mut b = Bits { data, at: 0 };
    let references = b.take_many(count, bits)?;
    let widths = b.take_many(count, width_bits)?;
    let lengths = b.take_many(count, length_bits)?;

    let mut out = Vec::with_capacity(packed);
    for (i, reference) in references.into_iter().enumerate() {
        let width = u64::from(width_base) + u64::from(widths[i]);
        let length =
            if i + 1 == count { u64::from(last_length) } else { u64::from(length_base) + u64::from(length_step) * u64::from(lengths[i]) };
        if width > 32 || out.len() as u64 + length > packed as u64 {
            return Err("a group does not fit the grid".into());
        }
        // The highest codes mark missing values: one in kind 1, two in kind 2.
        let missing = |code: u32, width: u32| u64::from(code) + u64::from(missing_kinds) >= 1u64 << width && missing_kinds > 0;
        for _ in 0..length {
            let is_missing;
            let mut value = i64::from(reference);
            if width == 0 {
                is_missing = missing(reference, bits);
            } else {
                let code = b.take(width as u32)?;
                is_missing = missing(code, width as u32);
                value += i64::from(code);
            }
            out.push((!is_missing).then_some(value));
        }
    }
    if out.len() == packed { Ok(out) } else { Err(format!("groups hold {} of {packed} values", out.len())) }
}

/// Complex packing of first or second differences between neighbours.
fn differences(s5: &[u8], data: &[u8], packed: usize, bits: u32) -> Result<Vec<Option<i64>>, String> {
    let (order, octets) = (uint(s5, 48, 1)? as usize, uint(s5, 49, 1)? as usize);
    if !(1..=2).contains(&order) || !(1..=4).contains(&octets) {
        return Err("this form of spatial differencing is not supported".into());
    }
    let first: Vec<i64> = (0..order).map(|i| uint(data, 1 + i * octets, octets).map(i64::from)).collect::<Result<_, _>>()?;
    let minimum = i64::from(int(data, 1 + order * octets, octets)?);
    let mut out = groups(s5, &data[(order + 1) * octets..], packed, bits)?;
    let (mut before, mut last) = (0i64, 0i64);
    for (i, slot) in out.iter_mut().flatten().enumerate() {
        let value = match (first.get(i), order) {
            (Some(v), _) => *v,
            (None, 1) => last.wrapping_add(*slot + minimum),
            (None, _) => (*slot + minimum).wrapping_add(last.wrapping_mul(2)).wrapping_sub(before),
        };
        (before, last) = (last, value);
        *slot = value;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section5(packed: u32, template: u16, bits: u8, rest: &[u8]) -> Vec<u8> {
        let mut s = vec![0, 0, 0, 0, 5];
        s.extend(packed.to_be_bytes());
        s.extend(template.to_be_bytes());
        s.extend(10f32.to_be_bytes());
        s.extend([0x00, 0x01]); // two to the power of 1
        s.extend([0x80, 0x01]); // ten to the power of -(-1)
        s.extend([bits, 0]);
        s.extend(rest);
        s
    }

    /// Groups `[5 + 0..=3]` (2 bits, four values) and a constant 7 (three values).
    fn two_groups(missing_kinds: u8) -> Vec<u8> {
        [&[1, missing_kinds][..], &[0; 8], &2u32.to_be_bytes(), &[0, 2], &4u32.to_be_bytes(), &[1], &3u32.to_be_bytes(), &[1]].concat()
    }
    // References 5 and 7 in 3 bits, widths 2 and 0 in 2 bits, lengths 4+0 and (last) in 1 bit, values 0 1 2 3.
    const GROUP_DATA: [u8; 4] = [0b1011_1100, 0b1000_0000, 0b0000_0000, 0b0001_1011];

    fn section7(data: &[u8]) -> Vec<u8> {
        [&[0, 0, 0, 0, 7], data].concat()
    }

    const NO_BITMAP: [u8; 6] = [0, 0, 0, 6, 6, 255];

    fn physical(x: i32) -> f32 {
        (10 + 2 * x) as f32 * 10.0
    }

    #[test]
    fn signs_are_separate_from_the_magnitude() {
        assert_eq!(int(&[0x80, 0x05], 1, 2), Ok(-5));
        assert_eq!(int(&[0x00, 0x05], 1, 2), Ok(5));
        assert!(int(&[1], 1, 2).is_err());
    }

    #[test]
    fn simple_packing_applies_both_scale_factors() {
        let v = unpack(&section5(2, 0, 4, &[]), &NO_BITMAP, &section7(&[0x3f]), 2).unwrap();
        assert_eq!(v, [physical(3), physical(15)]);
    }

    #[test]
    fn a_bitmap_leaves_gaps_as_nan() {
        let v = unpack(&section5(2, 0, 4, &[]), &[0, 0, 0, 7, 6, 0, 0b0101_0000], &section7(&[0x3f]), 4).unwrap();
        assert!(v[0].is_nan() && v[2].is_nan());
        assert_eq!((v[1], v[3]), (physical(3), physical(15)));
    }

    #[test]
    fn complex_packing_reads_varying_and_constant_groups() {
        let v = unpack(&section5(7, 2, 3, &two_groups(0)), &NO_BITMAP, &section7(&GROUP_DATA), 7).unwrap();
        assert_eq!(v, [5, 6, 7, 8, 7, 7, 7].map(physical));
    }

    #[test]
    fn the_highest_codes_mark_missing_values() {
        let s5 = section5(7, 2, 3, &two_groups(1));
        let v = unpack(&s5, &NO_BITMAP, &section7(&GROUP_DATA), 7).unwrap();
        assert_eq!(v[..3], [5, 6, 7].map(physical));
        assert!(v[3..].iter().all(|x| x.is_nan()), "{v:?}");
    }

    #[test]
    fn second_differences_are_summed_up() {
        let s5 = section5(7, 3, 3, &[two_groups(0), vec![2, 1]].concat());
        // First values 1 and 2, minimum -6: the stored groups become differences 1, 2 and 1, 1, 1.
        let v = unpack(&s5, &NO_BITMAP, &section7(&[&[1, 2, 0x86][..], &GROUP_DATA].concat()), 7).unwrap();
        assert_eq!(v, [1, 2, 4, 8, 13, 19, 26].map(physical));
    }

    #[test]
    fn a_damaged_scale_factor_does_not_turn_values_into_gaps() {
        let mut s5 = section5(2, 0, 4, &[]);
        s5[11..15].copy_from_slice(&f32::NAN.to_be_bytes());
        assert!(unpack(&s5, &NO_BITMAP, &section7(&[0x3f]), 2).is_err());
    }

    #[test]
    fn oversized_groups_are_refused_before_memory_is_used() {
        let mut s5 = section5(7, 2, 3, &two_groups(0));
        s5[42..46].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(unpack(&s5, &NO_BITMAP, &section7(&GROUP_DATA), 7).unwrap_err().contains("does not fit"));
    }
}

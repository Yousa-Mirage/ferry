//! The base-30 numbers of SPSS portable (.por) files.
//!
//! A .por number is `[-] digits [. digits] [(+|-) exponent] /`, all in base 30 (`0-9`, `A-T`),
//! where the exponent is a power of 30. SPSS writes each value rounded to the number of
//! significant base-30 digits given in the file's precision record (IBM SPSS 25 uses 11),
//! drops trailing zeros, and uses the exponent for large magnitudes (`G9Q+4`).
//!
//! Reading them is exact: it takes the exact value of all the digits and rounds it to the
//! nearest double once.

const LOG2_30: f64 = 4.906_890_595_608_519;

pub(crate) fn digit_value(c: u8) -> Option<u32> {
    match c {
        b'0'..=b'9' => Some((c - b'0') as u32),
        b'A'..=b'T' => Some((c - b'A') as u32 + 10),
        _ => None,
    }
}

/// Parse a number without its '/' terminator (missing values, `*.`, are handled by the caller).
pub(crate) fn parse(chars: &[u8]) -> Result<f64, String> {
    let mut i = 0;
    let negative = chars.first() == Some(&b'-');
    if negative || chars.first() == Some(&b'+') {
        i = 1;
    }

    // value = mantissa * 30^(exp - fraction digits)
    let mut mant = Mantissa::Small(0);
    let mut scale: i64 = 0;
    let mut seen_point = false;
    while i < chars.len() {
        let c = chars[i];
        if c == b'+' || c == b'-' {
            break;
        }
        i += 1;
        if c == b'.' && !seen_point {
            seen_point = true;
            continue;
        }
        let d = digit_value(c).ok_or_else(|| format!("invalid base-30 digit '{}'", c as char))?;
        mant.push(d);
        if seen_point {
            scale -= 1;
        }
    }

    if i < chars.len() {
        let exp_neg = chars[i] == b'-';
        let mut exp: i64 = 0;
        for &c in &chars[i + 1..] {
            let d = digit_value(c)
                .ok_or_else(|| format!("invalid base-30 exponent digit '{}'", c as char))?;
            exp = exp.saturating_mul(30).saturating_add(d as i64);
        }
        scale = scale.saturating_add(if exp_neg { -exp } else { exp });
    }

    let v = mant.scale_to_f64(scale);
    Ok(if negative { -v } else { v })
}

enum Mantissa {
    Small(u128),
    Big(Big),
}

impl Mantissa {
    fn push(&mut self, d: u32) {
        match self {
            // below 2^122, `x * 30 + 29` stays below 2^127
            Mantissa::Small(x) if *x < (1u128 << 122) => *x = *x * 30 + d as u128,
            Mantissa::Small(x) => {
                let mut b = Big::from_u128(*x);
                b.mul_small(30);
                b.add_small(d);
                *self = Mantissa::Big(b);
            }
            Mantissa::Big(b) => {
                b.mul_small(30);
                b.add_small(d);
            }
        }
    }

    /// `self * 30^q`, rounded to the nearest double (ties to even).
    fn scale_to_f64(self, q: i64) -> f64 {
        let bits = match &self {
            Mantissa::Small(0) => return 0.0,
            Mantissa::Small(x) => 128 - x.leading_zeros() as i64,
            Mantissa::Big(b) if b.is_zero() => return 0.0,
            Mantissa::Big(b) => b.bit_len() as i64,
        };
        // the value lies in [2^(bits - 1 + q log2 30), 2^(bits + q log2 30))
        let log2_low = (bits - 1) as f64 + q as f64 * LOG2_30;
        if log2_low > 1025.0 {
            return f64::INFINITY;
        }
        if log2_low < -1080.0 {
            return 0.0;
        }

        // Exact for both operands, so one rounding: covers integers and short numbers.
        if let Mantissa::Small(x) = self {
            if x < (1u128 << 53) && q.unsigned_abs() <= 13 {
                let p = POW30_EXACT[q.unsigned_abs() as usize];
                return if q >= 0 { x as f64 * p } else { x as f64 / p };
            }
        }

        let mut big = match self {
            Mantissa::Small(x) => Big::from_u128(x),
            Mantissa::Big(b) => b,
        };
        if q >= 0 {
            big.mul_pow30(q as u64);
            big.round_to_f64(0, false)
        } else {
            // Keep at least 66 bits in the quotient, so the rounding bits are all there.
            let n = q.unsigned_abs();
            let shift = (66 + (n as f64 * LOG2_30).ceil() as i64 - bits).max(0);
            big.shl(shift as u64);
            let sticky = big.div_pow30(n);
            big.round_to_f64(-shift, sticky)
        }
    }
}

/// 30^k for k <= 13: exact doubles (30^13 = 15^13 * 2^13, and 15^13 < 2^53).
const POW30_EXACT: [f64; 14] = {
    let mut t = [1.0f64; 14];
    let mut k = 1;
    while k < 14 {
        t[k] = t[k - 1] * 30.0;
        k += 1;
    }
    t
};

// ─── Minimal big unsigned integer ─────────────────────────────────────────────

/// Little-endian base-2^32 limbs, no leading zero limbs.
struct Big(Vec<u32>);

impl Big {
    fn from_u128(mut x: u128) -> Self {
        let mut v = Vec::with_capacity(8);
        while x != 0 {
            v.push(x as u32);
            x >>= 32;
        }
        Big(v)
    }

    fn is_zero(&self) -> bool {
        self.0.is_empty()
    }

    fn trim(&mut self) {
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
    }

    fn bit_len(&self) -> u64 {
        match self.0.last() {
            None => 0,
            Some(&top) => self.0.len() as u64 * 32 - top.leading_zeros() as u64,
        }
    }

    fn mul_small(&mut self, m: u32) {
        let mut carry = 0u64;
        for limb in self.0.iter_mut() {
            let t = *limb as u64 * m as u64 + carry;
            *limb = t as u32;
            carry = t >> 32;
        }
        if carry != 0 {
            self.0.push(carry as u32);
        }
    }

    fn add_small(&mut self, a: u32) {
        let mut carry = a as u64;
        for limb in self.0.iter_mut() {
            if carry == 0 {
                return;
            }
            let t = *limb as u64 + carry;
            *limb = t as u32;
            carry = t >> 32;
        }
        if carry != 0 {
            self.0.push(carry as u32);
        }
    }

    /// `self *= 30^n`, in the largest power that fits a limb.
    fn mul_pow30(&mut self, mut n: u64) {
        while n >= 6 {
            self.mul_small(30u32.pow(6));
            n -= 6;
        }
        if n > 0 {
            self.mul_small(30u32.pow(n as u32));
        }
    }

    fn shl(&mut self, bits: u64) {
        if self.is_zero() || bits == 0 {
            return;
        }
        let limbs = (bits / 32) as usize;
        let r = (bits % 32) as u32;
        if r != 0 {
            let mut carry = 0u32;
            for limb in self.0.iter_mut() {
                let next = *limb >> (32 - r);
                *limb = (*limb << r) | carry;
                carry = next;
            }
            if carry != 0 {
                self.0.push(carry);
            }
        }
        if limbs > 0 {
            self.0.splice(0..0, std::iter::repeat_n(0, limbs));
        }
    }

    /// `self /= d`, returning the remainder.
    fn div_small(&mut self, d: u32) -> u32 {
        let mut rem = 0u64;
        for limb in self.0.iter_mut().rev() {
            let cur = (rem << 32) | *limb as u64;
            *limb = (cur / d as u64) as u32;
            rem = cur % d as u64;
        }
        self.trim();
        rem as u32
    }

    /// `self = floor(self / 30^n)`; true if the division was inexact. Floors compose:
    /// floor(floor(x / a) / b) = floor(x / ab).
    fn div_pow30(&mut self, mut n: u64) -> bool {
        let mut inexact = false;
        while n >= 6 {
            inexact |= self.div_small(30u32.pow(6)) != 0;
            n -= 6;
        }
        if n > 0 {
            inexact |= self.div_small(30u32.pow(n as u32)) != 0;
        }
        inexact
    }

    fn bit(&self, i: u64) -> bool {
        let limb = (i / 32) as usize;
        limb < self.0.len() && (self.0[limb] >> (i % 32)) & 1 == 1
    }

    fn any_bits_below(&self, i: u64) -> bool {
        let limb = (i / 32) as usize;
        if self.0[..limb.min(self.0.len())].iter().any(|&l| l != 0) {
            return true;
        }
        let r = i % 32;
        limb < self.0.len() && r > 0 && self.0[limb] & ((1u32 << r) - 1) != 0
    }

    /// Bits `[from, from + 64)` as a u64.
    fn bits_from(&self, from: u64) -> u64 {
        let limb = (from / 32) as usize;
        let r = from % 32;
        let get = |i: usize| self.0.get(i).copied().unwrap_or(0) as u128;
        let window = get(limb) | get(limb + 1) << 32 | get(limb + 2) << 64;
        (window >> r) as u64
    }

    /// `self * 2^exp2`, plus a nonzero amount below the lowest bit if `sticky`, rounded to the
    /// nearest double (ties to even).
    fn round_to_f64(&self, exp2: i64, sticky: bool) -> f64 {
        let len = self.bit_len() as i64;
        if len == 0 {
            return 0.0;
        }
        let mut lsb = (len + exp2 - 53).max(-1074);
        let shift = lsb - exp2;
        let mut mant;
        if shift <= 0 {
            // fits in 53 bits as it is
            mant = self.bits_from(0) << (-shift);
        } else {
            let shift = shift as u64;
            mant = self.bits_from(shift);
            let half = self.bit(shift - 1);
            let rest = sticky || self.any_bits_below(shift - 1);
            if half && (rest || mant & 1 == 1) {
                mant += 1;
                if mant == 1 << 53 {
                    mant >>= 1;
                    lsb += 1;
                }
            }
        }
        if lsb > 1023 - 52 {
            return f64::INFINITY;
        }
        // both factors exact and the product representable: no further rounding
        mant as f64 * pow2(lsb)
    }
}

/// 2^e for -1074 <= e <= 1023, built from its bits.
fn pow2(e: i64) -> f64 {
    if e >= -1022 {
        f64::from_bits(((e + 1023) as u64) << 52)
    } else {
        f64::from_bits(1u64 << (e + 1074))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_spss_written_values() {
        // from tests/spss/data/sample.por, written by IBM SPSS 25
        assert_eq!(parse(b"1.3").unwrap(), 1.1);
        assert_eq!(parse(b"1.6").unwrap(), 1.2);
        assert_eq!(parse(b"-13A.9").unwrap(), -1000.3);
        assert_eq!(parse(b"G9Q+4").unwrap(), 11_903_760_000.0);
        assert_eq!(parse(b"0.F").unwrap(), 0.5);
        assert_eq!(parse(b".F").unwrap(), 0.5);
        assert_eq!(parse(b"F-1").unwrap(), 0.5);
        assert_eq!(parse(b"0").unwrap(), 0.0);
        assert_eq!(parse(b"1+TT").unwrap(), f64::INFINITY);
        assert_eq!(parse(b"1-TT").unwrap(), 0.0);
        assert!(parse(b"1.2.3").is_err());
        assert!(parse(b"1U").is_err());
    }

    #[test]
    fn long_fractions_round_correctly() {
        // 1/29 = 0.111... in base 30; 60 digits of it must still give the nearest double
        let s = format!("0.{}", "1".repeat(60));
        assert_eq!(parse(s.as_bytes()).unwrap(), 1.0 / 29.0);
        // and with an exponent on top
        let s = format!("0.{}+2", "1".repeat(50));
        assert!((parse(s.as_bytes()).unwrap() - 900.0 / 29.0).abs() < 1e-12);
    }

    /// `n * 2^e` written with all of its digits. One digit at a time, so slow,
    /// but simple. Below 1, 2^e is 15^-e / 30^-e.
    fn all_digits(n: u64, e: i64) -> String {
        // The lowest digit first.
        let mut digits = Vec::new();
        let mut rest = n;
        while rest > 0 {
            digits.push((rest % 30) as u32);
            rest /= 30;
        }
        let factor = if e < 0 { 15 } else { 2 };
        for _ in 0..e.unsigned_abs() {
            let mut carry = 0;
            for digit in &mut digits {
                carry += *digit * factor;
                *digit = carry % 30;
                carry /= 30;
            }
            if carry > 0 {
                digits.push(carry);
            }
        }
        let text = |digits: &[u32]| -> String {
            let digits = digits.iter().rev();
            digits
                .map(|&d| char::from_digit(d, 30).unwrap().to_ascii_uppercase())
                .collect()
        };
        if e >= 0 {
            return text(&digits);
        }
        let exponent = e.unsigned_abs() as u32;
        let exponent = [exponent % 30, exponent / 30 % 30, exponent / 900];
        format!("{}-{}", text(&digits), text(&exponent))
    }

    #[test]
    fn numbers_are_rounded_to_the_nearest_double() {
        let mut values = vec![
            f64::from_bits(1),
            f64::from_bits((1 << 52) - 1),
            f64::MIN_POSITIVE,
            f64::MAX,
            f64::EPSILON,
            0.1,
            1.0 / 3.0,
            1e-310,
            (1u64 << 53) as f64 - 1.0,
            1e17,
        ];
        let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
        while values.len() < 300 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let v = f64::from_bits(s & !(1 << 63));
            if v.is_finite() && v != 0.0 {
                values.push(v);
            }
        }
        for v in values {
            let fraction = v.to_bits() & ((1 << 52) - 1);
            let (m, e) = match (v.to_bits() >> 52) as i64 {
                0 => (fraction, -1074),
                biased => (fraction | (1 << 52), biased - 1075),
            };
            let next = f64::from_bits(v.to_bits() + 1);
            let read = |digits: &str| parse(digits.as_bytes()).unwrap();

            assert_eq!(read(&all_digits(m, e)), v, "{v:e}");
            // Halfway to the next double, the even one of the two.
            let half = all_digits(2 * m + 1, e - 1);
            assert_eq!(read(&half), if m % 2 == 0 { v } else { next }, "{v:e}");
            // A bit below that, and above it by a digit after all the others.
            assert_eq!(read(&all_digits(8 * m + 3, e - 3)), v, "{v:e}");
            let above = match half.split_once('-') {
                Some((digits, exponent)) => format!("{digits}.1-{exponent}"),
                None => format!("{half}.1"),
            };
            assert_eq!(read(&above), next, "{v:e}");
        }
    }

    #[test]
    fn zeros_at_the_end_change_nothing() {
        // Numbers of few digits are read in another way than those of many.
        let zeros = "0".repeat(40);
        for n in 1..5000u64 {
            let digits = all_digits(n * 7919, 0);
            for point in 0..=digits.len() {
                let short = format!("{}.{}", &digits[..point], &digits[point..]);
                let long = format!("{short}{zeros}");
                assert_eq!(
                    parse(short.as_bytes()).unwrap(),
                    parse(long.as_bytes()).unwrap(),
                    "{short}"
                );
            }
        }
    }
}

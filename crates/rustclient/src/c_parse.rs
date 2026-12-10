//! Number parsing with the C library's leniency: the game library reads
//! entity keys with `atoi`, `atof` and `sscanf`, so a value with trailing
//! junk still yields its leading number.

/// C's `atoi`: optional leading spaces and sign, then digits up to the
/// first other character; 0 when there are none.
pub fn atoi(text: &str) -> i32 {
    let text = text.trim_start();
    let (sign, digits) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };

    let value = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i32, |value, digit| {
            value.wrapping_mul(10).wrapping_add(i32::from(digit - b'0'))
        });

    sign * value
}

/// C's `atof` for plain decimal numbers: the longest leading part that
/// reads as one; 0 when there is none.
pub fn atof(text: &str) -> f32 {
    leading_float(text.trim_start()).map_or(0.0, |(value, _)| value)
}

/// `sscanf(text, "%f %f %f")`: up to three leading numbers, the missing ones
/// left at 0.
pub fn vector(text: &str) -> [f32; 3] {
    let mut out = [0.0; 3];
    let mut rest = text;

    for slot in &mut out {
        let Some((value, after)) = leading_float(rest.trim_start()) else {
            break;
        };
        *slot = value;
        rest = after;
    }

    out
}

/// Reads `[sign] digits [. digits] [e [sign] digits]` from the start.
fn leading_float(text: &str) -> Option<(f32, &str)> {
    let bytes = text.as_bytes();
    let digits_from = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };

    let mut end = usize::from(matches!(bytes.first(), Some(b'-' | b'+')));
    let integer_end = digits_from(end);
    let mut has_digits = integer_end > end;
    end = integer_end;

    if bytes.get(end) == Some(&b'.') {
        let fraction_end = digits_from(end + 1);
        has_digits |= fraction_end > end + 1;
        end = fraction_end;
    }
    if !has_digits {
        return None;
    }

    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'-' | b'+')));
        let exponent_end = digits_from(end + 1 + sign);
        if exponent_end > end + 1 + sign {
            end = exponent_end;
        }
    }

    Some((text[..end].parse().ok()?, &text[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atoi_reads_the_leading_number() {
        assert_eq!(atoi(" 32abc"), 32);
        assert_eq!(atoi("-5"), -5);
        assert_eq!(atoi("x"), 0);
        assert_eq!(atoi(""), 0);
    }

    #[test]
    fn atof_reads_the_leading_number() {
        assert_eq!(atof(" 1.5x"), 1.5);
        assert_eq!(atof("-.25"), -0.25);
        assert_eq!(atof("3."), 3.0);
        assert_eq!(atof("2e2"), 200.0);
        assert_eq!(atof("2e"), 2.0);
        assert_eq!(atof("."), 0.0);
    }

    #[test]
    fn vector_keeps_missing_components_at_zero() {
        assert_eq!(vector("1 -2.5 3"), [1.0, -2.5, 3.0]);
        assert_eq!(vector("4 5"), [4.0, 5.0, 0.0]);
        assert_eq!(vector("7 x 9"), [7.0, 0.0, 0.0]);
    }
}

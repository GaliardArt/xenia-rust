//! A C `printf` formatter for guest calls (`_vsnprintf`, `sprintf`, ...). The Xbox 360 CRT follows
//! the Windows CRT format syntax: flags `-+ #0`, width, precision, length `h l ll I64 w`, and the
//! conversions `d i u x X o c s S p f e g %`.

/// Where a conversion takes its next argument from.
pub trait PrintfArguments {
    /// The next integer or pointer argument (64-bit slot; callers use the low bits they need).
    fn next_integer(&mut self) -> u64;
    /// The next floating-point argument.
    fn next_double(&mut self) -> f64;
    /// A NUL-terminated narrow string at `address`.
    fn narrow_string(&mut self, address: u32) -> Vec<u8>;
    /// A NUL-terminated UTF-16 string at `address`, as code units.
    fn wide_string(&mut self, address: u32) -> Vec<u16>;
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alternate: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
    long: bool,
    long_long: bool,
    short: bool,
    wide: bool,
}

fn units(text: &[u8]) -> Vec<u16> {
    text.iter().map(|byte| u16::from(*byte)).collect()
}

fn pad(mut body: Vec<u16>, spec: &Spec, numeric: bool) -> Vec<u16> {
    if body.len() >= spec.width {
        return body;
    }
    let fill = spec.width - body.len();
    if spec.left {
        body.extend(std::iter::repeat_n(u16::from(b' '), fill));
        return body;
    }
    let mut at = 0;
    let mut filler = b' ';
    if spec.zero && numeric {
        filler = b'0';
        let is = |unit: Option<&u16>, set: &[u8]| {
            unit.is_some_and(|unit| set.iter().any(|byte| u16::from(*byte) == *unit))
        };
        at = body
            .iter()
            .take_while(|unit| is(Some(unit), b"-+ "))
            .count();
        if is(body.get(at), b"0") && is(body.get(at + 1), b"xX") {
            at += 2;
        }
    }
    body.splice(at..at, std::iter::repeat_n(u16::from(filler), fill));
    body
}

fn format_float(value: f64, conversion: u8, precision: Option<usize>, spec: &Spec) -> Vec<u8> {
    let mut text = if value.is_nan() {
        "nan".to_owned()
    } else if value.is_infinite() {
        if value < 0.0 { "-inf" } else { "inf" }.to_owned()
    } else {
        let precision = precision.unwrap_or(6);
        match conversion {
            b'f' | b'F' => format!("{value:.precision$}"),
            b'e' | b'E' => {
                let text = format!("{value:.precision$e}");
                // Rust prints `1.5e2`; C prints `1.5e+02`.
                let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
                let exponent: i32 = exponent.parse().unwrap_or(0);
                let sign = if exponent < 0 { '-' } else { '+' };
                format!("{mantissa}e{sign}{:02}", exponent.abs())
            }
            _ => {
                let precision = precision.max(1);
                let magnitude = if value == 0.0 {
                    0
                } else {
                    value.abs().log10().floor() as i32
                };
                if magnitude < -4 || magnitude >= precision as i32 {
                    let text = format!("{value:.prec$e}", prec = precision - 1);
                    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
                    let mantissa = if mantissa.contains('.') && !spec.alternate {
                        mantissa.trim_end_matches('0').trim_end_matches('.')
                    } else {
                        mantissa
                    };
                    let exponent: i32 = exponent.parse().unwrap_or(0);
                    let sign = if exponent < 0 { '-' } else { '+' };
                    format!("{mantissa}e{sign}{:02}", exponent.abs())
                } else {
                    let decimals = (precision as i32 - 1 - magnitude).max(0) as usize;
                    let text = format!("{value:.decimals$}");
                    if text.contains('.') && !spec.alternate {
                        text.trim_end_matches('0').trim_end_matches('.').to_owned()
                    } else {
                        text
                    }
                }
            }
        }
    };
    if conversion.is_ascii_uppercase() {
        text = text.to_uppercase();
    }
    if !text.starts_with('-') {
        if spec.plus {
            text.insert(0, '+');
        } else if spec.space {
            text.insert(0, ' ');
        }
    }
    text.into_bytes()
}

/// Formats `format` with `arguments`; the result is the raw bytes (no terminator).
pub fn format_printf(format: &[u8], arguments: &mut dyn PrintfArguments) -> Vec<u8> {
    format_units(&units(format), false, arguments)
        .into_iter()
        .map(|unit| unit as u8)
        .collect()
}

/// The same for the wide functions (`vswprintf`, ...), whose `%s` and `%c` are wide.
pub fn format_wide_printf(format: &[u16], arguments: &mut dyn PrintfArguments) -> Vec<u16> {
    format_units(format, true, arguments)
}

fn format_units(text: &[u16], wide: bool, arguments: &mut dyn PrintfArguments) -> Vec<u16> {
    let mut out = Vec::new();
    // Everything in a conversion is ASCII; other characters are only copied.
    let format: Vec<u8> = text
        .iter()
        .map(|unit| u8::try_from(*unit).unwrap_or(b'?'))
        .collect();
    let mut index = 0;
    while index < format.len() {
        let byte = format[index];
        index += 1;
        if byte != b'%' {
            out.push(text[index - 1]);
            continue;
        }
        let mut spec = Spec::default();
        while let Some(&flag) = format.get(index) {
            match flag {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alternate = true,
                b'0' => spec.zero = true,
                _ => break,
            }
            index += 1;
        }
        if format.get(index) == Some(&b'*') {
            let width = arguments.next_integer() as u32 as i32;
            spec.left |= width < 0;
            spec.width = width.unsigned_abs() as usize;
            index += 1;
        } else {
            while let Some(digit) = format.get(index).filter(|byte| byte.is_ascii_digit()) {
                spec.width = spec.width * 10 + usize::from(digit - b'0');
                index += 1;
            }
        }
        if format.get(index) == Some(&b'.') {
            index += 1;
            if format.get(index) == Some(&b'*') {
                let precision = arguments.next_integer() as u32 as i32;
                spec.precision = usize::try_from(precision).ok();
                index += 1;
            } else {
                let mut precision = 0;
                while let Some(digit) = format.get(index).filter(|byte| byte.is_ascii_digit()) {
                    precision = precision * 10 + usize::from(digit - b'0');
                    index += 1;
                }
                spec.precision = Some(precision);
            }
        }
        loop {
            match format.get(index) {
                Some(b'l') => {
                    if spec.long {
                        spec.long_long = true;
                    }
                    spec.long = true;
                }
                Some(b'h') => spec.short = true,
                Some(b'w') => spec.wide = true,
                Some(b'L' | b'j' | b'z' | b't') => spec.long_long = true,
                Some(b'I') if format[index..].starts_with(b"I64") => {
                    spec.long_long = true;
                    index += 2;
                }
                _ => break,
            }
            index += 1;
        }
        let Some(&conversion) = format.get(index) else {
            break;
        };
        index += 1;
        let body = match conversion {
            b'%' => vec![u16::from(b'%')],
            b'c' | b'C' => {
                let character = arguments.next_integer() as u16;
                if wide {
                    vec![character]
                } else {
                    vec![character & 0xFF]
                }
            }
            b's' | b'S' => {
                let address = arguments.next_integer() as u32;
                let wide_argument =
                    spec.wide || spec.long || !spec.short && wide == (conversion == b's');
                let mut text = if address == 0 {
                    units(b"(null)")
                } else if wide_argument {
                    let mut text = arguments.wide_string(address);
                    if !wide {
                        for unit in text.iter_mut().filter(|unit| **unit >= 0x80) {
                            *unit = u16::from(b'?');
                        }
                    }
                    text
                } else {
                    units(&arguments.narrow_string(address))
                };
                if let Some(limit) = spec.precision {
                    text.truncate(limit);
                }
                pad(text, &spec, false)
            }
            b'd' | b'i' => {
                let raw = arguments.next_integer();
                let value = if spec.long_long {
                    raw as i64
                } else if spec.short {
                    i64::from(raw as u16 as i16)
                } else {
                    i64::from(raw as u32 as i32)
                };
                let mut digits = value.unsigned_abs().to_string();
                if let Some(precision) = spec.precision {
                    while digits.len() < precision {
                        digits.insert(0, '0');
                    }
                }
                let sign = if value < 0 {
                    "-"
                } else if spec.plus {
                    "+"
                } else if spec.space {
                    " "
                } else {
                    ""
                };
                let zero = spec.zero && spec.precision.is_none();
                pad(
                    units(format!("{sign}{digits}").as_bytes()),
                    &Spec { zero, ..spec },
                    true,
                )
            }
            b'u' | b'x' | b'X' | b'o' | b'p' => {
                let raw = arguments.next_integer();
                let value = if spec.long_long {
                    raw
                } else if spec.short {
                    u64::from(raw as u16)
                } else {
                    u64::from(raw as u32)
                };
                let mut digits = match conversion {
                    b'u' => value.to_string(),
                    b'x' => format!("{value:x}"),
                    b'X' => format!("{value:X}"),
                    b'o' => format!("{value:o}"),
                    _ => format!("{:08X}", value as u32),
                };
                if let Some(precision) = spec.precision {
                    while digits.len() < precision {
                        digits.insert(0, '0');
                    }
                }
                if spec.alternate && value != 0 {
                    match conversion {
                        b'x' => digits.insert_str(0, "0x"),
                        b'X' => digits.insert_str(0, "0X"),
                        b'o' => digits.insert(0, '0'),
                        _ => {}
                    }
                }
                let zero = spec.zero && spec.precision.is_none();
                pad(units(digits.as_bytes()), &Spec { zero, ..spec }, true)
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
                let value = arguments.next_double();
                let text = format_float(value, conversion, spec.precision, &spec);
                pad(units(&text), &spec, true)
            }
            other => units(&[b'%', other]),
        };
        out.extend_from_slice(&body);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Args {
        integers: Vec<u64>,
        doubles: Vec<f64>,
        strings: Vec<(u32, &'static str)>,
    }

    impl PrintfArguments for Args {
        fn next_integer(&mut self) -> u64 {
            self.integers.remove(0)
        }
        fn next_double(&mut self) -> f64 {
            self.doubles.remove(0)
        }
        fn narrow_string(&mut self, address: u32) -> Vec<u8> {
            self.strings
                .iter()
                .find(|(at, _)| *at == address)
                .map(|(_, text)| text.as_bytes().to_vec())
                .unwrap_or_default()
        }
        fn wide_string(&mut self, address: u32) -> Vec<u16> {
            self.narrow_string(address)
                .into_iter()
                .map(u16::from)
                .collect()
        }
    }

    fn run(format: &str, integers: &[u64], doubles: &[f64]) -> String {
        let mut args = Args {
            integers: integers.to_vec(),
            doubles: doubles.to_vec(),
            strings: vec![(0x100, "abc")],
        };
        String::from_utf8(format_printf(format.as_bytes(), &mut args)).unwrap()
    }

    #[test]
    fn integers_strings_and_padding() {
        assert_eq!(
            run("%d|%5d|%-5d|%05d", &[7, 7, 7, 7], &[]),
            "7|    7|7    |00007"
        );
        assert_eq!(run("%d", &[0xFFFF_FFFF], &[]), "-1");
        assert_eq!(
            run("%u %x %X %#x %08X", &[5, 255, 255, 255, 0xBEEF], &[]),
            "5 ff FF 0xff 0000BEEF"
        );
        assert_eq!(
            run("[%s] [%6s] [%.2s]", &[0x100, 0x100, 0x100], &[]),
            "[abc] [   abc] [ab]"
        );
        assert_eq!(run("%c%%", &[65], &[]), "A%");
        assert_eq!(run("%lld", &[0xFFFF_FFFF_FFFF_FFFF], &[]), "-1");
        assert_eq!(run("%*d", &[4, 9], &[]), "   9");
    }

    #[test]
    fn wide_formats_take_wide_strings_and_keep_every_character() {
        let mut args = Args {
            integers: vec![0x8200_0000, 0x100, 0x200, 0x100, 0x20AC],
            doubles: vec![],
            strings: vec![(0x100, "media"), (0x200, "a.xur")],
        };
        let format: Vec<u16> = "s://%X,%s#%s \u{e9}\u{4e2d}|%7S|%c"
            .encode_utf16()
            .collect();
        let text = format_wide_printf(&format, &mut args);
        assert_eq!(
            String::from_utf16(&text).unwrap(),
            "s://82000000,media#a.xur \u{e9}\u{4e2d}|  media|\u{20ac}"
        );
        assert_eq!(
            run("%05d|%#06x", &[(-7_i64) as u64, 0xFF], &[]),
            "-0007|0x00ff"
        );
    }

    #[test]
    fn floating_point() {
        assert_eq!(run("%f", &[], &[1.5]), "1.500000");
        assert_eq!(run("%.2f|%8.3f", &[], &[2.71, 2.0]), "2.71|   2.000");
        assert_eq!(run("%e", &[], &[1500.0]), "1.500000e+03");
        assert_eq!(run("%g %g", &[], &[0.5, 1_000_000.0]), "0.5 1e+06");
    }
}

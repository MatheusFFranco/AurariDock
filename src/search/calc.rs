//! Sums and inline unit/currency/color/base conversions typed into Search.

/// A structured answer returned by [`convert`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConvertResult {
    pub display: String,
    pub copy_value: String,
    pub detail: String,
}

/// Converts units, live currency, colours, numeric bases, or generates a UUID v4.
pub fn convert(text: &str, rates: Option<&crate::services::currency::Rates>) -> Option<ConvertResult> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "uuid" | "uuid4") {
        let id = gen_uuid_v4();
        return Some(ConvertResult { display: id.clone(), copy_value: id, detail: "UUID v4".into() });
    }

    let (lhs_raw, rhs_raw) = split_conversion(trimmed)?;
    let lhs = lhs_raw.trim();
    let rhs = rhs_raw.trim().to_ascii_lowercase();
    if lhs.is_empty() || rhs.is_empty() {
        return None;
    }

    // Colour conversions
    if lhs.starts_with('#')
        && let Some(c) = crate::config::Rgba::parse_hex(lhs)
    {
        return match rhs.as_str() {
            "rgb" => {
                let s = format!("rgb({}, {}, {})", c.0, c.1, c.2);
                Some(ConvertResult { display: s.clone(), copy_value: s, detail: format!("#{:02X}{:02X}{:02X} → RGB", c.0, c.1, c.2) })
            }
            "hsl" => {
                let (h, s, l) = rgb_to_hsl(c.0, c.1, c.2);
                let out = format!("hsl({h}, {s}%, {l}%)");
                Some(ConvertResult { display: out.clone(), copy_value: out, detail: format!("#{:02X}{:02X}{:02X} → HSL", c.0, c.1, c.2) })
            }
            _ => None,
        };
    }
    if let Some(inner) = lhs.to_ascii_lowercase().strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        if rhs == "hex" {
            let parts: Vec<u8> = inner.split(',').filter_map(|p| p.trim().parse::<u8>().ok()).collect();
            if parts.len() == 3 {
                let hex = format!("#{:02X}{:02X}{:02X}", parts[0], parts[1], parts[2]);
                return Some(ConvertResult { display: hex.clone(), copy_value: hex, detail: "RGB → HEX".into() });
            }
        }
        return None;
    }

    // Numeric base conversions
    let lhs_l = lhs.to_ascii_lowercase();
    if let Some(hex_digits) = lhs_l.strip_prefix("0x")
        && rhs == "dec"
        && let Ok(n) = u128::from_str_radix(hex_digits, 16)
    {
        let s = n.to_string();
        return Some(ConvertResult { display: s.clone(), copy_value: s, detail: "HEX → DEC".into() });
    }
    if let Some(bin_digits) = lhs_l.strip_prefix("0b")
        && rhs == "dec"
        && let Ok(n) = u128::from_str_radix(bin_digits, 2)
    {
        let s = n.to_string();
        return Some(ConvertResult { display: s.clone(), copy_value: s, detail: "BIN → DEC".into() });
    }
    if matches!(rhs.as_str(), "hex" | "bin")
        && lhs.chars().all(|c| c.is_ascii_digit())
        && let Ok(n) = lhs.parse::<u128>()
    {
        let s = if rhs == "hex" { format!("0x{n:X}") } else { format!("0b{n:b}") };
        let detail = if rhs == "hex" { "DEC → HEX" } else { "DEC → BIN" };
        return Some(ConvertResult { display: s.clone(), copy_value: s, detail: detail.into() });
    }

    // Value + unit/currency conversion
    let (val, from_raw) = split_num_unit(lhs)?;
    let from = from_raw.trim().to_ascii_lowercase();
    if from.is_empty() || !val.is_finite() {
        return None;
    }

    if let Some(r) = convert_temp(val, &from, &rhs) {
        let unit = temp_label(&rhs);
        let num = fmt_unit(r);
        let display = format!("{num} {unit}");
        return Some(ConvertResult { display, copy_value: num, detail: format!("{} → {}", temp_label(&from), unit) });
    }

    if let Some(r) = convert_currency(val, &from, &rhs, rates) {
        let num = format!("{r:.2}");
        let up_from = from.to_ascii_uppercase();
        let up_to = rhs.to_ascii_uppercase();
        let updated = rates.map_or("", |rt| rt.updated.as_str());
        let detail = if updated.is_empty() {
            format!("{up_from}/{up_to}")
        } else {
            format!("{up_from}/{up_to} · {updated}")
        };
        return Some(ConvertResult { display: format!("{num} {up_to}"), copy_value: num, detail });
    }

    let (fk, fb) = linear_unit(&from)?;
    let (tk, tb) = linear_unit(&rhs)?;
    if fk != tk {
        return None;
    }
    let out = val * fb / tb;
    let num = fmt_unit(out);
    Some(ConvertResult {
        display: format!("{num} {rhs}"),
        copy_value: num,
        detail: format!("{from} → {rhs}"),
    })
}

fn split_conversion(s: &str) -> Option<(&str, &str)> {
    if let Some((a, b)) = s.split_once("->") {
        return Some((a, b));
    }
    let lower = s.to_ascii_lowercase();
    for kw in [" to ", " in ", " em ", " para "] {
        if let Some(idx) = lower.rfind(kw) {
            return Some((&s[..idx], &s[idx + kw.len()..]));
        }
    }
    None
}

fn split_num_unit(s: &str) -> Option<(f64, &str)> {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let start_digits = i;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.' || bytes[i] == b',') {
        i += 1;
    }
    if i == start_digits {
        return None;
    }
    let num_str = s[..i].replace(',', ".");
    let val = num_str.parse::<f64>().ok()?;
    Some((val, &s[i..]))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UnitKind {
    Length,
    Mass,
    Css,
    Data,
    Speed,
}

fn linear_unit(u: &str) -> Option<(UnitKind, f64)> {
    use UnitKind::*;
    Some(match u {
        "mm" => (Length, 0.001),
        "cm" => (Length, 0.01),
        "m" => (Length, 1.0),
        "km" => (Length, 1000.0),
        "in" | "inch" | "inches" => (Length, 0.0254),
        "ft" | "foot" | "feet" => (Length, 0.3048),
        "yd" => (Length, 0.9144),
        "mi" | "mile" | "miles" => (Length, 1609.344),
        "mg" => (Mass, 0.001),
        "g" => (Mass, 1.0),
        "kg" => (Mass, 1000.0),
        "oz" => (Mass, 28.349_523_125),
        "lb" | "lbs" => (Mass, 453.592_37),
        "px" => (Css, 1.0),
        "rem" | "em" => (Css, 16.0),
        "pt" => (Css, 4.0 / 3.0),
        "b" => (Data, 1.0),
        "kb" => (Data, 1_000.0),
        "mb" => (Data, 1_000_000.0),
        "gb" => (Data, 1_000_000_000.0),
        "tb" => (Data, 1_000_000_000_000.0),
        "kib" => (Data, 1_024.0),
        "mib" => (Data, 1_048_576.0),
        "gib" => (Data, 1_073_741_824.0),
        "tib" => (Data, 1_099_511_627_776.0),
        "ms" | "m/s" => (Speed, 1.0),
        "kmh" | "km/h" => (Speed, 1.0 / 3.6),
        "mph" => (Speed, 0.447_04),
        _ => return None,
    })
}

fn convert_temp(v: f64, from: &str, to: &str) -> Option<f64> {
    let c = match from {
        "c" | "°c" => v,
        "f" | "°f" => (v - 32.0) * 5.0 / 9.0,
        "k" => v - 273.15,
        _ => return None,
    };
    Some(match to {
        "c" | "°c" => c,
        "f" | "°f" => c * 9.0 / 5.0 + 32.0,
        "k" => c + 273.15,
        _ => return None,
    })
}

fn temp_label(u: &str) -> &'static str {
    match u {
        "c" | "°c" => "°C",
        "f" | "°f" => "°F",
        "k" => "K",
        _ => "",
    }
}

fn convert_currency(v: f64, from: &str, to: &str, rates: Option<&crate::services::currency::Rates>) -> Option<f64> {
    let r = rates?;
    let to_brl = |code: &str| match code {
        "brl" => Some(1.0),
        "usd" => (r.usd_brl > 0.0).then_some(r.usd_brl),
        "eur" => (r.eur_brl > 0.0).then_some(r.eur_brl),
        "gbp" => (r.gbp_brl > 0.0).then_some(r.gbp_brl),
        _ => None,
    };
    let f = to_brl(from)?;
    let t = to_brl(to)?;
    Some(v * f / t)
}

fn fmt_unit(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let rounded = if v.abs() >= 100.0 { format!("{v:.2}") } else { format!("{v:.4}") };
    let trimmed = rounded.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" { "0".into() } else { trimmed.into() }
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (u16, u8, u8) {
    let (rf, gf, bf) = (f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0);
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let l = (max + min) * 0.5;
    if d < 1e-6 {
        return (0, 0, (l * 100.0).round() as u8);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if (max - rf).abs() < 1e-6 {
        ((gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }) * 60.0
    } else if (max - gf).abs() < 1e-6 {
        ((bf - rf) / d + 2.0) * 60.0
    } else {
        ((rf - gf) / d + 4.0) * 60.0
    };
    ((h.round() as u16) % 360, (s * 100.0).round() as u8, (l * 100.0).round() as u8)
}

fn gen_uuid_v4() -> String {
    let mut b = [0u8; 16];
    let ok = unsafe {
        windows::Win32::Security::Cryptography::BCryptGenRandom(
            None,
            &mut b,
            windows::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
        .is_ok()
    };
    if !ok {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0u128, |d| d.as_nanos());
        let ticks = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } as u128;
        let mix = nanos ^ ticks.rotate_left(37) ^ 0x9E37_79B9_7F4A_7C15_D1B5_4A32_D192_ED03;
        b.copy_from_slice(&mix.to_le_bytes());
    }
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

/// The answer to `text` when it is a sum; `None` for words, a bare number
/// or a sum without an answer (1/0).
pub fn eval(text: &str) -> Option<f64> {
    if is_date(text) {
        return None;
    }
    let mut s = Sum { chars: text.chars().map(|c| if c == '−' { '-' } else { c }).collect(), at: 0, depth: 0, worked: false };
    let v = s.expr()?;
    s.skip_spaces();
    (s.at == s.chars.len() && s.worked && v.is_finite()).then_some(v)
}

/// "2024-12-12", "12/12/2024": a file is looked for, not a sum.
fn is_date(text: &str) -> bool {
    let text = text.trim();
    ['-', '/', '.'].iter().any(|sep| {
        let parts: Vec<&str> = text.split(*sep).collect();
        let [a, b, c] = parts.as_slice() else { return false };
        if !parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
            return false;
        }
        // Allow year first or last, and both day/month orders.
        let year = |p: &str| matches!(p.len(), 2 | 4);
        let day_month = |x: &str, y: &str| {
            if x.len() > 2 || y.len() > 2 {
                return false;
            }
            let x = x.parse::<u8>().unwrap_or(0);
            let y = y.parse::<u8>().unwrap_or(0);
            (1..=12).contains(&x.min(y)) && x.max(y) <= 31
        };
        (year(a) && day_month(b, c)) || (year(c) && day_month(a, b))
    })
}

/// The answer as written in the result row: no needless zeros.
pub fn shown(v: f64) -> String {
    if v != 0.0 && v.abs() < 1e-10 {
        return format!("{v:e}");
    }
    // Scaling first can add a fractional part to an exact integer.
    let text = format!("{v:.10}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

/// Reads a sum from left to right; each level binds tighter than the last.
struct Sum {
    chars: Vec<char>,
    at: usize,
    depth: u8,
    /// There was something to work out: a bare number is no sum.
    worked: bool,
}

fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

impl Sum {
    // Each nested expression uses the UI thread's stack.
    fn nested(&mut self, read: fn(&mut Self) -> Option<f64>) -> Option<f64> {
        if self.depth >= 32 {
            return None;
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn skip_spaces(&mut self) {
        while self.chars.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }

    /// The next sign, past spaces.
    fn next(&mut self) -> Option<char> {
        self.skip_spaces();
        self.peek()
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn eat(&mut self, any: &[char]) -> Option<char> {
        let c = self.next().filter(|c| any.contains(c))?;
        self.at += 1;
        Some(c)
    }

    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(op) = self.eat(&['+', '-']) {
            let r = self.term()?;
            v = finite(if op == '+' { v + r } else { v - r })?;
            self.worked = true;
        }
        Some(v)
    }

    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        while let Some(op) = self.eat(&['*', 'x', 'X', '×', '/', '÷']) {
            let r = self.unary()?;
            v = finite(if matches!(op, '/' | '÷') {
                if r == 0.0 {
                    return None;
                }
                v / r
            } else {
                v * r
            })?;
            self.worked = true;
        }
        Some(v)
    }

    /// A minus in front is taken after the power, as calculators do: -2^2 is -4.
    fn unary(&mut self) -> Option<f64> {
        if self.eat(&['-']).is_some() {
            return Some(-self.nested(Self::unary)?);
        }
        if self.eat(&['+']).is_some() {
            return self.nested(Self::unary);
        }
        self.power()
    }

    /// `^` groups to the right: 2^3^2 is 2^9, and 2^-1 is a half.
    fn power(&mut self) -> Option<f64> {
        let base = self.percent()?;
        if self.eat(&['^']).is_none() {
            return Some(base);
        }
        self.worked = true;
        finite(base.powf(self.nested(Self::unary)?))
    }

    fn percent(&mut self) -> Option<f64> {
        let v = self.atom()?;
        if self.eat(&['%']).is_some() {
            self.worked = true;
            return Some(v / 100.0);
        }
        Some(v)
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat(&['(']).is_some() {
            let v = self.nested(Self::expr)?;
            self.eat(&[')'])?;
            return Some(v);
        }
        self.skip_spaces();
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
            self.at += 1;
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.at += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.at += 1;
            }
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.at += 1;
            }
        }
        finite(self.chars[start..self.at].iter().collect::<String>().parse().ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_follow_the_usual_order() {
        assert_eq!(eval("12*7+3"), Some(87.0));
        assert_eq!(eval("(2+3)^2"), Some(25.0));
        assert_eq!(eval("2^3^2"), Some(512.0));
        assert_eq!(eval("-4+10/4"), Some(-1.5));
        assert_eq!(eval(" 1 + 2 * 3 "), Some(7.0));
    }

    #[test]
    fn x_and_the_signs_on_keys_work_too() {
        assert_eq!(eval("6x7"), Some(42.0));
        assert_eq!(eval("6×7"), Some(42.0));
        assert_eq!(eval("42÷6"), Some(7.0));
        assert_eq!(eval("1.5*2"), Some(3.0));
        assert_eq!(eval("15%"), Some(0.15));
        assert_eq!(eval("200*15%"), Some(30.0));
    }

    #[test]
    fn words_and_bare_numbers_are_not_sums() {
        for text in ["42", "-3", "2024 report", "notes", "", "x", "1/0", "(1+2", "1+", "2..5+1", "0^-1"] {
            assert_eq!(eval(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_minus_in_front_is_taken_after_the_power() {
        assert_eq!(eval("-2^2"), Some(-4.0));
        assert_eq!(eval("2^-1"), Some(0.5));
        assert_eq!(eval("(-2)^2"), Some(4.0));
    }

    #[test]
    fn spaces_inside_a_number_make_it_no_sum() {
        assert_eq!(eval("1 2+3"), None);
        assert_eq!(eval(" 12 + 3 "), Some(15.0));
    }

    #[test]
    fn dates_are_looked_for_not_worked_out() {
        for text in ["2024-12-12", "12/12/2024", "2024.12.12", "12-12-24", "31/1/2024", "1/31/2024", "2024-1-31"] {
            assert_eq!(eval(text), None, "{text:?}");
        }
        assert_eq!(eval("10/12"), Some(10.0 / 12.0));
        assert_eq!(eval("2024-12"), Some(2012.0));
    }

    #[test]
    fn chained_sums_that_cannot_be_dates_are_worked_out() {
        assert_eq!(eval("100-20-5"), Some(75.0));
        assert_eq!(eval("100/10/2"), Some(5.0));
        assert_eq!(eval("50-40-10"), Some(0.0));
        assert_eq!(eval("8/2/2"), Some(2.0));
    }

    #[test]
    fn a_large_integer_keeps_its_digits_in_the_result_row() {
        assert_eq!(shown(eval("1000000000000+1").unwrap()), "1000000000001");
    }

    #[test]
    fn answers_are_written_short() {
        assert_eq!(shown(87.0), "87");
        assert_eq!(shown(-1.5), "-1.5");
        assert_eq!(shown(1.0 / 3.0), "0.3333333333");
        assert_eq!(shown(1e20), "100000000000000000000");
        assert_eq!(shown(-0.0), "0");
    }

    #[test]
    fn a_power_cannot_turn_division_by_zero_into_an_answer() {
        for input in ["(1/0)^0", "1/(2÷0)", "1/(-0)", "(0/0)^0"] {
            assert_eq!(eval(input), None, "{input}");
        }
    }

    #[test]
    fn invalid_powers_and_overflow_do_not_disappear_in_later_steps() {
        for input in ["((-1)^0.5)^0", "1/(10^999)", "1/(10^200 * 10^200)", "1/(10^308 + 10^308)"] {
            assert_eq!(eval(input), None, "{input}");
        }
        assert_eq!(eval(&format!("1/{}", "9".repeat(400))), None);
    }

    #[test]
    fn deeply_nested_input_stops_but_long_flat_sums_still_work() {
        assert_eq!(eval(&format!("{}1+1{}", "(".repeat(500), ")".repeat(500))), None);
        assert_eq!(eval(&"1^".repeat(500)), None);
        assert_eq!(eval(&format!("{}1", "-".repeat(500))), None);
        assert_eq!(eval(&format!("{}1", "1+".repeat(500))), Some(501.0));
    }

    #[test]
    fn exponents_are_part_of_the_number_and_still_need_a_sum() {
        assert_eq!(eval("2.5e-3 * 1000"), Some(2.5));
        assert_eq!(eval("1E+3/4"), Some(250.0));
        for s in ["2e3", "3e + 2", "2e- + 1", "1e999+2", "2e3e4+1"] {
            assert_eq!(eval(s), None, "{s}");
        }
    }

    #[test]
    fn tiny_results_can_be_copied_back_into_a_sum() {
        assert_eq!(shown(1e-12), "1e-12");
        assert_eq!(shown(-1e-12), "-1e-12");
        assert_eq!(eval(&format!("{}*1e12", shown(1e-12))), Some(1.0));
        assert_eq!(shown(1e-10), "0.0000000001");
    }

    #[test]
    fn a_typeset_minus_works_as_a_sign_or_an_operator() {
        assert_eq!(eval("−2×3−4"), Some(-10.0));
        assert_eq!(eval("2^−3"), Some(0.125));
        assert_eq!(eval("1e−3*1000"), Some(1.0));
        assert_eq!(eval("a–b"), None);
    }

    #[test]
    fn positive_signs_work_in_sums_but_do_not_turn_phone_numbers_into_sums() {
        assert_eq!(eval("(+4)×(-3)"), Some(-12.0));
        assert_eq!(eval("2^+3"), Some(8.0));
        assert_eq!(eval("+12345"), None);
        assert_eq!(eval("2+"), None);
    }

    #[test]
    fn parentheses_disambiguate_calendar_dates_and_chained_division() {
        assert_eq!(eval("12/03/24"), None);
        assert_eq!(eval("(12/03)/24"), Some(4.0 / 24.0));
        assert_eq!(eval("-(50%)^2"), Some(-0.25));
        assert_eq!(eval("(-50%)^2"), Some(0.25));
        assert_eq!(eval("2^-2^2"), Some(0.0625));
    }

    #[test]
    fn smart_converter_handles_units_colors_bases_currency_and_uuid() {
        assert_eq!(convert("16px to rem", None).unwrap().display, "1 rem");
        assert_eq!(convert("2rem -> px", None).unwrap().copy_value, "32");
        assert_eq!(convert("10km to mi", None).unwrap().copy_value, "6.2137");
        assert_eq!(convert("25c to f", None).unwrap().display, "77 °F");
        assert_eq!(convert("100kg to lb", None).unwrap().copy_value, "220.46");
        assert_eq!(convert("1gib to mib", None).unwrap().copy_value, "1024");
        assert_eq!(convert("100km/h to mph", None).unwrap().copy_value, "62.1371");
        assert_eq!(convert("#D9B9AE to rgb", None).unwrap().display, "rgb(217, 185, 174)");
        assert!(convert("#D9B9AE to hsl", None).unwrap().display.starts_with("hsl("));
        assert_eq!(convert("rgb(217, 185, 174) to hex", None).unwrap().display, "#D9B9AE");
        assert_eq!(convert("0xFF to dec", None).unwrap().display, "255");
        assert_eq!(convert("255 to hex", None).unwrap().display, "0xFF");
        assert_eq!(convert("10 to bin", None).unwrap().display, "0b1010");
        assert_eq!(convert("0b1010 to dec", None).unwrap().display, "10");

        let rates = crate::services::currency::Rates {
            usd_brl: 5.80,
            eur_brl: 6.30,
            gbp_brl: 7.40,
            usd_eur: 0.92,
            updated: "12:00".into(),
        };
        let c = convert("100usd to brl", Some(&rates)).unwrap();
        assert_eq!(c.copy_value, "580.00");
        assert_eq!(c.detail, "USD/BRL · 12:00");
        assert!(convert("100usd to brl", None).is_none());

        let u = convert("uuid", None).unwrap().copy_value;
        assert_eq!(u.len(), 36);
        assert_eq!(u.as_bytes()[14], b'4');
        assert!(matches!(u.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }
}

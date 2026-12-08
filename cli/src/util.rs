/// RFC 4180-style CSV rows. Vendor output uses quoted fields with embedded
/// commas and `""` escapes, so a plain `split(',')` is not enough.
pub fn parse_csv(input: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut touched = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        match ch {
            '"' => {
                in_quotes = true;
                touched = true;
            }
            ',' => {
                row.push(std::mem::take(&mut field));
                touched = true;
            }
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                touched = false;
            }
            '\r' => {}
            _ => {
                field.push(ch);
                touched = true;
            }
        }
    }
    if touched || !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// Equivalent of Python's `re.findall(r"-?\d+(?:\.\d+)?", text)`.
pub fn find_numbers(text: &str) -> Vec<f64> {
    let bytes = text.as_bytes();
    let mut values = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        if bytes[index] == b'-' {
            index += 1;
            if index >= bytes.len() || !bytes[index].is_ascii_digit() {
                continue;
            }
        } else if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index + 1 < bytes.len() && bytes[index] == b'.' && bytes[index + 1].is_ascii_digit() {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
        }
        if let Ok(value) = text[start..index].parse::<f64>() {
            values.push(value);
        }
    }
    values
}

/// Best-effort numeric conversion for vendor text such as `42.5C` or `N/A`.
pub fn to_float(value: &str) -> Option<f64> {
    let text = value.trim();
    if text.is_empty() {
        return None;
    }
    let upper = text.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "N/A" | "NA" | "[N/A]" | "UNKNOWN" | "-" | "--"
    ) {
        return None;
    }
    find_numbers(text).first().copied()
}

pub fn parse_int(value: &str) -> Option<i64> {
    to_float(value).map(|number| number as i64)
}

pub fn round_metric(value: Option<f64>, digits: u32) -> Option<f64> {
    value.map(|number| {
        let factor = 10f64.powi(digits as i32);
        (number * factor).round() / factor
    })
}

pub fn ratio_percent(used: Option<f64>, total: Option<f64>) -> Option<f64> {
    match (used, total) {
        (Some(used), Some(total)) if total > 0.0 => {
            Some(((used / total * 100.0) * 10.0).round() / 10.0)
        }
        _ => None,
    }
}

/// POSIX shell quoting matching Python's `shlex.quote`.
pub fn sh_quote(value: &str) -> String {
    let safe = |ch: char| ch.is_ascii_alphanumeric() || "_@%+=:,./-".contains(ch);
    if !value.is_empty() && value.chars().all(safe) {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

/// Format with fixed decimals and comma thousands separators (`f"{n:,.3f}"`).
pub fn grouped(value: f64, decimals: usize) -> String {
    let text = format!("{:.*}", decimals, value);
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let (integer, fraction) = match rest.find('.') {
        Some(position) => (&rest[..position], &rest[position..]),
        None => (rest, ""),
    };
    let mut out = String::with_capacity(text.len() + integer.len() / 3);
    out.push_str(sign);
    for (index, ch) in integer.chars().enumerate() {
        if index > 0 && (integer.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.push_str(fraction);
    out
}

pub fn grouped_integer(value: i64) -> String {
    let text = value.to_string();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let mut out = String::with_capacity(text.len() + digits.len() / 3);
    out.push_str(sign);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn trim_zeros(text: String) -> String {
    let mut out = text;
    while out.ends_with('0') {
        out.pop();
    }
    if out.ends_with('.') {
        out.pop();
    }
    out
}

pub fn format_value(raw: &str, unit: &str) -> String {
    let text = raw.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("N/A") || text.eq_ignore_ascii_case("NA") {
        return "—".to_string();
    }
    let number = match text.parse::<f64>() {
        Ok(number) => number,
        Err(_) => return text.to_string(),
    };
    match unit {
        "%" => format!("{number:.1}"),
        "ms" | "µs" | "ns" | "s" => grouped(number, 3),
        "B" | "KiB" | "MiB" | "GiB" => grouped(number, 0),
        _ => trim_zeros(grouped(number, 3)),
    }
}

/// Remove every `(...)` group, like Python's `re.sub(r"\([^)]*\)", "", s)`.
pub fn strip_parens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

pub fn truncate_chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

pub fn truncate_tail(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_string();
    }
    text.chars().skip(count - limit).collect()
}

fn find_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len())
        .find(|&index| hay[index..index + needle.len()].eq_ignore_ascii_case(needle))
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Extract a version from tool banner text (`\bversion\b[:\s]+(\S+)`).
pub fn extract_version(text: &str) -> Option<String> {
    for line in text.lines() {
        let mut from = 0;
        while let Some(offset) = find_ignore_case(&line[from..], "version") {
            let index = from + offset;
            let after = index + "version".len();
            let before_ok = index == 0 || !is_word_byte(line.as_bytes()[index - 1]);
            let after_ok = after >= line.len() || !is_word_byte(line.as_bytes()[after]);
            if before_ok && after_ok {
                let rest =
                    line[after..].trim_start_matches(|ch: char| ch == ':' || ch.is_whitespace());
                if let Some(token) = rest.split_whitespace().next() {
                    return Some(truncate_chars(token, 120));
                }
            }
            from = after;
            if from >= line.len() {
                break;
            }
        }
    }
    text.lines()
        .next()
        .map(|line| truncate_chars(line.trim(), 120))
}

pub fn expand_tilde(path: &str) -> String {
    if path == "~" {
        return std::env::var("HOME").unwrap_or_else(|_| "~".to_string());
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    path.to_string()
}

/// Ascend bus id: `dddd:dd:dd.d`, last digit 0-7.
pub fn is_bus_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 12 {
        return false;
    }
    let hex = |b: u8| b.is_ascii_hexdigit();
    hex(bytes[0])
        && hex(bytes[1])
        && hex(bytes[2])
        && hex(bytes[3])
        && bytes[4] == b':'
        && hex(bytes[5])
        && hex(bytes[6])
        && bytes[7] == b':'
        && hex(bytes[8])
        && hex(bytes[9])
        && bytes[10] == b'.'
        && (b'0'..=b'7').contains(&bytes[11])
}

pub fn first_integer(text: &str) -> i64 {
    find_numbers(text)
        .first()
        .map(|value| *value as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_handles_quotes_and_empty_fields() {
        let rows = parse_csv("\"a,b\",\"c\"\"d\"\n\n1,2\n");
        assert_eq!(rows[0], vec!["a,b", "c\"d"]);
        assert_eq!(rows[1], vec![""]);
        assert_eq!(rows[2], vec!["1", "2"]);
    }

    #[test]
    fn number_scan_matches_python_regex() {
        assert_eq!(find_numbers("91.5 35 0 / 0"), vec![91.5, 35.0, 0.0, 0.0]);
        assert_eq!(find_numbers("-3 N/A 7"), vec![-3.0, 7.0]);
        assert_eq!(find_numbers("abc"), Vec::<f64>::new());
    }

    #[test]
    fn quotes_like_shlex() {
        assert_eq!(sh_quote("ncu"), "ncu");
        assert_eq!(sh_quote("regex:.*gemm.*"), "'regex:.*gemm.*'");
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn grouping_matches_python_format() {
        assert_eq!(grouped(1.420832, 3), "1.421");
        assert_eq!(grouped(1420.832, 3), "1,420.832");
        assert_eq!(format_value("22.600872", "%"), "22.6");
        assert_eq!(format_value("1.420832", "ms"), "1.421");
        assert_eq!(format_value("1234", "B"), "1,234");
        assert_eq!(format_value("1.000", ""), "1");
    }

    #[test]
    fn bus_id_shape() {
        assert!(is_bus_id("0000:83:00.0"));
        assert!(!is_bus_id("0000:83:00.8"));
        assert!(!is_bus_id("0000:83:00.0 "));
    }
}

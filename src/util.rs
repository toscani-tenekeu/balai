//! Small helpers shared by every part of Balai.

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since 1970, like JavaScript's Date.now(); the interface reads every time this way.
pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).expect("the system random source is unavailable");
    buf
}

/// URL-safe base64 without padding, as Node's `toString('base64url')`.
pub fn base64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_hex(value: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(value))
}

/// A random version 4 UUID, the id of a task.
pub fn uuid() -> String {
    let mut b = random_bytes(16);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Sizes as people read them: 512 B, 3.4 MB, 1.2 GB.
pub fn format_bytes(value: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = value;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{} {}", size, UNITS[0]) } else { format!("{:.1} {}", size, UNITS[unit]) }
}

/// Gigabytes with one decimal, as the health checks show them.
pub fn gib(bytes: f64) -> String {
    format!("{:.1} GB", bytes / 1024f64.powi(3))
}

/// Comparison of two strings the way JavaScript's localeCompare with numeric collation
/// orders version-like names: digit runs compare by value.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    loop {
        match (x.first(), y.first()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let n = x.iter().take_while(|c| c.is_ascii_digit()).count();
                let m = y.iter().take_while(|c| c.is_ascii_digit()).count();
                let (p, q) = (&x[..n], &y[..m]);
                let pa = std::str::from_utf8(p).unwrap().trim_start_matches('0');
                let qa = std::str::from_utf8(q).unwrap().trim_start_matches('0');
                let o = pa.len().cmp(&qa.len()).then_with(|| pa.cmp(qa));
                if o != Ordering::Equal {
                    return o;
                }
                x = &x[n..];
                y = &y[m..];
            }
            (Some(c), Some(d)) => {
                let o = c.to_ascii_lowercase().cmp(&d.to_ascii_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x = &x[1..];
                y = &y[1..];
            }
        }
    }
}

/// Case-insensitive comparison, close enough to localeCompare for package and file names.
pub fn name_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
}

/// Decodes %XX escapes (decodeURIComponent), leaving invalid sequences as they are.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                out.push(v);
                i += 3;
                continue;
            }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes() {
        assert_eq!(format_bytes(512.0), "512 B");
        assert_eq!(format_bytes(1536.0), "1.5 KB");
        assert_eq!(format_bytes(3.0 * 1024.0 * 1024.0 * 1024.0), "3.0 GB");
    }

    #[test]
    fn natural() {
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("6.1.0-10", "6.1.0-9"), Greater);
        assert_eq!(natural_cmp("5.15", "6.1"), Less);
    }

    #[test]
    fn ids() {
        let id = uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert_eq!(percent_decode("a%2Bb_1%3a2.deb"), "a+b_1:2.deb");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }
}

/// A regular expression compiled once, the first time it is used.
#[macro_export]
macro_rules! re {
    ($s:expr) => {{
        static R: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($s).unwrap());
        &*R
    }};
}

/// The value of `key` in a block of "Key: value" lines (apt-cache show, pacman -Si), or "".
pub fn field<'a>(block: &'a str, key: &str) -> &'a str {
    for line in block.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            let rest = rest.trim_start_matches([' ', '\t']);
            if let Some(value) = rest.strip_prefix(':') {
                return value.trim();
            }
        }
    }
    ""
}

/// Blocks of text separated by blank lines.
pub fn blocks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if line.trim().is_empty() {
            if offset > start {
                out.push(&text[start..offset]);
            }
            start = offset + line.len();
        }
        offset += line.len();
    }
    if offset > start {
        out.push(&text[start..offset]);
    }
    out
}

/// The kernel's own description of this machine.
pub struct Uname {
    pub nodename: String,
    pub release: String,
    pub machine: String,
}

pub fn uname() -> Uname {
    // SAFETY: utsname is plain data; uname fills it with NUL-terminated strings.
    unsafe {
        let mut u: libc::utsname = std::mem::zeroed();
        libc::uname(&mut u);
        let s = |f: &[libc::c_char]| std::ffi::CStr::from_ptr(f.as_ptr()).to_string_lossy().into_owned();
        Uname { nodename: s(&u.nodename), release: s(&u.release), machine: s(&u.machine) }
    }
}

/// encodeURIComponent: everything but letters, digits and -_.!~*'() is %-escaped.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Days since 1970-01-01 of a calendar date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Milliseconds since 1970 of an RFC 3339 time such as Docker prints ("2026-01-02T03:04:05.123Z").
pub fn parse_rfc3339(text: &str) -> Option<i64> {
    let c = crate::re!(r"^(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2}):(\d{2})(?:\.(\d+))?(Z|[+-]\d{2}:?\d{2})?$").captures(text.trim())?;
    let n = |i: usize| c[i].parse::<i64>().unwrap_or(0);
    let days = days_from_civil(n(1), n(2), n(3));
    let mut ms = ((days * 24 + n(4)) * 60 + n(5)) * 60_000 + n(6) * 1000;
    if let Some(frac) = c.get(7) {
        let digits: String = frac.as_str().chars().chain("000".chars()).take(3).collect();
        ms += digits.parse::<i64>().unwrap_or(0);
    }
    if let Some(zone) = c.get(8).map(|z| z.as_str()).filter(|z| *z != "Z") {
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        let digits: String = zone[1..].chars().filter(|c| c.is_ascii_digit()).collect();
        let offset = digits[..2].parse::<i64>().unwrap_or(0) * 60 + digits[2..].parse::<i64>().unwrap_or(0);
        ms -= sign * offset * 60_000;
    }
    Some(ms)
}

/// decodeURIComponent: None where JavaScript would throw (a broken escape or invalid UTF-8).
pub fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// decodeURIComponent, keeping the text as it is when it cannot be decoded.
pub fn safe_decode(s: &str) -> String {
    decode_uri_component(s).unwrap_or_else(|| s.to_string())
}

/// encodeURI: like encodeURIComponent but keeps the characters that build an address.
pub fn encode_uri(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'();/?:@&=+$,#".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod more_tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:01Z"), Some(1000));
        assert_eq!(parse_rfc3339("2024-02-29T12:00:00.5+01:00"), Some(1_709_204_400_500));
        assert!(parse_rfc3339("0001-01-01T00:00:00Z").unwrap() < 0);
        assert_eq!(parse_rfc3339("nope"), None);
        assert_eq!(encode_uri_component("a b/é"), "a%20b%2F%C3%A9");
        assert_eq!(encode_uri("a b/é#"), "a%20b/%C3%A9#");
        assert_eq!(safe_decode("a%20b%zz"), "a%20b%zz");
        assert_eq!(safe_decode("a%20b"), "a b");
    }
}

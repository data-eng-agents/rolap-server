//! Header-safe transport for the generated SQL.
//!
//! The SQL is returned on the Execute response so the desktop app can show the
//! statement behind a result. It travels in an HTTP **header**, not the SOAP
//! body, for one reason: Excel and Power BI parse the body against the XMLA
//! schema, and a foreign element inside `<root>` would put the compatibility
//! promise at risk for no benefit. Unknown *response headers* are ignored by
//! every XMLA client, so this is invisible to them.
//!
//! A header cannot carry raw SQL: generated statements are multi-line, and a
//! newline is illegal in a header value. So the text is escaped rather than
//! base64'd - no new dependency (the workspace builds `--offline`), and the
//! result stays legible in a packet capture, which matters when you are trying to
//! correlate a query with `system.query_log`.
//!
//! Escapes: `\` -> `\\`, LF -> `\n`, CR -> `\r`, and any byte outside printable
//! ASCII as `%XX`. The desktop crate mirrors [`decode`] because it does not
//! depend on this crate; `VECTOR` is the shared test vector that keeps the two
//! implementations from drifting.

/// Bytes above this are escaped rather than passed through: header values are
/// ISO-8859-1, and a UTF-8 identifier would otherwise be reinterpreted.
const MAX_RAW: u8 = 0x7e;
const MIN_RAW: u8 = 0x20;

/// The single vector both sides test against. Keep in step with the decoder in
/// `crates/rolap-desktop/src/xmla.rs`.
pub const VECTOR: &[(&str, &str)] = &[
    ("", ""),
    ("SELECT 1", "SELECT 1"),
    // Newlines: the reason this module exists.
    ("SELECT a\nFROM t", "SELECT a\\nFROM t"),
    ("a\r\nb", "a\\r\\nb"),
    // A literal backslash must not be confused with an escape it introduces.
    ("C:\\tmp\\x", "C:\\\\tmp\\\\x"),
    ("back\\nslash-literal", "back\\\\nslash-literal"),
    // Non-ASCII and control bytes. Lower-case hex, which is what `to_digit(16)`
    // produces; `decode` accepts either case.
    ("caf\u{e9}", "caf%c3%a9"),
    ("tab\there", "tab%09here"),
];

/// Escape `sql` into a header-safe value.
pub fn encode(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len() + 16);
    for b in sql.as_bytes() {
        match *b {
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            MIN_RAW..=MAX_RAW => out.push(*b as char),
            other => {
                out.push('%');
                out.push(hex_digit(other >> 4));
                out.push(hex_digit(other & 0x0f));
            }
        }
    }
    out
}

/// Reverse [`encode`]. Invalid escapes are passed through literally rather than
/// rejected: a mangled SQL string is still better to show than to withhold, and
/// this path cannot produce a security-relevant value.
pub fn decode(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => {
                match bytes[i + 1] {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b'\\' => out.push(b'\\'),
                    other => {
                        out.push(b'\\');
                        out.push(other);
                    }
                }
                i += 2;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                match (hi, lo) {
                    (Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 3;
                    }
                    _ => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_digit(nibble: u8) -> char {
    char::from_digit(nibble as u32, 16).unwrap_or('0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_the_shared_vector() {
        for (raw, encoded) in VECTOR {
            assert_eq!(&encode(raw), encoded, "encode({raw:?})");
            assert_eq!(&decode(encoded), raw, "decode({encoded:?})");
        }
    }

    #[test]
    fn encoded_value_is_always_a_legal_header_value() {
        for (raw, _) in VECTOR {
            let encoded = encode(raw);
            assert!(
                !encoded.contains(['\n', '\r']),
                "newline survived into a header value: {encoded:?}"
            );
            assert!(encoded.is_ascii(), "non-ascii survived: {encoded:?}");
            assert!(
                encoded.bytes().all(|b| (MIN_RAW..=MAX_RAW).contains(&b)),
                "illegal byte in header value: {encoded:?}"
            );
        }
    }

    #[test]
    fn malformed_escapes_pass_through_instead_of_panicking() {
        // Truncated or non-hex sequences must not lose data or panic; the SQL is
        // diagnostic output, not a value anything executes.
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz"), "%zz");
        assert_eq!(decode("trailing\\"), "trailing\\");
        assert_eq!(decode("%4"), "%4");
    }
}

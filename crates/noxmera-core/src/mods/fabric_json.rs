//! Fabric's JsonReader accepts literal line breaks/tabs in quoted descriptions.
//! Normalize only that syntax, never the JAR itself or service/account JSON.
use serde_json::Value;

pub(crate) fn parse(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() as u64 > super::TEXT_LIMIT {
        return Err("Metadatos demasiado grandes".into());
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(value) = serde_json::from_slice(bytes) {
        return Ok(value);
    }
    let mut normalized = Vec::with_capacity(bytes.len());
    let mut quoted = false;
    let mut escaped = false;
    for &byte in bytes {
        if escaped {
            normalized.push(byte);
            escaped = false;
        } else if quoted && byte == b'\\' {
            normalized.push(byte);
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
            normalized.push(byte);
        } else if quoted && matches!(byte, b'\n' | b'\r' | b'\t') {
            normalized.extend([
                b'\\',
                match byte {
                    b'\n' => b'n',
                    b'\r' => b'r',
                    _ => b't',
                },
            ]);
        } else {
            normalized.push(byte);
        }
    }
    serde_json::from_slice(&normalized).map_err(|_| "Metadatos JSON inválidos".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiline_descriptions_keep_escapes_utf8_and_ids_without_accepting_broken_json() {
        let bytes=b"\xef\xbb\xbf{\"id\":\"example\",\"description\":\"first\nsecond\r\n\tthird \\\"quoted\\\" \\n\",\"name\":\"Pok\xc3\xa9mon\"}";
        let value = parse(bytes).unwrap();
        assert_eq!(
            value["description"],
            "first\nsecond\r\n\tthird \"quoted\" \n"
        );
        assert_eq!(value["id"], "example");
        assert_eq!(value["name"], "Pokémon");
        for invalid in [
            b"{\"id\":broken}".as_slice(),
            b"{\"id\":\"unterminated\n}",
            b"{\"id\":\"a\",}",
            b"{\"id\":\"a\"} {}",
            b"{\"id\":\"a\x00b\"}",
        ] {
            assert!(parse(invalid).is_err());
        }
        assert!(parse(&vec![b' '; super::super::TEXT_LIMIT as usize + 1]).is_err());
    }
}

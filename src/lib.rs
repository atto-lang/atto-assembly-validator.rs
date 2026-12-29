#![forbid(unsafe_code)]
pub fn validate(bytes: &[u8]) -> Result<(), &'static str> {
    if bytes.len() > 65536 || !bytes.starts_with(b"ATAB") || !matches!(bytes.get(4), Some(0 | 1)) { return Err("header or size"); }
    let mut i = 5;
    let mut depth = 0usize;
    while i < bytes.len() {
        let op = bytes[i]; i += 1;
        match op {
            1 => { if bytes.len() - i < 4 { return Err("truncated"); } i += 4; depth += 1; if depth > 256 { return Err("depth"); } }
            2..=7 if op == 2 || bytes[4] == 1 => { if depth < 2 { return Err("underflow"); } depth -= 1; }
            255 => return if depth == 1 && i == bytes.len() { Ok(()) } else { Err("return") },
            _ => return Err("opcode"),
        }
    }
    Err("missing return")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn valid() { assert!(validate(b"ATAB\0\x01\x2a\0\0\0\xff").is_ok()); }
    #[test] fn invalid() { for b in [b"ATAB\0\x02\xff".as_slice(), b"ATAB\0\x01", b"ATAB\0\xff", b"ATAB\0\x01\0\0\0\0\xff\0"] { assert!(validate(b).is_err()); } }
}

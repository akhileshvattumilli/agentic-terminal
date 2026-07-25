//! Shaping pipeline (P0 stub: identity).
//!
//! The real pipeline arrives in Phase 1 (task 1.4, stages a–e). Until then `shape`
//! must be a byte-identical passthrough so the P0 spike measures interception
//! fidelity, not shaping.

pub struct ShapedResult {
    pub output: Vec<u8>,
    pub truncated: bool,
}

pub fn shape(raw: &[u8]) -> ShapedResult {
    ShapedResult {
        output: raw.to_vec(),
        truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_stub_is_byte_identical() {
        let raw = b"line1\r\nline2 \x1b[31mred\x1b[0m\n";
        let shaped = shape(raw);
        assert_eq!(shaped.output, raw);
        assert!(!shaped.truncated);
    }
}

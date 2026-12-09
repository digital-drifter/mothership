//! Checks for client-supplied names, labels and sizes.

use std::collections::BTreeMap;

const MAX_NAME: usize = 128;
const MAX_LABELS: usize = 64;
const MAX_LABEL_KEY: usize = 128;
const MAX_LABEL_VALUE: usize = 4096;
const MAX_DIMENSION: u16 = 1000;

/// A session or instance name: `^[A-Za-z0-9._-]{1,128}$`.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_NAME {
        return Err(format!("name must be 1 to {MAX_NAME} characters"));
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("name may only contain letters, digits, '.', '_' and '-'".into());
    }
    Ok(())
}

/// At most 64 labels, keys up to 128 bytes, values up to 4 KiB. An empty value is allowed (it removes the key).
pub fn validate_labels(labels: &BTreeMap<String, String>) -> Result<(), String> {
    if labels.len() > MAX_LABELS {
        return Err(format!("at most {MAX_LABELS} labels"));
    }
    for (k, v) in labels {
        if k.len() > MAX_LABEL_KEY {
            return Err(format!("label key longer than {MAX_LABEL_KEY} bytes"));
        }
        if v.len() > MAX_LABEL_VALUE {
            return Err(format!("label value longer than {MAX_LABEL_VALUE} bytes"));
        }
    }
    Ok(())
}

/// Columns and rows must each be in `1..=1000`.
pub fn validate_size(cols: u16, rows: u16) -> Result<(), String> {
    if !(1..=MAX_DIMENSION).contains(&cols) || !(1..=MAX_DIMENSION).contains(&rows) {
        return Err(format!(
            "cols and rows must each be between 1 and {MAX_DIMENSION}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(validate_name("ok-name_1.2").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name(&"a".repeat(128)).is_ok());
        assert!(validate_name(&"a".repeat(129)).is_err());
        assert!(validate_name("a b").is_err());
        assert!(validate_name("é").is_err());
    }

    #[test]
    fn labels() {
        let mut l = BTreeMap::new();
        assert!(validate_labels(&l).is_ok());
        l.insert("k".to_string(), String::new());
        assert!(validate_labels(&l).is_ok());

        let many: BTreeMap<String, String> =
            (0..65).map(|i| (format!("k{i}"), "v".into())).collect();
        assert!(validate_labels(&many).is_err());
        let ok: BTreeMap<String, String> = (0..64).map(|i| (format!("k{i}"), "v".into())).collect();
        assert!(validate_labels(&ok).is_ok());

        let long_key = BTreeMap::from([("k".repeat(129), "v".to_string())]);
        assert!(validate_labels(&long_key).is_err());
        let max_key = BTreeMap::from([("k".repeat(128), "v".to_string())]);
        assert!(validate_labels(&max_key).is_ok());

        let long_val = BTreeMap::from([("k".to_string(), "v".repeat(4097))]);
        assert!(validate_labels(&long_val).is_err());
        let max_val = BTreeMap::from([("k".to_string(), "v".repeat(4096))]);
        assert!(validate_labels(&max_val).is_ok());
    }

    #[test]
    fn sizes() {
        assert!(validate_size(0, 24).is_err());
        assert!(validate_size(80, 0).is_err());
        assert!(validate_size(1001, 24).is_err());
        assert!(validate_size(80, 1001).is_err());
        assert!(validate_size(1, 1).is_ok());
        assert!(validate_size(1000, 1000).is_ok());
    }
}

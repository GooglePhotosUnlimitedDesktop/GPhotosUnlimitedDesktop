//! Encodes requests written as JSON objects keyed by field number.
//!
//! The sync call needs a field mask with hundreds of empty submessages. A
//! JSON literal keeps it readable and comparable with the reference.

use serde_json::Value;

fn varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn delimited(out: &mut Vec<u8>, field: u64, bytes: &[u8]) {
    varint(out, field << 3 | 2);
    varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn field(out: &mut Vec<u8>, number: u64, value: &Value, substitute: &dyn Fn(&str) -> Option<String>) {
    match value {
        Value::Object(_) => delimited(out, number, &encode_with(value, substitute)),
        Value::Array(items) => items.iter().for_each(|item| field(out, number, item, substitute)),
        Value::String(text) => match substitute(text) {
            Some(replacement) => delimited(out, number, replacement.as_bytes()),
            None => delimited(out, number, text.as_bytes()),
        },
        Value::Number(n) => {
            varint(out, number << 3);
            varint(out, n.as_u64().expect("masks only hold unsigned integers"));
        }
        Value::Null | Value::Bool(_) => unreachable!("masks hold neither null nor booleans"),
    }
}

fn encode_with(value: &Value, substitute: &dyn Fn(&str) -> Option<String>) -> Vec<u8> {
    let mut entries: Vec<(u64, &Value)> =
        value.as_object().expect("a mask is an object").iter().map(|(k, v)| (k.parse().expect("field number"), v)).collect();
    entries.sort_by_key(|(number, _)| *number);
    let mut out = Vec::new();
    for (number, value) in entries {
        field(&mut out, number, value, substitute);
    }
    out
}

pub fn encode(value: &Value) -> Vec<u8> {
    encode_with(value, &|_| None)
}

/// Encodes a mask replacing the `\0sync_token` and `\0resume_token` markers.
pub(crate) fn encode_library(value: &Value, sync_token: &str, resume_token: &str) -> Vec<u8> {
    encode_with(value, &|text| match text {
        "\0sync_token" => Some(sync_token.to_owned()),
        "\0resume_token" => Some(resume_token.to_owned()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn encodes_in_field_order() {
        assert_eq!(encode(&json!({"10": 1, "2": {}, "1": [1, 300], "3": "a"})), [8, 1, 8, 0xac, 2, 0x12, 0, 0x1a, 1, b'a', 0x50, 1]);
    }
}

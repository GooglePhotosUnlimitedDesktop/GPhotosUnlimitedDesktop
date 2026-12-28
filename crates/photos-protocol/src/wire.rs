//! Strict reader for protobuf messages whose schema is only partly known.
//!
//! Known fields are read with an expected type and a mismatch is an error, so
//! a protocol change shows up instead of turning into default values.

use crate::{ProtocolError, Result};

const MAX_FIELDS: usize = 4_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
}

/// A message split into its fields, borrowing from the response buffer.
#[derive(Clone, Debug, Default)]
pub struct Message<'a> {
    fields: Vec<(u32, Value<'a>)>,
}

fn varint(buf: &mut &[u8]) -> Result<u64> {
    let mut value = 0u64;
    for index in 0..10 {
        let (&byte, rest) = buf.split_first().ok_or(ProtocolError::Malformed("truncated varint"))?;
        *buf = rest;
        if index == 9 && byte > 1 {
            break;
        }
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(ProtocolError::Malformed("varint overflow"))
}

fn take<'a>(buf: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    let (head, tail) = buf.split_at_checked(len).ok_or(ProtocolError::Malformed("truncated field"))?;
    *buf = tail;
    Ok(head)
}

impl<'a> Message<'a> {
    pub fn parse(mut buf: &'a [u8]) -> Result<Self> {
        let mut fields = Vec::new();
        while !buf.is_empty() {
            let key = varint(&mut buf)?;
            let number = u32::try_from(key >> 3).map_err(|_| ProtocolError::Malformed("field number"))?;
            if number == 0 || fields.len() >= MAX_FIELDS {
                return Err(ProtocolError::Malformed("field number"));
            }
            let value = match key & 7 {
                0 => Value::Varint(varint(&mut buf)?),
                1 => Value::Fixed64(u64::from_le_bytes(take(&mut buf, 8)?.try_into().expect("eight bytes"))),
                2 => {
                    let len = usize::try_from(varint(&mut buf)?).map_err(|_| ProtocolError::Malformed("length"))?;
                    Value::Bytes(take(&mut buf, len)?)
                }
                5 => Value::Fixed32(u32::from_le_bytes(take(&mut buf, 4)?.try_into().expect("four bytes"))),
                _ => return Err(ProtocolError::Malformed("wire type")),
            };
            fields.push((number, value));
        }
        Ok(Self { fields })
    }

    pub fn has(&self, field: u32) -> bool {
        self.fields.iter().any(|(number, _)| *number == field)
    }

    /// Last occurrence, as protobuf prescribes for singular fields.
    fn last(&self, field: u32) -> Option<Value<'a>> {
        self.fields.iter().rev().find(|(number, _)| *number == field).map(|(_, value)| *value)
    }

    pub fn int(&self, field: u32) -> Result<Option<u64>> {
        match self.last(field) {
            None => Ok(None),
            Some(Value::Varint(value) | Value::Fixed64(value)) => Ok(Some(value)),
            Some(Value::Fixed32(value)) => Ok(Some(u64::from(value))),
            Some(Value::Bytes(_)) => Err(ProtocolError::UnexpectedType { field }),
        }
    }

    pub fn bytes(&self, field: u32) -> Result<Option<&'a [u8]>> {
        match self.last(field) {
            None => Ok(None),
            Some(Value::Bytes(bytes)) => Ok(Some(bytes)),
            Some(_) => Err(ProtocolError::UnexpectedType { field }),
        }
    }

    pub fn str(&self, field: u32) -> Result<Option<&'a str>> {
        self.bytes(field)?.map(|bytes| std::str::from_utf8(bytes).map_err(|_| ProtocolError::UnexpectedType { field })).transpose()
    }

    /// Bytes of every occurrence of a repeated length-delimited field.
    pub fn repeated(&self, field: u32) -> impl Iterator<Item = Result<&'a [u8]>> + '_ {
        self.fields.iter().filter(move |(number, _)| *number == field).map(move |(_, value)| match value {
            Value::Bytes(bytes) => Ok(*bytes),
            _ => Err(ProtocolError::UnexpectedType { field }),
        })
    }

    pub fn message(&self, field: u32) -> Result<Option<Message<'a>>> {
        self.bytes(field)?.map(Message::parse).transpose()
    }

    /// Follows nested messages; `None` as soon as one is absent.
    pub fn at(&self, path: &[u32]) -> Result<Option<Message<'a>>> {
        let mut current = self.clone();
        for field in path {
            match current.message(*field)? {
                Some(next) => current = next,
                None => return Ok(None),
            }
        }
        Ok(Some(current))
    }

    pub fn fields(&self) -> &[(u32, Value<'a>)] {
        &self.fields
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_scalars_and_nested_messages() {
        // 1: 150, 2: { 1: "ok" }, 5: fixed32 1
        let bytes = [0x08, 0x96, 0x01, 0x12, 0x04, 0x0a, 0x02, b'o', b'k', 0x2d, 1, 0, 0, 0];
        let message = Message::parse(&bytes).unwrap();
        assert_eq!(message.int(1), Ok(Some(150)));
        assert_eq!(message.at(&[2]).unwrap().unwrap().str(1), Ok(Some("ok")));
        assert_eq!(message.int(5), Ok(Some(1)));
        assert_eq!(message.int(9), Ok(None));
        assert_eq!(message.str(1), Err(ProtocolError::UnexpectedType { field: 1 }));
    }

    #[test]
    fn hostile_input_never_panics() {
        let mut seed = 0x1234_5678u32;
        for len in 0..600usize {
            let bytes: Vec<u8> = (0..len % 97)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                })
                .collect();
            let _ = Message::parse(&bytes);
        }
        assert!(Message::parse(&[0x12, 0xff, 0xff, 0xff, 0xff, 0x0f]).is_err());
        assert!(Message::parse(&[0xff; 11]).is_err());
    }
}

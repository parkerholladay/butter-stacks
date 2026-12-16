use std::fmt;

use serde_core::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

// Deserializing straight into Value silently replaces earlier ownership claims.
pub(super) fn parse(bytes: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice(bytes).map(|Record(value)| value)
}

struct Record(Value);
struct RecordVisitor;

impl<'de> Deserialize<'de> for Record {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RecordVisitor)
    }
}

impl<'de> Visitor<'de> for RecordVisitor {
    type Value = Record;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("JSON with unique object keys")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut input: M) -> Result<Record, M::Error> {
        let mut fields = Map::new();
        while let Some(key) = input.next_key::<String>()? {
            if fields.contains_key(&key) {
                return Err(M::Error::custom("duplicate installation record key"));
            }
            fields.insert(key, input.next_value::<Record>()?.0);
        }
        Ok(Record(Value::Object(fields)))
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut input: S) -> Result<Record, S::Error> {
        let mut items = Vec::new();
        while let Some(Record(item)) = input.next_element()? {
            items.push(item);
        }
        Ok(Record(Value::Array(items)))
    }

    fn visit_unit<E>(self) -> Result<Record, E> {
        Ok(Record(Value::Null))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Record, E> {
        Ok(Record(value.into()))
    }

    fn visit_str<E>(self, value: &str) -> Result<Record, E> {
        Ok(Record(value.into()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Record, E> {
        Ok(Record(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Record, E> {
        Ok(Record(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Record, E> {
        Ok(Record(value.into()))
    }
}

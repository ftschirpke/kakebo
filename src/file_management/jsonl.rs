use std::io::{BufRead, Write};

use serde::{de::DeserializeOwned, Serialize};

use crate::errors::KakeboError;

pub fn write_record<W: Write, T: Serialize>(writer: &mut W, record: &T) -> Result<(), KakeboError> {
    serde_json::to_writer(&mut *writer, record)?;
    writer.write_all(b"\n")?;
    Ok(())
}

pub fn serialize_records<T: Serialize>(records: &[T]) -> Result<Vec<u8>, KakeboError> {
    let mut serialized = Vec::new();
    for record in records {
        write_record(&mut serialized, record)?;
    }
    Ok(serialized)
}

pub fn read_records<R: BufRead, T: DeserializeOwned>(reader: R) -> Result<Vec<T>, KakeboError> {
    let mut records = Vec::new();
    for (index, line) in reader.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let record = serde_json::from_str(&line).map_err(|source| KakeboError::JsonlRecord {
            line_number: index + 1,
            source,
        })?;
        records.push(record);
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{entries::transaction::Category, test_support::category};

    #[test]
    fn records_survive_round_trip() {
        let written = vec![category("groceries"), category("restaurant")];
        let serialized = serialize_records(&written).unwrap();
        let read: Vec<Category> = read_records(serialized.as_slice()).unwrap();
        assert_eq!(read, written);
    }

    #[test]
    fn each_record_on_own_line() {
        let records = [category("groceries"), category("restaurant")];
        let serialized = String::from_utf8(serialize_records(&records).unwrap()).unwrap();
        assert_eq!(serialized, "\"groceries\"\n\"restaurant\"\n");
    }

    #[test]
    fn blank_lines_skipped() {
        let text = "\n\"groceries\"\n\n";
        let read: Vec<Category> = read_records(text.as_bytes()).unwrap();
        assert_eq!(read, vec![category("groceries")]);
    }

    #[test]
    fn malformed_line_reported_with_line_number() {
        let text = "\"groceries\"\n\n{not json}\n";
        let read: Result<Vec<Category>, _> = read_records(text.as_bytes());
        assert!(matches!(
            read,
            Err(KakeboError::JsonlRecord { line_number: 3, .. })
        ));
    }
}

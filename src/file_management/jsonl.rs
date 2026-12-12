use std::{
    fs::{create_dir_all, File, OpenOptions},
    io::{BufRead, BufReader, BufWriter, ErrorKind, Write},
    path::Path,
};

use serde::{de::DeserializeOwned, Serialize};

use crate::errors::KakeboError;

pub fn write_record<W: Write, T: Serialize>(
    writer: &mut W,
    record: &T,
) -> Result<(), KakeboError> {
    serde_json::to_writer(&mut *writer, record)?;
    writer.write_all(b"\n")?;
    Ok(())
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

pub fn append_records<T: Serialize>(path: &Path, records: &[T]) -> Result<(), KakeboError> {
    if let Some(directory) = path.parent() {
        create_dir_all(directory)?;
    }
    let file = OpenOptions::new().append(true).create(true).open(path)?;
    let mut writer = BufWriter::new(file);
    for record in records {
        write_record(&mut writer, record)?;
    }
    writer.flush()?;
    Ok(())
}

pub fn load_records<T: DeserializeOwned>(path: &Path) -> Result<Vec<T>, KakeboError> {
    match File::open(path) {
        Ok(file) => read_records(BufReader::new(file)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use std::{env::temp_dir, fs::remove_dir_all, path::PathBuf, process};

    use super::*;
    use crate::entries::transaction::{Categorization, Category, TransactionId};

    fn categorization(transaction: &str, category: &str) -> Categorization {
        Categorization {
            transaction: TransactionId(transaction.to_string()),
            category: Category(category.to_string()),
        }
    }

    fn unique_test_directory(test_name: &str) -> PathBuf {
        temp_dir().join(format!("kakebo-{}-{test_name}", process::id()))
    }

    #[test]
    fn records_survive_in_memory_round_trip() {
        let written = vec![
            categorization("3f9a1c", "groceries"),
            categorization("77b0e2", "restaurant"),
        ];
        let mut buffer = Vec::new();
        for record in &written {
            write_record(&mut buffer, record).unwrap();
        }
        let read: Vec<Categorization> = read_records(buffer.as_slice()).unwrap();
        assert_eq!(read, written);
    }

    #[test]
    fn blank_lines_skipped() {
        let text = "\n{\"transaction\":\"3f9a1c\",\"category\":\"groceries\"}\n\n";
        let read: Vec<Categorization> = read_records(text.as_bytes()).unwrap();
        assert_eq!(read, vec![categorization("3f9a1c", "groceries")]);
    }

    #[test]
    fn malformed_line_reported_with_line_number() {
        let text = "{\"transaction\":\"3f9a1c\",\"category\":\"groceries\"}\n\n{not json}\n";
        let read: Result<Vec<Categorization>, _> = read_records(text.as_bytes());
        assert!(matches!(
            read,
            Err(KakeboError::JsonlRecord { line_number: 3, .. })
        ));
    }

    #[test]
    fn missing_file_holds_no_records() {
        let path = unique_test_directory("missing").join("categorizations.jsonl");
        let read: Vec<Categorization> = load_records(&path).unwrap();
        assert!(read.is_empty());
    }

    #[test]
    fn appending_twice_keeps_earlier_records() {
        let directory = unique_test_directory("append");
        let path = directory.join("nested").join("categorizations.jsonl");
        let first = categorization("3f9a1c", "groceries");
        let second = categorization("77b0e2", "restaurant");

        append_records(&path, std::slice::from_ref(&first)).unwrap();
        append_records(&path, std::slice::from_ref(&second)).unwrap();
        let read: Vec<Categorization> = load_records(&path).unwrap();
        remove_dir_all(&directory).unwrap();

        assert_eq!(read, vec![first, second]);
    }
}

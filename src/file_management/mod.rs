use std::{
    any::Any,
    fs::{self, OpenOptions},
    io::{BufWriter, ErrorKind},
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use serde::{de::DeserializeOwned, Serialize};

use crate::errors::KakeboError;

pub mod jsonl;

pub fn file_writer_from_naive_date(
    root_path: &std::path::Path,
    kind: &str,
    date: &NaiveDate,
) -> Result<std::io::BufWriter<std::fs::File>, std::io::Error> {
    let filename = date.format("%Y.jsonl").to_string();
    let path = root_path.join(kind).join(filename);
    if let Some(dir) = path.parent() {
        if !std::fs::exists(dir)? {
            std::fs::create_dir_all(dir)?;
        }
    }
    let file = OpenOptions::new().append(true).create(true).open(&path)?;
    let buf_writer = BufWriter::new(file);
    Ok(buf_writer)
}

const MEBIBYTE: u64 = 1 << 20;
const DEFAULT_MAX_OPEN_FILE_COUNT: usize = 200;
const DEFAULT_MAX_OPEN_BYTES: u64 = 256 * MEBIBYTE;
const UNFINISHED_WRITE_SUFFIX: &str = ".tmp";

pub trait Record: Serialize + DeserializeOwned + 'static {}

impl<T: Serialize + DeserializeOwned + 'static> Record for T {}

trait RecordList {
    fn serialized(&self) -> Result<Vec<u8>, KakeboError>;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: Record> RecordList for Vec<T> {
    fn serialized(&self) -> Result<Vec<u8>, KakeboError> {
        jsonl::serialize_records(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheLimits {
    pub max_open_file_count: usize,
    pub max_open_bytes: u64,
}

impl Default for CacheLimits {
    fn default() -> Self {
        Self {
            max_open_file_count: DEFAULT_MAX_OPEN_FILE_COUNT,
            max_open_bytes: DEFAULT_MAX_OPEN_BYTES,
        }
    }
}

struct OpenFile {
    path: PathBuf,
    records: Box<dyn RecordList>,
    approximate_bytes: u64,
    has_unsaved_records: bool,
}

impl OpenFile {
    fn load<T: Record>(path: &Path) -> Result<Self, KakeboError> {
        let stored = read_or_empty(path)?;
        let records: Vec<T> = jsonl::read_records(stored.as_slice())?;
        Ok(Self {
            path: path.to_owned(),
            records: Box::new(records),
            approximate_bytes: stored.len() as u64,
            has_unsaved_records: false,
        })
    }

    fn records<T: Record>(&self) -> Result<&Vec<T>, KakeboError> {
        self.records
            .as_any()
            .downcast_ref()
            .ok_or_else(|| holds_other_record_type(&self.path))
    }

    fn append<T: Record>(&mut self, record: T) -> Result<(), KakeboError> {
        let records: &mut Vec<T> = self
            .records
            .as_any_mut()
            .downcast_mut()
            .ok_or_else(|| holds_other_record_type(&self.path))?;
        self.approximate_bytes += size_of::<T>() as u64;
        records.push(record);
        self.has_unsaved_records = true;
        Ok(())
    }

    fn save(&mut self) -> Result<(), KakeboError> {
        if self.has_unsaved_records {
            write_atomically(&self.path, &self.records.serialized()?)?;
            self.has_unsaved_records = false;
        }
        Ok(())
    }
}

fn read_or_empty(path: &Path) -> Result<Vec<u8>, KakeboError> {
    match fs::read(path) {
        Ok(stored) => Ok(stored),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

fn write_atomically(path: &Path, content: &[u8]) -> Result<(), KakeboError> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let mut unfinished_path = path.as_os_str().to_owned();
    unfinished_path.push(UNFINISHED_WRITE_SUFFIX);
    fs::write(&unfinished_path, content)?;
    fs::rename(&unfinished_path, path)?;
    Ok(())
}

fn holds_other_record_type(path: &Path) -> KakeboError {
    KakeboError::InvalidArgument(format!(
        "{} is open with a different record type",
        path.display()
    ))
}

pub struct FileManager {
    limits: CacheLimits,
    open_files_least_recently_used_first: Vec<OpenFile>,
}

impl FileManager {
    pub fn new(limits: CacheLimits) -> Self {
        Self {
            limits,
            open_files_least_recently_used_first: Vec::new(),
        }
    }

    pub fn records<T: Record>(&mut self, path: &Path) -> Result<&[T], KakeboError> {
        let file = self.most_recently_used::<T>(path)?;
        Ok(file.records()?)
    }

    pub fn append<T: Record>(&mut self, path: &Path, record: T) -> Result<(), KakeboError> {
        self.most_recently_used::<T>(path)?.append(record)?;
        self.close_least_recently_used_over_limits()
    }

    pub fn save_all(&mut self) -> Result<(), KakeboError> {
        for file in &mut self.open_files_least_recently_used_first {
            file.save()?;
        }
        Ok(())
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.position(path).is_some()
    }

    pub fn approximate_open_bytes(&self) -> u64 {
        self.open_files_least_recently_used_first
            .iter()
            .map(|file| file.approximate_bytes)
            .sum()
    }

    fn position(&self, path: &Path) -> Option<usize> {
        self.open_files_least_recently_used_first
            .iter()
            .position(|file| file.path == path)
    }

    fn most_recently_used<T: Record>(&mut self, path: &Path) -> Result<&mut OpenFile, KakeboError> {
        let file = match self.position(path) {
            Some(position) => self.open_files_least_recently_used_first.remove(position),
            None => OpenFile::load::<T>(path)?,
        };
        self.open_files_least_recently_used_first.push(file);
        self.close_least_recently_used_over_limits()?;
        let most_recent = self.open_files_least_recently_used_first.len() - 1;
        Ok(&mut self.open_files_least_recently_used_first[most_recent])
    }

    fn close_least_recently_used_over_limits(&mut self) -> Result<(), KakeboError> {
        while self.open_files_least_recently_used_first.len() > 1 && self.exceeds_limits() {
            self.open_files_least_recently_used_first[0].save()?;
            self.open_files_least_recently_used_first.remove(0);
        }
        Ok(())
    }

    fn exceeds_limits(&self) -> bool {
        self.open_files_least_recently_used_first.len() > self.limits.max_open_file_count
            || self.approximate_open_bytes() > self.limits.max_open_bytes
    }
}

impl Drop for FileManager {
    fn drop(&mut self) {
        if let Err(error) = self.save_all() {
            eprintln!("Unsaved records lost: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        entries::transaction::{Categorization, Transaction},
        test_support::{categorization, grocery_purchase, TestDirectory},
    };

    const UNLIMITED_BYTES: u64 = u64::MAX;

    fn manager_with_max_open_files(max_open_file_count: usize) -> FileManager {
        FileManager::new(CacheLimits {
            max_open_file_count,
            max_open_bytes: UNLIMITED_BYTES,
        })
    }

    fn records_on_disk<T: Record>(path: &Path) -> Vec<T> {
        jsonl::read_records(fs::read(path).unwrap().as_slice()).unwrap()
    }

    #[test]
    fn appended_record_visible_in_records() {
        let directory = TestDirectory::new("manager-append-visible");
        let path = directory.file("categorizations.jsonl");
        let mut manager = FileManager::new(CacheLimits::default());

        manager
            .append(&path, categorization("3f9a1c", "groceries"))
            .unwrap();
        manager
            .append(&path, categorization("77b0e2", "restaurant"))
            .unwrap();

        assert_eq!(
            manager.records::<Categorization>(&path).unwrap(),
            [
                categorization("3f9a1c", "groceries"),
                categorization("77b0e2", "restaurant")
            ]
        );
    }

    #[test]
    fn existing_file_records_loaded() {
        let directory = TestDirectory::new("manager-existing");
        let path = directory.file("transactions.jsonl");
        let stored = jsonl::serialize_records(&[grocery_purchase()]).unwrap();
        write_atomically(&path, &stored).unwrap();
        let mut manager = FileManager::new(CacheLimits::default());

        assert_eq!(
            manager.records::<Transaction>(&path).unwrap(),
            [grocery_purchase()]
        );
    }

    #[test]
    fn reading_missing_file_creates_nothing() {
        let directory = TestDirectory::new("manager-missing");
        let path = directory.file("categorizations.jsonl");
        let mut manager = FileManager::new(CacheLimits::default());

        assert!(manager.records::<Categorization>(&path).unwrap().is_empty());
        drop(manager);

        assert!(!path.exists());
    }

    #[test]
    fn append_written_on_save_not_before() {
        let directory = TestDirectory::new("manager-save");
        let path = directory.file("categorizations.jsonl");
        let mut manager = FileManager::new(CacheLimits::default());

        manager
            .append(&path, categorization("3f9a1c", "groceries"))
            .unwrap();
        assert!(!path.exists());
        manager.save_all().unwrap();

        assert_eq!(
            records_on_disk::<Categorization>(&path),
            [categorization("3f9a1c", "groceries")]
        );
    }

    #[test]
    fn save_keeps_earlier_records_and_leaves_no_unfinished_file() {
        let directory = TestDirectory::new("manager-save-twice");
        let path = directory.file("nested/categorizations.jsonl");
        let mut manager = FileManager::new(CacheLimits::default());

        manager
            .append(&path, categorization("3f9a1c", "groceries"))
            .unwrap();
        manager.save_all().unwrap();
        manager
            .append(&path, categorization("77b0e2", "restaurant"))
            .unwrap();
        manager.save_all().unwrap();

        assert_eq!(
            records_on_disk::<Categorization>(&path),
            [
                categorization("3f9a1c", "groceries"),
                categorization("77b0e2", "restaurant")
            ]
        );
        let files_in_directory = fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(files_in_directory, 1);
    }

    #[test]
    fn dropped_manager_saves() {
        let directory = TestDirectory::new("manager-drop");
        let path = directory.file("categorizations.jsonl");
        let mut manager = FileManager::new(CacheLimits::default());

        manager
            .append(&path, categorization("3f9a1c", "groceries"))
            .unwrap();
        drop(manager);

        assert_eq!(
            records_on_disk::<Categorization>(&path),
            [categorization("3f9a1c", "groceries")]
        );
    }

    #[test]
    fn least_recently_used_file_closed_at_file_count_limit() {
        let directory = TestDirectory::new("manager-count-limit");
        let (first, second, third) = (
            directory.file("first.jsonl"),
            directory.file("second.jsonl"),
            directory.file("third.jsonl"),
        );
        let mut manager = manager_with_max_open_files(2);

        manager
            .append(&first, categorization("3f9a1c", "groceries"))
            .unwrap();
        manager
            .append(&second, categorization("77b0e2", "restaurant"))
            .unwrap();
        manager.records::<Categorization>(&first).unwrap();
        manager
            .append(&third, categorization("c41d09", "hobby"))
            .unwrap();

        assert!(manager.is_open(&first));
        assert!(!manager.is_open(&second));
        assert!(manager.is_open(&third));
    }

    #[test]
    fn least_recently_used_file_closed_at_byte_limit() {
        let directory = TestDirectory::new("manager-byte-limit");
        let (first, second) = (directory.file("first.jsonl"), directory.file("second.jsonl"));
        let stored = jsonl::serialize_records(&[categorization("3f9a1c", "groceries")]).unwrap();
        write_atomically(&first, &stored).unwrap();
        let mut manager = FileManager::new(CacheLimits {
            max_open_file_count: DEFAULT_MAX_OPEN_FILE_COUNT,
            max_open_bytes: stored.len() as u64,
        });

        manager.records::<Categorization>(&first).unwrap();
        assert!(manager.is_open(&first));
        manager
            .append(&second, categorization("c41d09", "groceries"))
            .unwrap();

        assert!(!manager.is_open(&first));
        assert!(manager.is_open(&second));
    }

    #[test]
    fn file_over_byte_limit_stays_open_while_most_recent() {
        let directory = TestDirectory::new("manager-oversized");
        let path = directory.file("categorizations.jsonl");
        let mut manager = FileManager::new(CacheLimits {
            max_open_file_count: DEFAULT_MAX_OPEN_FILE_COUNT,
            max_open_bytes: 1,
        });

        manager
            .append(&path, categorization("3f9a1c", "groceries"))
            .unwrap();

        assert!(manager.is_open(&path));
    }

    #[test]
    fn closed_file_saved_and_reloaded() {
        let directory = TestDirectory::new("manager-reload");
        let (first, second) = (directory.file("first.jsonl"), directory.file("second.jsonl"));
        let mut manager = manager_with_max_open_files(1);

        manager
            .append(&first, categorization("3f9a1c", "groceries"))
            .unwrap();
        manager
            .append(&second, categorization("77b0e2", "restaurant"))
            .unwrap();
        assert!(!manager.is_open(&first));

        assert_eq!(
            manager.records::<Categorization>(&first).unwrap(),
            [categorization("3f9a1c", "groceries")]
        );
    }

    #[test]
    fn append_of_other_record_type_rejected() {
        let directory = TestDirectory::new("manager-type-mismatch");
        let path = directory.file("categorizations.jsonl");
        let mut manager = FileManager::new(CacheLimits::default());
        manager
            .append(&path, categorization("3f9a1c", "groceries"))
            .unwrap();

        let appended = manager.append(&path, grocery_purchase());
        manager.save_all().unwrap();

        assert!(matches!(appended, Err(KakeboError::InvalidArgument(_))));
        assert_eq!(
            records_on_disk::<Categorization>(&path),
            [categorization("3f9a1c", "groceries")]
        );
    }
}

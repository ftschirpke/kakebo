use std::{
    collections::{HashMap, VecDeque},
    fmt::Write,
    fs::{metadata, File, OpenOptions},
    io::{self, BufReader, BufWriter},
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

pub mod jsonl;

use crate::{
    entries::{group_payment, transaction},
    types::Id,
};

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

const MAX_OPEN_FILE_COUNT: usize = 200;
const MAX_OPEN_FILE_SIZE: u64 = 256 << 20; // 256 MB

pub enum FileContentKind {
    StringSet,
    TransactionList,
    GroupPaymentList,
}

type StringSetType = HashMap<String, Id>;
type TransactionListType = Vec<transaction::Transaction>;
type GroupPaymentListType = Vec<group_payment::GroupPayment>;

enum FileContent {
    StringSet(StringSetType),
    TransactionList(TransactionListType),
    GroupPaymentList(GroupPaymentListType),
}

const _: () = assert!(size_of::<FileContent>() <= 64);

pub struct FileManager {
    paths: VecDeque<PathBuf>,
    writers: VecDeque<BufWriter<File>>,
    contents: VecDeque<FileContent>,
    sizes: VecDeque<u64>,
}

impl FileManager {
    pub fn new() -> Self {
        return Self {
            paths: VecDeque::with_capacity(MAX_OPEN_FILE_COUNT),
            writers: VecDeque::with_capacity(MAX_OPEN_FILE_COUNT),
            contents: VecDeque::with_capacity(MAX_OPEN_FILE_COUNT),
            sizes: VecDeque::with_capacity(MAX_OPEN_FILE_COUNT),
        };
    }

    pub fn get_writer(
        &mut self,
        path: &Path,
        kind: FileContentKind,
    ) -> Result<&mut BufWriter<File>, io::Error> {
        let index = self.index_or_open(path, kind)?;
        let writer = self
            .writers
            .get_mut(index)
            .expect("Access to writers with calculated position is valid.");
        Ok(writer)
    }

    pub fn get_string_set_from_path(
        &mut self,
        path: &Path,
    ) -> Result<&mut StringSetType, io::Error> {
        match self.get_contents(path, FileContentKind::StringSet)? {
            FileContent::StringSet(set) => Ok(set),
            _ => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "File does not contain a string set.",
            )),
        }
    }

    pub fn get_transaction_list_from_path(
        &mut self,
        path: &Path,
    ) -> Result<&mut TransactionListType, io::Error> {
        match self.get_contents(path, FileContentKind::TransactionList)? {
            FileContent::TransactionList(list) => Ok(list),
            _ => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "File does not contain a transaction list.",
            )),
        }
    }

    pub fn get_group_payment_list_from_path(
        &mut self,
        path: &Path,
    ) -> Result<&mut GroupPaymentListType, io::Error> {
        match self.get_contents(path, FileContentKind::GroupPaymentList)? {
            FileContent::GroupPaymentList(list) => Ok(list),
            _ => {
                let error = io::Error::new(
                    io::ErrorKind::NotFound,
                    "File does not contain a group payment list.",
                );
                Err(error)
            }
        }
    }

    fn get_contents(
        &mut self,
        path: &Path,
        kind: FileContentKind,
    ) -> Result<&mut FileContent, io::Error> {
        let index = self.index_or_open(path, kind)?;
        let contents = self
            .contents
            .get_mut(index)
            .expect("Access to contents with calculated position is valid.");
        Ok(contents)
    }

    pub fn get_total_open_size(&self) -> u64 {
        return self.sizes.iter().sum();
    }

    fn close_until_size(&mut self, target_size: u64) {
        let mut open_size = self.get_total_open_size();
        while open_size > target_size {
            let removed_size = self.sizes.pop_front().unwrap_or(0);
            self.paths.pop_front();
            self.writers.pop_front();
            self.contents.pop_front();
            self.sizes.pop_front();
            open_size = open_size - removed_size;
        }
        assert!(self.paths.len() == self.writers.len());
        assert!(self.paths.len() == self.contents.len());
        assert!(self.paths.len() == self.sizes.len());
    }

    fn open_file(&mut self, path: &Path, kind: FileContentKind) -> Result<usize, io::Error> {
        let file_size = metadata(path)?.len();
        self.close_until_size(MAX_OPEN_FILE_SIZE - file_size);

        let new_path = path.to_owned();
        let read_file = OpenOptions::new().create(true).read(true).open(&path)?;
        let reader = BufReader::new(read_file);
        let new_contents = match kind {
            FileContentKind::StringSet => {
                let set: StringSetType = serde_json::from_reader(reader)?;
                FileContent::StringSet(set)
            }
            FileContentKind::TransactionList => {
                let transactions: TransactionListType = serde_json::from_reader(reader)?;
                FileContent::TransactionList(transactions)
            }
            FileContentKind::GroupPaymentList => {
                let group_payments: GroupPaymentListType = serde_json::from_reader(reader)?;
                FileContent::GroupPaymentList(group_payments)
            }
        };

        let new_file = OpenOptions::new().create(true).append(true).open(&path)?;
        let new_writer = BufWriter::new(new_file);
        self.paths.push_back(new_path);
        self.writers.push_back(new_writer);
        self.contents.push_back(new_contents);
        self.sizes.push_back(file_size);

        assert!(self.paths.len() == self.writers.len());
        assert!(self.paths.len() == self.contents.len());
        assert!(self.paths.len() == self.sizes.len());

        Ok(self.paths.len())
    }

    fn index(&self, path: &Path) -> Option<usize> {
        self.paths.iter().position(|p| p == path)
    }

    fn index_or_open(&mut self, path: &Path, kind: FileContentKind) -> Result<usize, io::Error> {
        if let Some(index) = self.index(path) {
            Ok(index)
        } else {
            self.open_file(path, kind)
        }
    }
}

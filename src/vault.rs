use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
};

use jiff::civil::Date;

use crate::errors::KakeboError;

const TRANSACTIONS_DIRECTORY: &str = "transactions";
const GROUP_PAYMENTS_DIRECTORY: &str = "group_payments";
const REPAYMENTS_DIRECTORY: &str = "repayments";
const PEOPLE_FILE: &str = "people.jsonl.age";
const KEY_FILE: &str = "key.age";
const ACCOUNTS_FILE: &str = "accounts.toml";
const CATEGORIES_FILE: &str = "categories.jsonl.age";
const REMEMBERED_CHOICES_FILE: &str = "remembered_choices.jsonl.age";
const MONTH_FILE_SUFFIX: &str = ".jsonl.age";
const YEAR_FILE_SUFFIX: &str = ".jsonl.age";
const FIRST_DAY: i8 = 1;

pub struct Vault {
    transactions_directory: PathBuf,
    group_payments_directory: PathBuf,
    repayments_directory: PathBuf,
    pub people: PathBuf,
    pub key: PathBuf,
    pub accounts: PathBuf,
    pub categories: PathBuf,
    pub remembered_choices: PathBuf,
}

impl Vault {
    pub fn in_directory(root: &Path) -> Self {
        Self {
            transactions_directory: root.join(TRANSACTIONS_DIRECTORY),
            group_payments_directory: root.join(GROUP_PAYMENTS_DIRECTORY),
            repayments_directory: root.join(REPAYMENTS_DIRECTORY),
            people: root.join(PEOPLE_FILE),
            key: root.join(KEY_FILE),
            accounts: root.join(ACCOUNTS_FILE),
            categories: root.join(CATEGORIES_FILE),
            remembered_choices: root.join(REMEMBERED_CHOICES_FILE),
        }
    }

    pub fn holds_encrypted_data(&self) -> Result<bool, KakeboError> {
        Ok(self.categories.exists()
            || self.remembered_choices.exists()
            || self.people.exists()
            || self.group_payments_directory.exists()
            || self.repayments_directory.exists()
            || !self.months_with_transactions_newest_first()?.is_empty())
    }

    pub fn group_payments_of_year(&self, day_in_year: Date) -> PathBuf {
        year_file_in(&self.group_payments_directory, day_in_year)
    }

    pub fn group_payment_files(&self) -> Result<Vec<PathBuf>, KakeboError> {
        year_files_in(&self.group_payments_directory)
    }

    pub fn repayment_files(&self) -> Result<Vec<PathBuf>, KakeboError> {
        year_files_in(&self.repayments_directory)
    }

    pub fn repayments_of_year(&self, day_in_year: Date) -> PathBuf {
        year_file_in(&self.repayments_directory, day_in_year)
    }

    pub fn transactions_of_month(&self, day_in_month: Date) -> PathBuf {
        self.transactions_directory
            .join(format!("{:04}", day_in_month.year()))
            .join(format!("{:02}{MONTH_FILE_SUFFIX}", day_in_month.month()))
    }

    pub fn months_with_transactions_newest_first(&self) -> Result<Vec<Date>, KakeboError> {
        let mut first_days_of_months = Vec::new();
        for year_directory in entries_of(&self.transactions_directory)? {
            let Some(year) = number_before::<i16>(&year_directory, "") else {
                continue;
            };
            for month_file in entries_of(&year_directory)? {
                let month = number_before::<i8>(&month_file, MONTH_FILE_SUFFIX);
                let first_day = month.and_then(|month| Date::new(year, month, FIRST_DAY).ok());
                first_days_of_months.extend(first_day);
            }
        }
        first_days_of_months.sort();
        first_days_of_months.reverse();
        Ok(first_days_of_months)
    }
}

fn year_file_in(directory: &Path, day_in_year: Date) -> PathBuf {
    directory.join(format!("{:04}{YEAR_FILE_SUFFIX}", day_in_year.year()))
}

fn year_files_in(directory: &Path) -> Result<Vec<PathBuf>, KakeboError> {
    let mut year_files = entries_of(directory)?;
    year_files.retain(|file| number_before::<i16>(file, YEAR_FILE_SUFFIX).is_some());
    year_files.sort();
    Ok(year_files)
}

fn entries_of(directory: &Path) -> Result<Vec<PathBuf>, KakeboError> {
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(directory)? {
        entries.push(entry?.path());
    }
    Ok(entries)
}

fn number_before<Number: FromStr>(path: &Path, file_name_suffix: &str) -> Option<Number> {
    path.file_name()?
        .to_str()?
        .strip_suffix(file_name_suffix)?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDirectory;

    #[test]
    fn months_listed_newest_first_ignoring_other_files() {
        let directory = TestDirectory::new("vault-months");
        let vault = Vault::in_directory(directory.path());
        let stored_months = [
            Date::constant(2025, 12, 1),
            Date::constant(2026, 11, 1),
            Date::constant(2026, 2, 1),
        ];
        for month in stored_months {
            let month_file = vault.transactions_of_month(month);
            fs::create_dir_all(month_file.parent().unwrap()).unwrap();
            fs::write(month_file, "").unwrap();
        }
        fs::write(directory.file("transactions/2026/02.jsonl.age.tmp"), "").unwrap();
        fs::write(directory.file("transactions/2026/03.jsonl"), "").unwrap();
        fs::write(directory.file("transactions/notes.txt"), "").unwrap();

        assert_eq!(
            vault.months_with_transactions_newest_first().unwrap(),
            [
                Date::constant(2026, 11, 1),
                Date::constant(2026, 2, 1),
                Date::constant(2025, 12, 1)
            ]
        );
    }

    #[test]
    fn encrypted_data_noticed_in_any_data_file() {
        let empty_directory = TestDirectory::new("vault-no-data");
        let empty = Vault::in_directory(empty_directory.path());
        let with_categories_directory = TestDirectory::new("vault-categories");
        let with_categories = Vault::in_directory(with_categories_directory.path());
        fs::create_dir_all(with_categories_directory.path()).unwrap();
        fs::write(&with_categories.categories, "").unwrap();
        let with_month_directory = TestDirectory::new("vault-month");
        let with_month = Vault::in_directory(with_month_directory.path());
        let month_file = with_month.transactions_of_month(Date::constant(2026, 12, 1));
        fs::create_dir_all(month_file.parent().unwrap()).unwrap();
        fs::write(month_file, "").unwrap();

        assert!(!empty.holds_encrypted_data().unwrap());
        assert!(with_categories.holds_encrypted_data().unwrap());
        assert!(with_month.holds_encrypted_data().unwrap());
    }

    #[test]
    fn vault_without_transactions_has_no_months() {
        let directory = TestDirectory::new("vault-no-months");
        let vault = Vault::in_directory(directory.path());

        assert!(vault
            .months_with_transactions_newest_first()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn transactions_in_one_encrypted_file_per_month_in_year_directory() {
        let vault = Vault::in_directory(Path::new("vault"));
        assert_eq!(
            vault.transactions_of_month(Date::constant(2026, 3, 17)),
            Path::new("vault/transactions/2026/03.jsonl.age")
        );
    }

    #[test]
    fn group_payments_and_repayments_in_one_encrypted_file_per_year() {
        let vault = Vault::in_directory(Path::new("vault"));
        let day = Date::constant(2026, 3, 17);

        assert_eq!(
            vault.group_payments_of_year(day),
            Path::new("vault/group_payments/2026.jsonl.age")
        );
        assert_eq!(
            vault.repayments_of_year(day),
            Path::new("vault/repayments/2026.jsonl.age")
        );
    }

    #[test]
    fn only_accounts_file_has_no_encrypted_name() {
        let vault = Vault::in_directory(Path::new("vault"));
        let encrypted = [&vault.key, &vault.categories, &vault.remembered_choices];

        assert!(encrypted
            .iter()
            .all(|path| path.extension() == Some("age".as_ref())));
        assert_eq!(vault.accounts, Path::new("vault/accounts.toml"));
    }
}

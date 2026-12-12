use std::path::{Path, PathBuf};

use jiff::civil::Date;

const TRANSACTIONS_DIRECTORY: &str = "transactions";
const CATEGORIES_FILE: &str = "categories.jsonl";
const ACCOUNTS_FILE: &str = "accounts.toml";
const REMEMBERED_CHOICES_FILE: &str = "remembered_choices.jsonl";

pub struct Vault {
    transactions_directory: PathBuf,
    pub categories: PathBuf,
    pub accounts: PathBuf,
    pub remembered_choices: PathBuf,
}

impl Vault {
    pub fn in_directory(root: &Path) -> Self {
        Self {
            transactions_directory: root.join(TRANSACTIONS_DIRECTORY),
            categories: root.join(CATEGORIES_FILE),
            accounts: root.join(ACCOUNTS_FILE),
            remembered_choices: root.join(REMEMBERED_CHOICES_FILE),
        }
    }

    pub fn transactions_of_month(&self, day_in_month: Date) -> PathBuf {
        self.transactions_directory
            .join(format!("{:04}", day_in_month.year()))
            .join(format!("{:02}.jsonl", day_in_month.month()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transactions_in_one_file_per_month_in_year_directory() {
        let vault = Vault::in_directory(Path::new("vault"));
        assert_eq!(
            vault.transactions_of_month(Date::constant(2026, 3, 17)),
            Path::new("vault/transactions/2026/03.jsonl")
        );
    }
}

use std::{
    env::temp_dir,
    fs::remove_dir_all,
    path::{Path, PathBuf},
    process,
};

use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::entries::transaction::{
    AccountId, BankTransaction, Category, Decision, Transaction, TransactionId,
};

pub struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    pub fn new(test_name: &str) -> Self {
        let path = temp_dir().join(format!("kakebo-{}-{test_name}", process::id()));
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = remove_dir_all(&self.path);
    }
}

pub fn category(name: &str) -> Category {
    Category(name.to_string())
}

pub fn bank_transaction(id: &str, booking_date: Date, counterparty: &str) -> BankTransaction {
    BankTransaction {
        id: TransactionId(id.to_string()),
        account: AccountId("giro".to_string()),
        booking_date,
        amount: Decimal::new(-4250, 2),
        counterparty: counterparty.to_string(),
        purpose: "Kartenzahlung\n11.12. 18:03".to_string(),
        raw_csv_row: format!("{booking_date};{counterparty};-42,50"),
    }
}

pub fn undecided_grocery_purchase() -> BankTransaction {
    bank_transaction("3f9a1c", Date::constant(2026, 12, 11), "REWE Markt GmbH")
}

pub fn grocery_purchase() -> Transaction {
    undecided_grocery_purchase().decided(Decision {
        category: category("groceries"),
        note: None,
    })
}

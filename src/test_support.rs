use std::{
    env::temp_dir,
    fs::remove_dir_all,
    path::PathBuf,
    process,
};

use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::entries::transaction::{
    AccountId, Categorization, Category, Transaction, TransactionId,
};

pub struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    pub fn new(test_name: &str) -> Self {
        let path = temp_dir().join(format!("kakebo-{}-{test_name}", process::id()));
        Self { path }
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

pub fn categorization(transaction: &str, category: &str) -> Categorization {
    Categorization {
        transaction: TransactionId(transaction.to_string()),
        category: Category(category.to_string()),
    }
}

pub fn grocery_purchase() -> Transaction {
    Transaction {
        id: TransactionId("3f9a1c".to_string()),
        account: AccountId("giro".to_string()),
        booking_date: Date::constant(2026, 12, 11),
        amount: Decimal::new(-4250, 2),
        counterparty: "REWE Markt GmbH".to_string(),
        purpose: "Kartenzahlung\n11.12. 18:03".to_string(),
        raw_csv_row: "11.12.2026;REWE Markt GmbH;\"Kartenzahlung\n11.12. 18:03\";-42,50"
            .to_string(),
    }
}

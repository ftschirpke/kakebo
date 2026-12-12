use std::fmt::{self, Display};

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct TransactionId(pub String);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct AccountId(pub String);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct Category(pub String);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BankTransaction {
    pub id: TransactionId,
    pub account: AccountId,
    pub booking_date: Date,
    pub amount: Decimal,
    pub counterparty: String,
    pub purpose: String,
    pub raw_csv_row: String,
}

impl BankTransaction {
    pub fn decided(self, decision: Decision) -> Transaction {
        Transaction {
            bank: self,
            category: decision.category,
            note: decision.note,
        }
    }
}

impl Display for BankTransaction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}  {}  {}\n{}",
            self.booking_date, self.amount, self.counterparty, self.purpose
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub category: Category,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Transaction {
    #[serde(flatten)]
    pub bank: BankTransaction,
    pub category: Category,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{category, grocery_purchase, undecided_grocery_purchase};

    #[test]
    fn transaction_survives_jsonl_round_trip() {
        let transaction = grocery_purchase();
        let line = serde_json::to_string(&transaction).unwrap();
        assert!(!line.contains('\n'));
        let parsed: Transaction = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, transaction);
    }

    #[test]
    fn note_survives_jsonl_round_trip() {
        let transaction = undecided_grocery_purchase().decided(Decision {
            category: category("groceries"),
            note: Some("Geburtstagskuchen".to_string()),
        });
        let line = serde_json::to_string(&transaction).unwrap();
        let parsed: Transaction = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, transaction);
    }

    #[test]
    fn bank_fields_and_category_share_one_flat_json_object() {
        let line = serde_json::to_string(&grocery_purchase()).unwrap();
        assert!(line.starts_with(r#"{"id":"3f9a1c","account":"giro","#));
        assert!(line.ends_with(r#""category":"groceries"}"#));
    }

    #[test]
    fn bank_transaction_displayed_on_two_lines() {
        assert_eq!(
            undecided_grocery_purchase().to_string(),
            "2026-12-11  -42.50  REWE Markt GmbH\nKartenzahlung\n11.12. 18:03"
        );
    }
}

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
pub struct Transaction {
    pub id: TransactionId,
    pub account: AccountId,
    pub booking_date: Date,
    pub amount: Decimal,
    pub counterparty: String,
    pub purpose: String,
    pub raw_csv_row: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Categorization {
    pub transaction: TransactionId,
    pub category: Category,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{categorization, grocery_purchase};

    #[test]
    fn transaction_survives_jsonl_round_trip() {
        let transaction = grocery_purchase();
        let line = serde_json::to_string(&transaction).unwrap();
        assert!(!line.contains('\n'));
        let parsed: Transaction = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, transaction);
    }

    #[test]
    fn categorization_serializes_to_flat_json_line() {
        let categorization = categorization("3f9a1c", "groceries");
        let line = serde_json::to_string(&categorization).unwrap();
        assert_eq!(line, r#"{"transaction":"3f9a1c","category":"groceries"}"#);
        let parsed: Categorization = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, categorization);
    }
}

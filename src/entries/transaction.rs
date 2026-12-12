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

    fn grocery_purchase() -> Transaction {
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

    #[test]
    fn transaction_survives_a_jsonl_round_trip() {
        let transaction = grocery_purchase();
        let line = serde_json::to_string(&transaction).unwrap();
        assert!(!line.contains('\n'));
        let parsed: Transaction = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, transaction);
    }

    #[test]
    fn categorization_serializes_to_one_flat_json_line() {
        let categorization = Categorization {
            transaction: grocery_purchase().id,
            category: Category("groceries".to_string()),
        };
        let line = serde_json::to_string(&categorization).unwrap();
        assert_eq!(line, r#"{"transaction":"3f9a1c","category":"groceries"}"#);
        let parsed: Categorization = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, categorization);
    }
}

use std::fmt::{self, Display};

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::errors::KakeboError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct TransactionId(pub String);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct AccountId(pub String);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(transparent)]
pub struct Category(pub String);

const SUBCATEGORY_SEPARATOR: char = '/';
const MAX_CATEGORY_LEVELS: usize = 2;

impl Category {
    pub fn parse(name: &str) -> Result<Self, KakeboError> {
        let levels: Vec<&str> = name.split(SUBCATEGORY_SEPARATOR).map(str::trim).collect();
        let is_valid =
            levels.len() <= MAX_CATEGORY_LEVELS && levels.iter().all(|level| !level.is_empty());
        if !is_valid {
            return Err(KakeboError::InvalidArgument(format!(
                "\"{name}\" is neither \"category\" nor \"category/subcategory\""
            )));
        }
        Ok(Self(levels.join(&SUBCATEGORY_SEPARATOR.to_string())))
    }

    pub fn parent(&self) -> Option<Category> {
        self.0
            .split_once(SUBCATEGORY_SEPARATOR)
            .map(|(parent, _)| Category(parent.to_string()))
    }

    pub fn name_within_parent(&self) -> &str {
        match self.0.split_once(SUBCATEGORY_SEPARATOR) {
            Some((_, subcategory)) => subcategory,
            None => &self.0,
        }
    }

    pub fn subcategory(&self, name: &str) -> Result<Category, KakeboError> {
        Category::parse(&format!("{}{SUBCATEGORY_SEPARATOR}{name}", self.0))
    }
}

pub fn top_level_categories(categories: &[Category]) -> Vec<Category> {
    categories
        .iter()
        .filter(|category| category.parent().is_none())
        .cloned()
        .collect()
}

pub fn subcategories_of(categories: &[Category], parent: &Category) -> Vec<Category> {
    categories
        .iter()
        .filter(|category| category.parent().as_ref() == Some(parent))
        .cloned()
        .collect()
}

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
    fn category_and_subcategory_names_parsed_and_trimmed() {
        assert_eq!(
            Category::parse(" groceries ").unwrap(),
            category("groceries")
        );
        assert_eq!(
            Category::parse("groceries / sweets").unwrap(),
            category("groceries/sweets")
        );
    }

    #[test]
    fn empty_or_third_level_category_rejected() {
        for invalid in [
            "",
            " ",
            "groceries/",
            "/sweets",
            "groceries/sweets/chocolate",
        ] {
            assert!(matches!(
                Category::parse(invalid),
                Err(KakeboError::InvalidArgument(_))
            ));
        }
    }

    #[test]
    fn subcategory_knows_parent_and_own_name() {
        let sweets = category("groceries").subcategory("sweets").unwrap();
        assert_eq!(sweets, category("groceries/sweets"));
        assert_eq!(sweets.parent(), Some(category("groceries")));
        assert_eq!(sweets.name_within_parent(), "sweets");
        assert_eq!(category("groceries").parent(), None);
    }

    #[test]
    fn subcategory_of_subcategory_rejected() {
        assert!(category("groceries/sweets")
            .subcategory("chocolate")
            .is_err());
    }

    #[test]
    fn categories_grouped_by_level() {
        let categories = [
            category("groceries"),
            category("groceries/sweets"),
            category("restaurant"),
            category("groceries/vegetables"),
        ];
        assert_eq!(
            top_level_categories(&categories),
            [category("groceries"), category("restaurant")]
        );
        assert_eq!(
            subcategories_of(&categories, &category("groceries")),
            [
                category("groceries/sweets"),
                category("groceries/vegetables")
            ]
        );
        assert!(subcategories_of(&categories, &category("restaurant")).is_empty());
    }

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

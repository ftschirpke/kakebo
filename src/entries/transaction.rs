use std::fmt::{self, Display};

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::group_payment::{GroupPaymentId, PersonId};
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
    pub fn assigned(self, assignment: Assignment, note: Option<String>) -> Transaction {
        Transaction {
            bank: self,
            assignment,
            note,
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
pub struct RepaidGroupPayments {
    pub person: PersonId,
    pub group_payments: Vec<GroupPaymentId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Assignment {
    Category(Category),
    GroupPayment(GroupPaymentId),
    Repayment(RepaidGroupPayments),
    Transfer {},
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Transaction {
    #[serde(flatten)]
    pub bank: BankTransaction,
    #[serde(flatten)]
    pub assignment: Assignment,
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
        let transaction = undecided_grocery_purchase().assigned(
            Assignment::Category(category("groceries")),
            Some("Geburtstagskuchen".to_string()),
        );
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

    const STORED_BANK_FIELDS: &str = concat!(
        r#"{"id":"3f9a1c","account":"giro","booking_date":"2026-12-11","amount":"-42.50","#,
        r#""counterparty":"REWE Markt GmbH","purpose":"Kartenzahlung\n11.12. 18:03","#,
        r#""raw_csv_row":"2026-12-11;REWE Markt GmbH;-42,50","#,
    );

    #[test]
    fn stored_line_with_category_still_read() {
        let line = format!(r#"{STORED_BANK_FIELDS}"category":"groceries"}}"#);

        let parsed: Transaction = serde_json::from_str(&line).unwrap();

        assert_eq!(parsed, grocery_purchase());
        assert_eq!(serde_json::to_string(&parsed).unwrap(), line);
    }

    #[test]
    fn group_payment_and_repayment_take_place_of_category() {
        let paid_for_group = undecided_grocery_purchase().assigned(
            Assignment::GroupPayment(GroupPaymentId("2026-3".to_string())),
            None,
        );
        let repaid = undecided_grocery_purchase().assigned(
            Assignment::Repayment(RepaidGroupPayments {
                person: PersonId(4),
                group_payments: vec![GroupPaymentId("2026-3".to_string())],
            }),
            Some("Danke".to_string()),
        );
        let transfer = undecided_grocery_purchase().assigned(Assignment::Transfer {}, None);
        let expected_endings = [
            (&transfer, r#""transfer":{}}"#),
            (&paid_for_group, r#""group_payment":"2026-3"}"#),
            (
                &repaid,
                r#""repayment":{"person":4,"group_payments":["2026-3"]},"note":"Danke"}"#,
            ),
        ];

        for (transaction, expected_ending) in expected_endings {
            let line = serde_json::to_string(transaction).unwrap();
            assert_eq!(line, format!("{STORED_BANK_FIELDS}{expected_ending}"));
            assert_eq!(
                &serde_json::from_str::<Transaction>(&line).unwrap(),
                transaction
            );
        }
    }

    #[test]
    fn bank_transaction_displayed_on_two_lines() {
        assert_eq!(
            undecided_grocery_purchase().to_string(),
            "2026-12-11  -42.50  REWE Markt GmbH\nKartenzahlung\n11.12. 18:03"
        );
    }
}

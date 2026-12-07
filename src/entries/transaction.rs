use jiff::civil::DateTime;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::types::Id;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Category {
    GroupRelated { group_id: Id },
    AccountTransfer { other_account_id: Id },
    Other { category_id: Id },
}

// Groceries,
// Canteen,
// FamilyFriends,
// Hobby,
// Restaurant,
// Entertainment,
// HomeHousehold,

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Regularity {
    Single,
    Monthly,
    Yearly,
    Irregular,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TransactionInfo {
    pub category: Category,
    pub description: String,
    pub date: DateTime,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Transaction {
    pub account_id: Id,
    pub info: TransactionInfo,
    pub amount: Decimal,
    pub regularity: Regularity,
}

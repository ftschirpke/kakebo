use jiff::civil::DateTime;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::types::Id;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Category {
    Groceries,
    FamilyFriends,
    Hobby,
    Restaurant,
    Entertainment,
    HomeHousehold,
    GroupRelated { group_id: Id },
    AccountTransfer { other_account_id: Id },
    Other(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroupPaymentInfo {
    pub category: Category,
    pub description: String,
    pub date: DateTime,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroupPaymentPart {
    pub index: usize,
    pub info: GroupPaymentInfo,
    pub person: Id,
    pub paid: Option<Decimal>,
    pub to_pay: Decimal,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GroupPayment {
    pub info: GroupPaymentInfo,
    raw_user_amount: Decimal,
    pub people: Vec<Id>,
    raw_amounts: Vec<Decimal>,
    total_amount: Decimal,
    pub paid_amounts: Vec<Option<Decimal>>,
}

impl GroupPayment {
    pub fn raw_total(&self) -> Decimal {
        self.raw_amounts.iter().sum::<Decimal>() + self.raw_user_amount
    }

    fn true_amount(&self, raw_amount: Decimal) -> Decimal {
        let true_amount_unscaled = raw_amount * self.total_amount / self.raw_total();
        true_amount_unscaled.round_dp(2)
    }

    pub fn true_user_amount(&self) -> Decimal {
        self.true_amount(self.raw_user_amount)
    }

    pub fn true_amounts(&self) -> Vec<Decimal> {
        self.raw_amounts
            .iter()
            .map(|&raw_amount| self.true_amount(raw_amount))
            .collect()
    }

    pub fn parts(&self) -> impl Iterator<Item = GroupPaymentPart> + use<'_> {
        self.people
            .iter()
            .zip(self.true_amounts())
            .zip(&self.paid_amounts)
            .enumerate()
            .map(|(i, ((person, to_pay), paid))| GroupPaymentPart {
                index: i,
                info: self.info.clone(),
                person: *person,
                paid: *paid,
                to_pay,
            })
    }
}

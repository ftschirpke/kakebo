use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::transaction::{Category, TransactionId};

const CENT_DECIMAL_PLACES: u32 = 2;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(transparent)]
pub struct PersonId(pub u32);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Person {
    pub id: PersonId,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
pub struct GroupPaymentId(pub String);

impl GroupPaymentId {
    pub fn in_year(year: i16, position_in_year: usize) -> Self {
        Self(format!("{year:04}-{position_in_year}"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Share {
    pub person: PersonId,
    pub raw_amount: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroupPayment {
    pub id: GroupPaymentId,
    pub date: Date,
    pub description: String,
    pub category: Category,
    pub total_amount: Decimal,
    pub raw_user_amount: Decimal,
    pub shares: Vec<Share>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v1_export_line: Option<String>,
}

impl GroupPayment {
    pub fn raw_total(&self) -> Decimal {
        let raw_share_total: Decimal = self.shares.iter().map(|share| share.raw_amount).sum();
        raw_share_total + self.raw_user_amount
    }

    fn true_amount(&self, raw_amount: Decimal) -> Decimal {
        let raw_total = self.raw_total();
        if raw_total.is_zero() {
            return Decimal::ZERO;
        }
        (raw_amount * self.total_amount / raw_total).round_dp(CENT_DECIMAL_PLACES)
    }

    pub fn true_user_amount(&self) -> Decimal {
        self.true_amount(self.raw_user_amount)
    }

    pub fn user_part_of(&self, paid_amount: Decimal) -> Decimal {
        let raw_total = self.raw_total();
        if raw_total.is_zero() {
            return paid_amount;
        }
        (paid_amount * self.raw_user_amount / raw_total).round_dp(CENT_DECIMAL_PLACES)
    }

    pub fn true_share_of(&self, person: PersonId) -> Decimal {
        self.true_share_amounts()
            .into_iter()
            .filter(|(sharing, _)| *sharing == person)
            .map(|(_, true_amount)| true_amount)
            .sum()
    }

    pub fn true_share_amounts(&self) -> Vec<(PersonId, Decimal)> {
        self.shares
            .iter()
            .map(|share| (share.person, self.true_amount(share.raw_amount)))
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SettledAmount {
    pub group_payment: GroupPaymentId,
    pub amount: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Repayment {
    pub date: Date,
    pub person: PersonId,
    pub amount: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transaction: Option<TransactionId>,
    pub settled: Vec<SettledAmount>,
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;
    use crate::test_support::category;

    fn amount(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    fn dinner_with_tip() -> GroupPayment {
        GroupPayment {
            id: GroupPaymentId::in_year(2024, 1),
            date: Date::constant(2024, 6, 22),
            description: "Dinner".to_string(),
            category: category("restaurant"),
            total_amount: amount("95.8"),
            raw_user_amount: amount("17.4"),
            shares: ["7", "7", "10.22", "13.2", "4", "14", "10"]
                .iter()
                .zip(1..)
                .map(|(raw_amount, person)| Share {
                    person: PersonId(person),
                    raw_amount: amount(raw_amount),
                })
                .collect(),
            v1_export_line: None,
        }
    }

    #[test]
    fn shares_scaled_to_total_including_tip() {
        let true_amounts: Vec<Decimal> = dinner_with_tip()
            .true_share_amounts()
            .into_iter()
            .map(|(_, true_amount)| true_amount)
            .collect();

        let expected = ["8.10", "8.10", "11.82", "15.27", "4.63", "16.19", "11.57"];
        assert_eq!(true_amounts, expected.map(amount));
        assert_eq!(dinner_with_tip().true_user_amount(), amount("20.13"));
    }

    #[test]
    fn user_part_of_bank_amount_follows_raw_amounts() {
        assert_eq!(
            dinner_with_tip().user_part_of(amount("-95.8")),
            amount("-20.13")
        );
        assert_eq!(
            dinner_with_tip().true_share_of(PersonId(3)),
            amount("11.82")
        );
        assert_eq!(dinner_with_tip().true_share_of(PersonId(9)), Decimal::ZERO);
    }

    #[test]
    fn stored_lines_of_current_vault_still_read() {
        let payment_line = concat!(
            r#"{"id":"2024-1","date":"2024-06-22","description":"Dinner","#,
            r#""category":"Restaurant","total_amount":"40","raw_user_amount":"17.4","#,
            r#""shares":[{"person":1,"raw_amount":"7"}],"v1_export_line":"{}"}"#,
        );
        let repayment_line = concat!(
            r#"{"date":"2024-06-22","person":1,"amount":"8.14","#,
            r#""settled":[{"group_payment":"2024-1","amount":"8.14"}]}"#,
        );

        let payment: GroupPayment = serde_json::from_str(payment_line).unwrap();
        let repayment: Repayment = serde_json::from_str(repayment_line).unwrap();
        let person: Person = serde_json::from_str(r#"{"id":1,"name":"Linh"}"#).unwrap();

        assert_eq!(serde_json::to_string(&payment).unwrap(), payment_line);
        assert_eq!(serde_json::to_string(&repayment).unwrap(), repayment_line);
        assert_eq!(person.id, PersonId(1));
    }

    #[test]
    fn payment_without_raw_amounts_has_zero_shares() {
        let empty = GroupPayment {
            raw_user_amount: Decimal::ZERO,
            shares: Vec::new(),
            ..dinner_with_tip()
        };

        assert_eq!(empty.true_user_amount(), Decimal::ZERO);
    }

    #[test]
    fn group_payment_survives_json_line() {
        let line = serde_json::to_string(&dinner_with_tip()).unwrap();

        assert!(!line.contains('\n'));
        assert_eq!(
            serde_json::from_str::<GroupPayment>(&line).unwrap(),
            dinner_with_tip()
        );
    }
}

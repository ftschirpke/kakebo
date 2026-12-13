use std::collections::HashSet;

use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::{
    entries::{
        group_payment::{GroupPayment, GroupPaymentId, PersonId, Repayment, SettledAmount},
        transaction::{Assignment, BankTransaction, Transaction},
    },
    errors::KakeboError,
    file_management::FileManager,
    vault::Vault,
};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct StoredLinks {
    pub paid: HashSet<GroupPaymentId>,
    pub repaid: HashSet<(PersonId, GroupPaymentId)>,
}

impl StoredLinks {
    fn add(&mut self, transaction: &Transaction) {
        match &transaction.assignment {
            Assignment::Category(_) | Assignment::Transfer {} => {}
            Assignment::GroupPayment(payment) => {
                self.paid.insert(payment.clone());
            }
            Assignment::Repayment(repaid) => {
                let linked = repaid.group_payments.iter().cloned();
                self.repaid
                    .extend(linked.map(|payment| (repaid.person, payment)));
            }
        }
    }
}

pub fn stored_links(manager: &mut FileManager, vault: &Vault) -> Result<StoredLinks, KakeboError> {
    let mut links = StoredLinks::default();
    for month in vault.months_with_transactions_newest_first()? {
        let month_file = vault.transactions_of_month(month);
        for transaction in manager.records::<Transaction>(&month_file)? {
            links.add(transaction);
        }
    }
    Ok(links)
}

pub fn all_group_payments(
    manager: &mut FileManager,
    vault: &Vault,
) -> Result<Vec<GroupPayment>, KakeboError> {
    let mut payments = Vec::new();
    for year_file in vault.group_payment_files()? {
        payments.extend_from_slice(manager.records::<GroupPayment>(&year_file)?);
    }
    Ok(payments)
}

pub fn all_repayments(
    manager: &mut FileManager,
    vault: &Vault,
) -> Result<Vec<Repayment>, KakeboError> {
    let mut repayments = Vec::new();
    for year_file in vault.repayment_files()? {
        repayments.extend_from_slice(manager.records::<Repayment>(&year_file)?);
    }
    Ok(repayments)
}

fn seconds_between(date: Date, other: Date) -> i64 {
    date.duration_until(other).as_secs().abs()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentCandidate {
    pub payment: GroupPayment,
    pub is_linked: bool,
    pub has_paid_amount: bool,
}

impl PaymentCandidate {
    pub fn is_likely_match(&self) -> bool {
        !self.is_linked && self.has_paid_amount
    }
}

pub fn candidates_likeliest_first(
    transaction: &BankTransaction,
    payments: &[GroupPayment],
    links: &StoredLinks,
) -> Vec<PaymentCandidate> {
    let mut candidates: Vec<PaymentCandidate> = payments
        .iter()
        .map(|payment| PaymentCandidate {
            payment: payment.clone(),
            is_linked: links.paid.contains(&payment.id),
            has_paid_amount: payment.total_amount == -transaction.amount,
        })
        .collect();
    candidates.sort_by_key(|candidate| {
        (
            candidate.is_linked,
            !candidate.has_paid_amount,
            seconds_between(candidate.payment.date, transaction.booking_date),
        )
    });
    candidates
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareOfPerson {
    pub payment: GroupPaymentId,
    pub date: Date,
    pub description: String,
    pub open: Decimal,
    pub repaid_without_transaction: Decimal,
}

fn settled_for(
    repayments: &[&Repayment],
    payment: &GroupPaymentId,
    counts: impl Fn(&Repayment) -> bool,
) -> Decimal {
    repayments
        .iter()
        .filter(|repayment| counts(repayment))
        .flat_map(|repayment| &repayment.settled)
        .filter(|settled| settled.group_payment == *payment)
        .map(|settled| settled.amount)
        .sum()
}

pub fn unsettled_shares_open_first(
    person: PersonId,
    near: Date,
    payments: &[GroupPayment],
    repayments: &[Repayment],
    links: &StoredLinks,
) -> Vec<ShareOfPerson> {
    let of_person: Vec<&Repayment> = repayments
        .iter()
        .filter(|repayment| repayment.person == person)
        .collect();
    let mut shares = Vec::new();
    for payment in payments {
        let true_share = payment.true_share_of(person);
        let repaid = settled_for(&of_person, &payment.id, |_| true);
        let is_linked_to_transaction = links.repaid.contains(&(person, payment.id.clone()));
        let repaid_without_transaction = if is_linked_to_transaction {
            Decimal::ZERO
        } else {
            settled_for(&of_person, &payment.id, |repayment| {
                repayment.transaction.is_none()
            })
        };
        let open = (true_share - repaid).max(Decimal::ZERO);
        if open.is_zero() && repaid_without_transaction.is_zero() {
            continue;
        }
        shares.push(ShareOfPerson {
            payment: payment.id.clone(),
            date: payment.date,
            description: payment.description.clone(),
            open,
            repaid_without_transaction,
        });
    }
    shares.sort_by_key(|share| (share.open.is_zero(), seconds_between(share.date, near)));
    shares
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepaymentSplit {
    pub recorded_before: Decimal,
    pub settled: Vec<SettledAmount>,
    pub credit: Decimal,
}

impl RepaymentSplit {
    pub fn of(received: Decimal, covered_shares: &[ShareOfPerson]) -> Self {
        let mut oldest_first = covered_shares.to_vec();
        oldest_first.sort_by_key(|share| share.date);
        let mut remaining = received;
        let mut recorded_before = Decimal::ZERO;
        for share in &oldest_first {
            let recorded = share.repaid_without_transaction.min(remaining);
            recorded_before += recorded;
            remaining -= recorded;
        }
        let mut settled = Vec::new();
        for share in &oldest_first {
            let amount = share.open.min(remaining);
            if amount > Decimal::ZERO {
                remaining -= amount;
                settled.push(SettledAmount {
                    group_payment: share.payment.clone(),
                    amount,
                });
            }
        }
        Self {
            recorded_before,
            settled,
            credit: remaining,
        }
    }

    pub fn newly_received(&self) -> Decimal {
        let newly_settled: Decimal = self.settled.iter().map(|settled| settled.amount).sum();
        newly_settled + self.credit
    }

    pub fn new_repayment(
        &self,
        transaction: &BankTransaction,
        person: PersonId,
    ) -> Option<Repayment> {
        let newly_received = self.newly_received();
        (newly_received > Decimal::ZERO).then(|| Repayment {
            date: transaction.booking_date,
            person,
            amount: newly_received,
            transaction: Some(transaction.id.clone()),
            settled: self.settled.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        entries::{
            group_payment::Share,
            transaction::{RepaidGroupPayments, TransactionId},
        },
        group_payments::test_support::amount,
        test_support::{bank_transaction, category},
    };

    const LINH: PersonId = PersonId(1);
    const JUNE_22: Date = Date::constant(2024, 6, 22);
    const JULY_1: Date = Date::constant(2024, 7, 1);

    fn payment_id(position_in_year: usize) -> GroupPaymentId {
        GroupPaymentId::in_year(2024, position_in_year)
    }

    fn payment(position_in_year: usize, date: Date, total: &str) -> GroupPayment {
        GroupPayment {
            id: payment_id(position_in_year),
            date,
            description: format!("Dinner {position_in_year}"),
            category: category("Restaurant"),
            total_amount: amount(total),
            raw_user_amount: amount(total) / Decimal::TWO,
            shares: vec![Share {
                person: LINH,
                raw_amount: amount(total) / Decimal::TWO,
            }],
            v1_export_line: None,
        }
    }

    fn repayment(
        position_in_year: usize,
        repaid: &str,
        transaction: Option<TransactionId>,
    ) -> Repayment {
        Repayment {
            date: JUNE_22,
            person: LINH,
            amount: amount(repaid),
            transaction,
            settled: vec![SettledAmount {
                group_payment: payment_id(position_in_year),
                amount: amount(repaid),
            }],
        }
    }

    fn with_amount(bank_amount: &str) -> BankTransaction {
        let mut transaction = bank_transaction("a1", JULY_1, "Linh");
        transaction.amount = amount(bank_amount);
        transaction
    }

    fn share(position_in_year: usize, day: i8, open: &str, repaid_before: &str) -> ShareOfPerson {
        ShareOfPerson {
            payment: payment_id(position_in_year),
            date: Date::constant(2024, 6, day),
            description: format!("Dinner {position_in_year}"),
            open: amount(open),
            repaid_without_transaction: amount(repaid_before),
        }
    }

    fn settled(position_in_year: usize, settled_amount: &str) -> SettledAmount {
        SettledAmount {
            group_payment: payment_id(position_in_year),
            amount: amount(settled_amount),
        }
    }

    #[test]
    fn links_collected_from_stored_transactions() {
        let mut links = StoredLinks::default();
        let repaid = RepaidGroupPayments {
            person: LINH,
            group_payments: vec![payment_id(2), payment_id(3)],
        };

        links.add(&with_amount("-40").assigned(Assignment::GroupPayment(payment_id(1)), None));
        links.add(&with_amount("30").assigned(Assignment::Repayment(repaid), None));
        links.add(&with_amount("-5").assigned(Assignment::Category(category("Bakery")), None));

        assert_eq!(links.paid, HashSet::from([payment_id(1)]));
        assert_eq!(
            links.repaid,
            HashSet::from([(LINH, payment_id(2)), (LINH, payment_id(3))])
        );
    }

    #[test]
    fn unlinked_payment_with_paid_amount_and_nearest_date_comes_first() {
        let payments = [
            payment(1, Date::constant(2024, 6, 29), "55"),
            payment(2, Date::constant(2024, 3, 1), "40"),
            payment(3, JUNE_22, "40"),
            payment(4, Date::constant(2024, 6, 30), "40"),
        ];
        let links = StoredLinks {
            paid: HashSet::from([payment_id(4)]),
            ..StoredLinks::default()
        };

        let candidates = candidates_likeliest_first(&with_amount("-40"), &payments, &links);

        let order: Vec<&GroupPaymentId> = candidates
            .iter()
            .map(|candidate| &candidate.payment.id)
            .collect();
        assert_eq!(
            order,
            [
                &payment_id(3),
                &payment_id(2),
                &payment_id(1),
                &payment_id(4)
            ]
        );
        let likely: Vec<bool> = candidates
            .iter()
            .map(PaymentCandidate::is_likely_match)
            .collect();
        assert_eq!(likely, [true, true, false, false]);
    }

    #[test]
    fn shares_of_person_show_open_and_unlinked_repaid_amounts() {
        let payments = [
            payment(1, Date::constant(2024, 6, 1), "40"),
            payment(2, Date::constant(2024, 6, 10), "40"),
            payment(3, Date::constant(2024, 6, 20), "40"),
            payment(4, Date::constant(2024, 6, 25), "40"),
            payment(5, Date::constant(2024, 6, 28), "40"),
        ];
        let from_transaction = Some(TransactionId("b7".to_string()));
        let repayments = [
            repayment(1, "20", None),
            repayment(2, "5", None),
            repayment(3, "20", from_transaction),
            repayment(4, "20", None),
            Repayment {
                person: PersonId(2),
                ..repayment(5, "20", None)
            },
        ];
        let links = StoredLinks {
            repaid: HashSet::from([(LINH, payment_id(4))]),
            ..StoredLinks::default()
        };

        let shares = unsettled_shares_open_first(LINH, JULY_1, &payments, &repayments, &links);

        assert_eq!(
            shares,
            [
                share(5, 28, "20", "0"),
                share(2, 10, "15", "5"),
                share(1, 1, "0", "20"),
            ]
        );
    }

    #[test]
    fn transfer_for_repayment_recorded_before_adds_no_repayment() {
        let split = RepaymentSplit::of(amount("20"), &[share(1, 1, "0", "20")]);

        assert_eq!(split.recorded_before, amount("20"));
        assert_eq!(split.new_repayment(&with_amount("20"), LINH), None);
    }

    #[test]
    fn transfer_spread_over_open_shares_oldest_first() {
        let covered = [share(2, 10, "30", "0"), share(1, 1, "20", "0")];

        let split = RepaymentSplit::of(amount("35"), &covered);

        assert_eq!(split.settled, [settled(1, "20"), settled(2, "15")]);
        assert_eq!(split.credit, Decimal::ZERO);
        assert_eq!(
            split.new_repayment(&with_amount("35"), LINH),
            Some(Repayment {
                date: JULY_1,
                person: LINH,
                amount: amount("35"),
                transaction: Some(TransactionId("a1".to_string())),
                settled: vec![settled(1, "20"), settled(2, "15")],
            })
        );
    }

    #[test]
    fn transfer_partly_recorded_before_settles_rest_and_keeps_credit() {
        let covered = [share(1, 1, "0", "30"), share(2, 10, "20", "0")];

        let split = RepaymentSplit::of(amount("60"), &covered);

        assert_eq!(split.recorded_before, amount("30"));
        assert_eq!(split.settled, [settled(2, "20")]);
        assert_eq!(split.credit, amount("10"));
        assert_eq!(split.newly_received(), amount("30"));
    }

    #[test]
    fn transfer_without_covered_share_is_credit() {
        let split = RepaymentSplit::of(amount("12.50"), &[]);

        assert_eq!(split.newly_received(), amount("12.50"));
        assert!(split.settled.is_empty());
    }
}

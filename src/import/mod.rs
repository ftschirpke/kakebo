use std::path::Path;

use sha2::{Digest, Sha256};

use crate::{
    entries::{
        group_payment::{GroupPayment, GroupPaymentId, Person, PersonId, Repayment},
        transaction::{
            rejected_split, AccountId, Assignment, BankTransaction, Category, Decision, Part,
            RepaidGroupPayments, Transaction, TransactionId,
        },
    },
    errors::KakeboError,
    file_management::FileManager,
    group_payments::{
        self,
        links::{
            all_group_payments, all_repayments, stored_links, unsettled_shares_open_first,
            RepaymentSplit, StoredLinks,
        },
        ChosenGroupPayment,
    },
    vault::Vault,
};

pub mod account_csv;
pub mod account_format;
pub mod prompt;
pub mod suggestion;

use suggestion::{
    choice_to_remember, is_transfer_suggested, suggested_category, Remembered, RememberedChoice,
};

const TRANSACTION_ID_BYTES: usize = 8;
const HASHED_FIELD_SEPARATOR: [u8; 1] = [0];

pub fn transaction_id(
    account: &AccountId,
    raw_csv_row: &str,
    earlier_identical_rows: usize,
) -> TransactionId {
    let mut hasher = Sha256::new();
    hasher.update(account.0.as_bytes());
    hasher.update(HASHED_FIELD_SEPARATOR);
    hasher.update(raw_csv_row.as_bytes());
    hasher.update(HASHED_FIELD_SEPARATOR);
    hasher.update(earlier_identical_rows.to_string().as_bytes());
    let id = hasher
        .finalize()
        .iter()
        .take(TRANSACTION_ID_BYTES)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    TransactionId(id)
}

pub struct Row<'data> {
    pub transaction: &'data BankTransaction,
    pub categories: &'data [Category],
    pub suggestion: Option<&'data Category>,
    pub is_transfer_suggested: bool,
    pub people: &'data [Person],
    pub group_payments: &'data [GroupPayment],
    pub repayments: &'data [Repayment],
    pub links: &'data StoredLinks,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Categorized(Decision),
    PaidForGroupPayment(GroupPaymentId),
    PaidForNewGroupPayment(ChosenGroupPayment),
    RepaidBy {
        person: PersonId,
        covered: Vec<GroupPaymentId>,
    },
    TransferBetweenOwnAccounts,
    SkippedForNow,
    Stopped,
}

pub trait Decider {
    fn decide(&mut self, row: &Row) -> Result<Outcome, KakeboError>;
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DecidedRows {
    pub stored: usize,
    pub skipped: usize,
}

pub fn not_yet_stored_oldest_first(
    manager: &mut FileManager,
    vault: &Vault,
    parsed: Vec<BankTransaction>,
) -> Result<Vec<BankTransaction>, KakeboError> {
    let mut not_yet_stored = Vec::new();
    for transaction in parsed {
        let month_file = vault.transactions_of_month(transaction.booking_date);
        let is_stored = manager
            .records::<Transaction>(&month_file)?
            .iter()
            .any(|stored| stored.bank.id == transaction.id);
        if !is_stored {
            not_yet_stored.push(transaction);
        }
    }
    not_yet_stored.sort_by_key(|transaction| transaction.booking_date);
    Ok(not_yet_stored)
}

pub fn add_category_with_parent(
    manager: &mut FileManager,
    categories_path: &Path,
    category: &Category,
) -> Result<(), KakeboError> {
    let known = manager.records::<Category>(categories_path)?.to_vec();
    let with_parent = category.parent().into_iter().chain([category.clone()]);
    for unknown in with_parent.filter(|category| !known.contains(category)) {
        manager.append(categories_path, unknown)?;
    }
    Ok(())
}

fn remember(
    manager: &mut FileManager,
    vault: &Vault,
    remembered: &[RememberedChoice],
    counterparty: &str,
    chosen: Remembered,
) -> Result<(), KakeboError> {
    if let Some(new_choice) = choice_to_remember(remembered, counterparty, chosen) {
        manager.append(&vault.remembered_choices, new_choice)?;
    }
    Ok(())
}

fn categorized(
    manager: &mut FileManager,
    vault: &Vault,
    remembered: &[RememberedChoice],
    transaction: &BankTransaction,
    decision: Decision,
) -> Result<Decided, KakeboError> {
    let rejection = rejected_split(&decision.category, transaction.amount, &decision.parts);
    if let Some(rejection) = rejection {
        return Err(KakeboError::InvalidArgument(rejection));
    }
    let chosen = Remembered::Category(decision.category.clone());
    remember(
        manager,
        vault,
        remembered,
        &transaction.counterparty,
        chosen,
    )?;
    add_category_with_parent(manager, &vault.categories, &decision.category)?;
    for part in &decision.parts {
        add_category_with_parent(manager, &vault.categories, &part.category)?;
    }
    Ok(Decided {
        assignment: Assignment::Category(decision.category),
        parts: decision.parts,
        note: decision.note,
    })
}

struct Decided {
    assignment: Assignment,
    parts: Vec<Part>,
    note: Option<String>,
}

impl Decided {
    fn unsplit(assignment: Assignment) -> Self {
        Self {
            assignment,
            parts: Vec::new(),
            note: None,
        }
    }
}

fn repaid(
    manager: &mut FileManager,
    vault: &Vault,
    row: &Row,
    person: PersonId,
    covered: Vec<GroupPaymentId>,
) -> Result<Assignment, KakeboError> {
    let received_on = row.transaction.booking_date;
    let mut covered_shares = unsettled_shares_open_first(
        person,
        received_on,
        row.group_payments,
        row.repayments,
        row.links,
    );
    covered_shares.retain(|share| covered.contains(&share.payment));
    let split = RepaymentSplit::of(row.transaction.amount, &covered_shares);
    if let Some(repayment) = split.new_repayment(row.transaction, person) {
        manager.append(&vault.repayments_of_year(received_on), repayment)?;
    }
    Ok(Assignment::Repayment(RepaidGroupPayments {
        person,
        group_payments: covered,
    }))
}

fn known_group_payment(row: &Row, payment: GroupPaymentId) -> Result<Assignment, KakeboError> {
    let is_known = row.group_payments.iter().any(|known| known.id == payment);
    if !is_known {
        return Err(KakeboError::InvalidArgument(format!(
            "group payment {} does not exist",
            payment.0
        )));
    }
    Ok(Assignment::GroupPayment(payment))
}

pub fn store_until_decider_stops(
    manager: &mut FileManager,
    vault: &Vault,
    undecided: Vec<BankTransaction>,
    decider: &mut impl Decider,
) -> Result<DecidedRows, KakeboError> {
    let mut decided = DecidedRows::default();
    for transaction in undecided {
        let categories = manager.records::<Category>(&vault.categories)?.to_vec();
        let remembered = manager
            .records::<RememberedChoice>(&vault.remembered_choices)?
            .to_vec();
        let people = manager.records::<Person>(&vault.people)?.to_vec();
        let group_payments = all_group_payments(manager, vault)?;
        let repayments = all_repayments(manager, vault)?;
        let links = stored_links(manager, vault)?;
        let row = Row {
            transaction: &transaction,
            categories: &categories,
            suggestion: suggested_category(&remembered, &transaction.counterparty),
            is_transfer_suggested: is_transfer_suggested(&remembered, &transaction.counterparty),
            people: &people,
            group_payments: &group_payments,
            repayments: &repayments,
            links: &links,
        };
        let row_decision = match decider.decide(&row)? {
            Outcome::Stopped => break,
            Outcome::SkippedForNow => {
                decided.skipped += 1;
                continue;
            }
            Outcome::Categorized(decision) => {
                categorized(manager, vault, &remembered, &transaction, decision)?
            }
            Outcome::TransferBetweenOwnAccounts => {
                let counterparty = &transaction.counterparty;
                let chosen = Remembered::Transfer {};
                remember(manager, vault, &remembered, counterparty, chosen)?;
                Decided::unsplit(Assignment::Transfer {})
            }
            Outcome::PaidForGroupPayment(payment) => {
                Decided::unsplit(known_group_payment(&row, payment)?)
            }
            Outcome::PaidForNewGroupPayment(chosen) => {
                let payment = group_payments::add_unsaved(manager, vault, chosen, None)?;
                Decided::unsplit(Assignment::GroupPayment(payment.id))
            }
            Outcome::RepaidBy { person, covered } => {
                Decided::unsplit(repaid(manager, vault, &row, person, covered)?)
            }
        };
        let month_file = vault.transactions_of_month(transaction.booking_date);
        let stored = Transaction {
            parts: row_decision.parts,
            ..transaction.assigned(row_decision.assignment, row_decision.note)
        };
        manager.append(&month_file, stored)?;
        manager.save_all()?;
        decided.stored += 1;
    }
    Ok(decided)
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, path::PathBuf};

    use jiff::civil::Date;
    use rust_decimal::Decimal;

    use super::*;
    use crate::{
        entries::group_payment::SettledAmount,
        file_management::CacheLimits,
        group_payments::{test_support::amount, ChosenPerson, ChosenShare},
        test_support::{
            bank_transaction, category, grocery_purchase, undecided_grocery_purchase, TestDirectory,
        },
    };

    struct ScriptedDecider {
        remaining_outcomes: VecDeque<Outcome>,
        offered_categories: Vec<Vec<Category>>,
        offered_suggestions: Vec<Option<Category>>,
    }

    fn categorized_as(name: &str) -> Outcome {
        Outcome::Categorized(Decision {
            category: category(name),
            parts: Vec::new(),
            note: None,
        })
    }

    fn groceries_split_into(parts: &[(&str, i64)]) -> Outcome {
        Outcome::Categorized(Decision {
            category: category("groceries"),
            parts: parts
                .iter()
                .map(|(subcategory, amount_in_cents)| Part {
                    category: category(subcategory),
                    amount: Decimal::new(*amount_in_cents, 2),
                })
                .collect(),
            note: None,
        })
    }

    #[test]
    fn split_stored_with_parts_and_new_subcategories() {
        let directory = TestDirectory::new("import-split");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let split = groceries_split_into(&[("groceries/fruit", -1240), ("groceries/sweets", -610)]);
        let mut decider = ScriptedDecider::deciding(vec![split]);

        store_until_decider_stops(&mut manager, &vault, vec![coffee()], &mut decider).unwrap();

        let stored = manager
            .records::<Transaction>(&december_file(&vault))
            .unwrap()[0]
            .clone();
        assert_eq!(
            stored.assignment,
            Assignment::Category(category("groceries"))
        );
        assert_eq!(stored.parts.len(), 2);
        assert_eq!(stored.parts[0].category, category("groceries/fruit"));
        assert_eq!(
            manager.records::<Category>(&vault.categories).unwrap(),
            [
                category("groceries"),
                category("groceries/fruit"),
                category("groceries/sweets")
            ]
        );
    }

    #[test]
    fn split_exceeding_bank_amount_rejected_and_nothing_stored() {
        let directory = TestDirectory::new("import-split-too-much");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let too_much = groceries_split_into(&[("groceries/fruit", -100000)]);
        let mut decider = ScriptedDecider::deciding(vec![too_much]);

        let outcome = store_until_decider_stops(&mut manager, &vault, vec![coffee()], &mut decider);

        assert!(matches!(outcome, Err(KakeboError::InvalidArgument(_))));
        assert!(manager
            .records::<Transaction>(&december_file(&vault))
            .unwrap()
            .is_empty());
    }

    impl ScriptedDecider {
        fn deciding(outcomes: Vec<Outcome>) -> Self {
            Self {
                remaining_outcomes: outcomes.into(),
                offered_categories: Vec::new(),
                offered_suggestions: Vec::new(),
            }
        }

        fn choosing(categories: &[&str]) -> Self {
            Self::deciding(categories.iter().map(|name| categorized_as(name)).collect())
        }
    }

    impl Decider for ScriptedDecider {
        fn decide(&mut self, row: &Row) -> Result<Outcome, KakeboError> {
            self.offered_categories.push(row.categories.to_vec());
            self.offered_suggestions.push(row.suggestion.cloned());
            Ok(self
                .remaining_outcomes
                .pop_front()
                .unwrap_or(Outcome::Stopped))
        }
    }

    fn giro() -> AccountId {
        AccountId("giro".to_string())
    }

    fn vault_in(directory: &TestDirectory) -> Vault {
        Vault::in_directory(directory.path())
    }

    fn december_file(vault: &Vault) -> PathBuf {
        vault.transactions_of_month(Date::constant(2026, 12, 1))
    }

    fn stored_assignments(
        manager: &mut FileManager,
        vault: &Vault,
    ) -> Vec<(TransactionId, Assignment)> {
        manager
            .records::<Transaction>(&december_file(vault))
            .unwrap()
            .iter()
            .map(|transaction| (transaction.bank.id.clone(), transaction.assignment.clone()))
            .collect()
    }

    fn december_dinner() -> ChosenGroupPayment {
        ChosenGroupPayment {
            date: Date::constant(2026, 12, 4),
            description: "Dinner".to_string(),
            category: category("Restaurant"),
            total_amount: amount("40"),
            raw_user_amount: amount("20"),
            shares: vec![ChosenShare {
                person: ChosenPerson::New("Linh".to_string()),
                raw_amount: amount("20"),
                already_repaid: Decimal::ZERO,
                position_in_suggestion: None,
            }],
        }
    }

    fn november_insurance() -> BankTransaction {
        bank_transaction("0d9e51", Date::constant(2026, 11, 28), "Versicherung")
    }

    fn rent() -> BankTransaction {
        bank_transaction("77b0e2", Date::constant(2026, 12, 1), "Vermieter")
    }

    fn coffee() -> BankTransaction {
        bank_transaction("c41d09", Date::constant(2026, 12, 5), "Mensa")
    }

    #[test]
    fn transaction_id_stable_for_same_input() {
        assert_eq!(
            transaction_id(&giro(), "row", 0),
            transaction_id(&giro(), "row", 0)
        );
    }

    #[test]
    fn transaction_id_differs_by_account_row_and_repetition() {
        let id = transaction_id(&giro(), "row", 0);
        assert_ne!(
            id,
            transaction_id(&AccountId("paypal".to_string()), "row", 0)
        );
        assert_ne!(id, transaction_id(&giro(), "other row", 0));
        assert_ne!(id, transaction_id(&giro(), "row", 1));
    }

    #[test]
    fn transaction_id_is_sixteen_hex_characters() {
        let TransactionId(id) = transaction_id(&giro(), "row", 0);
        assert_eq!(id.len(), 2 * TRANSACTION_ID_BYTES);
        assert!(id.chars().all(|character| character.is_ascii_hexdigit()));
    }

    #[test]
    fn stored_transactions_left_out_and_rest_sorted_oldest_first() {
        let directory = TestDirectory::new("import-not-yet-stored");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        manager
            .append(&december_file(&vault), grocery_purchase())
            .unwrap();

        let not_yet_stored = not_yet_stored_oldest_first(
            &mut manager,
            &vault,
            vec![undecided_grocery_purchase(), coffee(), rent()],
        )
        .unwrap();

        assert_eq!(not_yet_stored, [rent(), coffee()]);
    }

    #[test]
    fn transactions_stored_in_file_of_booking_month() {
        let directory = TestDirectory::new("import-month-files");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["insurance", "rent"]);

        store_until_decider_stops(
            &mut manager,
            &vault,
            vec![november_insurance(), rent()],
            &mut decider,
        )
        .unwrap();

        let stored_ids = |manager: &mut FileManager, day_in_month: Date| -> Vec<TransactionId> {
            manager
                .records::<Transaction>(&vault.transactions_of_month(day_in_month))
                .unwrap()
                .iter()
                .map(|transaction| transaction.bank.id.clone())
                .collect()
        };
        assert_eq!(
            stored_ids(&mut manager, Date::constant(2026, 11, 1)),
            [november_insurance().id]
        );
        assert_eq!(
            stored_ids(&mut manager, Date::constant(2026, 12, 1)),
            [rent().id]
        );
        let remaining =
            not_yet_stored_oldest_first(&mut manager, &vault, vec![november_insurance(), rent()])
                .unwrap();
        assert!(remaining.is_empty());
    }

    #[test]
    fn decided_transactions_stored_with_category() {
        let directory = TestDirectory::new("import-decided");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["rent", "canteen"]);

        let decided =
            store_until_decider_stops(&mut manager, &vault, vec![rent(), coffee()], &mut decider)
                .unwrap();

        assert_eq!(decided.stored, 2);
        assert_eq!(
            stored_assignments(&mut manager, &vault),
            [
                (rent().id, Assignment::Category(category("rent"))),
                (coffee().id, Assignment::Category(category("canteen")))
            ]
        );
    }

    #[test]
    fn skipped_row_left_for_next_time_and_later_rows_stored() {
        let directory = TestDirectory::new("import-skipped");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider =
            ScriptedDecider::deciding(vec![Outcome::SkippedForNow, categorized_as("canteen")]);

        let decided =
            store_until_decider_stops(&mut manager, &vault, vec![rent(), coffee()], &mut decider)
                .unwrap();

        assert_eq!(
            decided,
            DecidedRows {
                stored: 1,
                skipped: 1
            }
        );
        assert_eq!(
            stored_assignments(&mut manager, &vault),
            [(coffee().id, Assignment::Category(category("canteen")))]
        );
        let remaining =
            not_yet_stored_oldest_first(&mut manager, &vault, vec![rent(), coffee()]).unwrap();
        assert_eq!(remaining, [rent()]);
    }

    #[test]
    fn transfer_stored_without_category() {
        let directory = TestDirectory::new("import-transfer");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider = ScriptedDecider::deciding(vec![Outcome::TransferBetweenOwnAccounts]);

        store_until_decider_stops(&mut manager, &vault, vec![coffee()], &mut decider).unwrap();

        assert_eq!(
            stored_assignments(&mut manager, &vault),
            [(coffee().id, Assignment::Transfer {})]
        );
        assert!(manager
            .records::<Category>(&vault.categories)
            .unwrap()
            .is_empty());
    }

    struct TransferSuggestionRecorder {
        suggested_per_row: Vec<bool>,
    }

    impl Decider for TransferSuggestionRecorder {
        fn decide(&mut self, row: &Row) -> Result<Outcome, KakeboError> {
            self.suggested_per_row.push(row.is_transfer_suggested);
            Ok(Outcome::TransferBetweenOwnAccounts)
        }
    }

    #[test]
    fn transfer_suggested_for_counterparty_of_earlier_transfer() {
        let directory = TestDirectory::new("import-transfer-suggested");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let december =
            |id: &str, day: i8| bank_transaction(id, Date::constant(2026, 12, day), "PayPal");
        let mut decider = TransferSuggestionRecorder {
            suggested_per_row: Vec::new(),
        };

        let undecided = vec![december("a1", 2), december("b2", 9)];
        store_until_decider_stops(&mut manager, &vault, undecided, &mut decider).unwrap();

        assert_eq!(decider.suggested_per_row, [false, true]);
        assert_eq!(
            manager
                .records::<RememberedChoice>(&vault.remembered_choices)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn row_linked_to_stored_group_payment() {
        let directory = TestDirectory::new("import-paid-known");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let dinner = group_payments::store(&mut manager, &vault, december_dinner(), None).unwrap();
        let mut decider =
            ScriptedDecider::deciding(vec![Outcome::PaidForGroupPayment(dinner.id.clone())]);

        store_until_decider_stops(&mut manager, &vault, vec![coffee()], &mut decider).unwrap();

        assert_eq!(
            stored_assignments(&mut manager, &vault),
            [(coffee().id, Assignment::GroupPayment(dinner.id))]
        );
    }

    #[test]
    fn row_linked_to_unknown_group_payment_rejected_and_not_stored() {
        let directory = TestDirectory::new("import-paid-unknown");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let unknown = GroupPaymentId("2026-9".to_string());
        let mut decider = ScriptedDecider::deciding(vec![Outcome::PaidForGroupPayment(unknown)]);

        let outcome = store_until_decider_stops(&mut manager, &vault, vec![coffee()], &mut decider);

        assert!(matches!(outcome, Err(KakeboError::InvalidArgument(_))));
        assert!(stored_assignments(&mut manager, &vault).is_empty());
    }

    #[test]
    fn new_group_payment_saved_together_with_its_row() {
        let directory = TestDirectory::new("import-paid-new");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider =
            ScriptedDecider::deciding(vec![Outcome::PaidForNewGroupPayment(december_dinner())]);

        store_until_decider_stops(&mut manager, &vault, vec![coffee()], &mut decider).unwrap();
        std::mem::forget(manager);

        let mut reopened = FileManager::unencrypted(CacheLimits::default());
        let payments = all_group_payments(&mut reopened, &vault).unwrap();
        assert_eq!(payments.len(), 1);
        assert_eq!(
            stored_assignments(&mut reopened, &vault),
            [(
                coffee().id,
                Assignment::GroupPayment(payments[0].id.clone())
            )]
        );
        assert_eq!(
            reopened.records::<Person>(&vault.people).unwrap()[0].name,
            "Linh"
        );
    }

    fn repayment_of(bank_amount: &str, day: i8) -> BankTransaction {
        let mut transfer = bank_transaction(
            &format!("transfer-{day}"),
            Date::constant(2026, 12, day),
            "Linh",
        );
        transfer.amount = amount(bank_amount);
        transfer
    }

    #[test]
    fn transfer_for_repayment_recorded_before_adds_no_second_repayment() {
        let directory = TestDirectory::new("import-repaid-before");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut repaid_dinner = december_dinner();
        repaid_dinner.shares[0].already_repaid = amount("20");
        let dinner = group_payments::store(&mut manager, &vault, repaid_dinner, None).unwrap();
        let repaid_by_linh = || Outcome::RepaidBy {
            person: PersonId(1),
            covered: vec![dinner.id.clone()],
        };
        let mut decider = ScriptedDecider::deciding(vec![repaid_by_linh(), repaid_by_linh()]);
        let transfers = vec![repayment_of("20", 5), repayment_of("7", 9)];

        store_until_decider_stops(&mut manager, &vault, transfers, &mut decider).unwrap();

        let linked = Assignment::Repayment(RepaidGroupPayments {
            person: PersonId(1),
            group_payments: vec![dinner.id.clone()],
        });
        assert_eq!(
            stored_assignments(&mut manager, &vault),
            [
                (repayment_of("20", 5).id, linked.clone()),
                (repayment_of("7", 9).id, linked)
            ]
        );
        let repaid_amounts: Vec<(Decimal, Option<TransactionId>)> =
            all_repayments(&mut manager, &vault)
                .unwrap()
                .into_iter()
                .map(|repayment| (repayment.amount, repayment.transaction))
                .collect();
        assert_eq!(
            repaid_amounts,
            [
                (amount("20"), None),
                (amount("7"), Some(repayment_of("7", 9).id))
            ]
        );
    }

    #[test]
    fn transfer_for_open_share_adds_repayment_with_its_transaction() {
        let directory = TestDirectory::new("import-repaid-open");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let dinner = group_payments::store(&mut manager, &vault, december_dinner(), None).unwrap();
        let mut decider = ScriptedDecider::deciding(vec![Outcome::RepaidBy {
            person: PersonId(1),
            covered: vec![dinner.id.clone()],
        }]);

        store_until_decider_stops(
            &mut manager,
            &vault,
            vec![repayment_of("25", 5)],
            &mut decider,
        )
        .unwrap();

        assert_eq!(
            all_repayments(&mut manager, &vault).unwrap(),
            [Repayment {
                date: Date::constant(2026, 12, 5),
                person: PersonId(1),
                amount: amount("25"),
                transaction: Some(repayment_of("25", 5).id),
                settled: vec![SettledAmount {
                    group_payment: dinner.id,
                    amount: amount("20"),
                }],
            }]
        );
    }

    #[test]
    fn transactions_after_decider_stops_not_stored() {
        let directory = TestDirectory::new("import-stopped");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["rent"]);

        let decided =
            store_until_decider_stops(&mut manager, &vault, vec![rent(), coffee()], &mut decider)
                .unwrap();

        assert_eq!(decided.stored, 1);
        let remaining =
            not_yet_stored_oldest_first(&mut manager, &vault, vec![rent(), coffee()]).unwrap();
        assert_eq!(remaining, [coffee()]);
    }

    #[test]
    fn new_category_offered_for_next_transaction_and_stored_once() {
        let directory = TestDirectory::new("import-new-category");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["canteen", "canteen"]);

        store_until_decider_stops(&mut manager, &vault, vec![rent(), coffee()], &mut decider)
            .unwrap();

        assert_eq!(
            decider.offered_categories,
            [vec![], vec![category("canteen")]]
        );
        assert_eq!(
            manager.records::<Category>(&vault.categories).unwrap(),
            [category("canteen")]
        );
    }

    #[test]
    fn earlier_choice_for_counterparty_suggested_until_changed() {
        let directory = TestDirectory::new("import-suggestion");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["canteen", "restaurant", "canteen"]);
        let coffee_on =
            |id: &str, day: i8| bank_transaction(id, Date::constant(2026, 12, day), "Mensa");

        store_until_decider_stops(
            &mut manager,
            &vault,
            vec![coffee_on("a1", 5), coffee_on("a2", 6), coffee_on("a3", 7)],
            &mut decider,
        )
        .unwrap();

        assert_eq!(
            decider.offered_suggestions,
            [
                None,
                Some(category("canteen")),
                Some(category("restaurant"))
            ]
        );
    }

    #[test]
    fn added_subcategory_brings_missing_parent() {
        let directory = TestDirectory::new("import-add-subcategory");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());

        add_category_with_parent(
            &mut manager,
            &vault.categories,
            &category("groceries/sweets"),
        )
        .unwrap();

        assert_eq!(
            manager.records::<Category>(&vault.categories).unwrap(),
            [category("groceries"), category("groceries/sweets")]
        );
    }

    #[test]
    fn known_category_not_added_again() {
        let directory = TestDirectory::new("import-add-known");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        add_category_with_parent(&mut manager, &vault.categories, &category("groceries")).unwrap();

        add_category_with_parent(&mut manager, &vault.categories, &category("groceries")).unwrap();

        assert_eq!(
            manager.records::<Category>(&vault.categories).unwrap(),
            [category("groceries")]
        );
    }

    #[test]
    fn each_decision_saved_before_next_one() {
        let directory = TestDirectory::new("import-saved-each");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["rent"]);

        store_until_decider_stops(&mut manager, &vault, vec![rent(), coffee()], &mut decider)
            .unwrap();
        std::mem::forget(manager);

        let mut reopened = FileManager::unencrypted(CacheLimits::default());
        assert_eq!(
            reopened
                .records::<Transaction>(&december_file(&vault))
                .unwrap()
                .len(),
            1
        );
    }
}

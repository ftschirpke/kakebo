use std::path::Path;

use sha2::{Digest, Sha256};

use crate::{
    entries::transaction::{
        AccountId, BankTransaction, Category, Decision, Transaction, TransactionId,
    },
    errors::KakeboError,
    file_management::FileManager,
    vault::Vault,
};

pub mod account_csv;
pub mod account_format;
pub mod prompt;
pub mod suggestion;

use suggestion::{choice_to_remember, suggested_category, RememberedChoice};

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

pub trait Decider {
    fn decide(
        &mut self,
        transaction: &BankTransaction,
        categories: &[Category],
        suggestion: Option<&Category>,
    ) -> Result<Option<Decision>, KakeboError>;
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

pub fn store_until_decider_stops(
    manager: &mut FileManager,
    vault: &Vault,
    undecided: Vec<BankTransaction>,
    decider: &mut impl Decider,
) -> Result<usize, KakeboError> {
    let mut stored_count = 0;
    for transaction in undecided {
        let categories = manager.records::<Category>(&vault.categories)?.to_vec();
        let remembered = manager
            .records::<RememberedChoice>(&vault.remembered_choices)?
            .to_vec();
        let suggestion = suggested_category(&remembered, &transaction.counterparty);
        let Some(decision) = decider.decide(&transaction, &categories, suggestion)? else {
            break;
        };
        let new_choice =
            choice_to_remember(&remembered, &transaction.counterparty, &decision.category);
        if let Some(new_choice) = new_choice {
            manager.append(&vault.remembered_choices, new_choice)?;
        }
        add_category_with_parent(manager, &vault.categories, &decision.category)?;
        let month_file = vault.transactions_of_month(transaction.booking_date);
        manager.append(&month_file, transaction.decided(decision))?;
        manager.save_all()?;
        stored_count += 1;
    }
    Ok(stored_count)
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, path::PathBuf};

    use jiff::civil::Date;

    use super::*;
    use crate::{
        file_management::CacheLimits,
        test_support::{
            bank_transaction, category, grocery_purchase, undecided_grocery_purchase, TestDirectory,
        },
    };

    struct ScriptedDecider {
        remaining_decisions: VecDeque<Decision>,
        offered_categories: Vec<Vec<Category>>,
        offered_suggestions: Vec<Option<Category>>,
    }

    impl ScriptedDecider {
        fn choosing(categories: &[&str]) -> Self {
            Self {
                remaining_decisions: categories
                    .iter()
                    .map(|name| Decision {
                        category: category(name),
                        note: None,
                    })
                    .collect(),
                offered_categories: Vec::new(),
                offered_suggestions: Vec::new(),
            }
        }
    }

    impl Decider for ScriptedDecider {
        fn decide(
            &mut self,
            _transaction: &BankTransaction,
            categories: &[Category],
            suggestion: Option<&Category>,
        ) -> Result<Option<Decision>, KakeboError> {
            self.offered_categories.push(categories.to_vec());
            self.offered_suggestions.push(suggestion.cloned());
            Ok(self.remaining_decisions.pop_front())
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

        let stored_count =
            store_until_decider_stops(&mut manager, &vault, vec![rent(), coffee()], &mut decider)
                .unwrap();

        assert_eq!(stored_count, 2);
        let stored: Vec<(TransactionId, Category)> = manager
            .records::<Transaction>(&december_file(&vault))
            .unwrap()
            .iter()
            .map(|transaction| (transaction.bank.id.clone(), transaction.category.clone()))
            .collect();
        assert_eq!(
            stored,
            [
                (rent().id, category("rent")),
                (coffee().id, category("canteen"))
            ]
        );
    }

    #[test]
    fn transactions_after_decider_stops_not_stored() {
        let directory = TestDirectory::new("import-stopped");
        let vault = vault_in(&directory);
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["rent"]);

        let stored_count =
            store_until_decider_stops(&mut manager, &vault, vec![rent(), coffee()], &mut decider)
                .unwrap();

        assert_eq!(stored_count, 1);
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

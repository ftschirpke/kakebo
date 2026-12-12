use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::{
    entries::transaction::{
        AccountId, BankTransaction, Category, Decision, Transaction, TransactionId,
    },
    errors::KakeboError,
    file_management::FileManager,
};

pub mod bank_csv;
pub mod prompt;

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

pub struct StoragePaths {
    pub transactions: PathBuf,
    pub categories: PathBuf,
}

pub trait Decider {
    fn decide(
        &mut self,
        transaction: &BankTransaction,
        categories: &[Category],
    ) -> Result<Option<Decision>, KakeboError>;
}

pub fn not_yet_stored_oldest_first(
    manager: &mut FileManager,
    transactions_path: &Path,
    parsed: Vec<BankTransaction>,
) -> Result<Vec<BankTransaction>, KakeboError> {
    let stored_ids: HashSet<&TransactionId> = manager
        .records::<Transaction>(transactions_path)?
        .iter()
        .map(|transaction| &transaction.bank.id)
        .collect();
    let mut not_yet_stored: Vec<BankTransaction> = parsed
        .into_iter()
        .filter(|transaction| !stored_ids.contains(&transaction.id))
        .collect();
    not_yet_stored.sort_by_key(|transaction| transaction.booking_date);
    Ok(not_yet_stored)
}

pub fn store_until_decider_stops(
    manager: &mut FileManager,
    paths: &StoragePaths,
    undecided: Vec<BankTransaction>,
    decider: &mut impl Decider,
) -> Result<usize, KakeboError> {
    let mut stored_count = 0;
    for transaction in undecided {
        let categories = manager.records::<Category>(&paths.categories)?.to_vec();
        let Some(decision) = decider.decide(&transaction, &categories)? else {
            break;
        };
        if !categories.contains(&decision.category) {
            manager.append(&paths.categories, decision.category.clone())?;
        }
        manager.append(&paths.transactions, transaction.decided(decision))?;
        manager.save_all()?;
        stored_count += 1;
    }
    Ok(stored_count)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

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
            }
        }
    }

    impl Decider for ScriptedDecider {
        fn decide(
            &mut self,
            _transaction: &BankTransaction,
            categories: &[Category],
        ) -> Result<Option<Decision>, KakeboError> {
            self.offered_categories.push(categories.to_vec());
            Ok(self.remaining_decisions.pop_front())
        }
    }

    fn giro() -> AccountId {
        AccountId("giro".to_string())
    }

    fn paths_in(directory: &TestDirectory) -> StoragePaths {
        StoragePaths {
            transactions: directory.file("transactions.jsonl"),
            categories: directory.file("categories.jsonl"),
        }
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
        let paths = paths_in(&directory);
        let mut manager = FileManager::new(CacheLimits::default());
        manager
            .append(&paths.transactions, grocery_purchase())
            .unwrap();

        let not_yet_stored = not_yet_stored_oldest_first(
            &mut manager,
            &paths.transactions,
            vec![undecided_grocery_purchase(), coffee(), rent()],
        )
        .unwrap();

        assert_eq!(not_yet_stored, [rent(), coffee()]);
    }

    #[test]
    fn decided_transactions_stored_with_category() {
        let directory = TestDirectory::new("import-decided");
        let paths = paths_in(&directory);
        let mut manager = FileManager::new(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["rent", "canteen"]);

        let stored_count =
            store_until_decider_stops(&mut manager, &paths, vec![rent(), coffee()], &mut decider)
                .unwrap();

        assert_eq!(stored_count, 2);
        let stored: Vec<(TransactionId, Category)> = manager
            .records::<Transaction>(&paths.transactions)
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
        let paths = paths_in(&directory);
        let mut manager = FileManager::new(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["rent"]);

        let stored_count =
            store_until_decider_stops(&mut manager, &paths, vec![rent(), coffee()], &mut decider)
                .unwrap();

        assert_eq!(stored_count, 1);
        let remaining =
            not_yet_stored_oldest_first(&mut manager, &paths.transactions, vec![rent(), coffee()])
                .unwrap();
        assert_eq!(remaining, [coffee()]);
    }

    #[test]
    fn new_category_offered_for_next_transaction_and_stored_once() {
        let directory = TestDirectory::new("import-new-category");
        let paths = paths_in(&directory);
        let mut manager = FileManager::new(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["canteen", "canteen"]);

        store_until_decider_stops(&mut manager, &paths, vec![rent(), coffee()], &mut decider)
            .unwrap();

        assert_eq!(
            decider.offered_categories,
            [vec![], vec![category("canteen")]]
        );
        assert_eq!(
            manager.records::<Category>(&paths.categories).unwrap(),
            [category("canteen")]
        );
    }

    #[test]
    fn each_decision_saved_before_next_one() {
        let directory = TestDirectory::new("import-saved-each");
        let paths = paths_in(&directory);
        let mut manager = FileManager::new(CacheLimits::default());
        let mut decider = ScriptedDecider::choosing(&["rent"]);

        store_until_decider_stops(&mut manager, &paths, vec![rent(), coffee()], &mut decider)
            .unwrap();
        std::mem::forget(manager);

        let mut reopened = FileManager::new(CacheLimits::default());
        assert_eq!(
            reopened
                .records::<Transaction>(&paths.transactions)
                .unwrap()
                .len(),
            1
        );
    }
}

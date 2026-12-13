use std::fmt::{self, Display};

use jiff::civil::Date;

use crate::{
    entries::{
        group_payment::Repayment,
        transaction::{Assignment, Transaction, TransactionId},
    },
    errors::KakeboError,
    file_management::FileManager,
    vault::Vault,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRow {
    pub id: TransactionId,
    label: String,
}

impl Display for StoredRow {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.label)
    }
}

fn assignment_label(assignment: &Assignment) -> String {
    match assignment {
        Assignment::Category(category) => category.0.clone(),
        Assignment::GroupPayment(payment) => format!("group payment {}", payment.0),
        Assignment::Repayment(_) => "repayment".to_string(),
        Assignment::Transfer {} => "transfer".to_string(),
    }
}

struct ColumnWidths {
    account: usize,
    amount: usize,
}

fn widest<'stored>(texts: impl Iterator<Item = &'stored str>) -> usize {
    texts.map(|text| text.chars().count()).max().unwrap_or(0)
}

fn column_widths(stored: &[Transaction]) -> ColumnWidths {
    let amounts: Vec<String> = stored
        .iter()
        .map(|transaction| transaction.bank.amount.to_string())
        .collect();
    ColumnWidths {
        account: widest(
            stored
                .iter()
                .map(|transaction| transaction.bank.account.0.as_str()),
        ),
        amount: widest(amounts.iter().map(String::as_str)),
    }
}

fn row_of(transaction: &Transaction, widths: &ColumnWidths) -> StoredRow {
    let bank = &transaction.bank;
    StoredRow {
        id: bank.id.clone(),
        label: format!(
            "{}  {:<account_width$}  {:>amount_width$}  {}  [{}]",
            bank.booking_date,
            bank.account.0,
            bank.amount.to_string(),
            bank.counterparty,
            assignment_label(&transaction.assignment),
            account_width = widths.account,
            amount_width = widths.amount,
        ),
    }
}

pub fn rows_last_stored_first(
    manager: &mut FileManager,
    vault: &Vault,
    month: Date,
) -> Result<Vec<StoredRow>, KakeboError> {
    let stored = manager.records::<Transaction>(&vault.transactions_of_month(month))?;
    let widths = column_widths(stored);
    Ok(stored
        .iter()
        .rev()
        .map(|transaction| row_of(transaction, &widths))
        .collect())
}

#[derive(Debug, PartialEq, Eq)]
pub struct Removal {
    pub transaction: Transaction,
    pub repayments: Vec<Repayment>,
}

pub fn remove_transaction(
    manager: &mut FileManager,
    vault: &Vault,
    month: Date,
    id: &TransactionId,
) -> Result<Option<Removal>, KakeboError> {
    let month_file = vault.transactions_of_month(month);
    let has_id = |stored: &Transaction| stored.bank.id == *id;
    let Some(transaction) = manager.remove_matching(&month_file, has_id)?.pop() else {
        return Ok(None);
    };
    let mut repayments = Vec::new();
    for year_file in vault.repayment_files()? {
        let came_with_transaction = |stored: &Repayment| stored.transaction.as_ref() == Some(id);
        repayments.extend(manager.remove_matching(&year_file, came_with_transaction)?);
    }
    manager.save_all()?;
    Ok(Some(Removal {
        transaction,
        repayments,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        entries::{
            group_payment::{GroupPaymentId, PersonId},
            transaction::{AccountId, BankTransaction, RepaidGroupPayments},
        },
        file_management::CacheLimits,
        import,
        test_support::{bank_transaction, category, TestDirectory},
    };

    const DECEMBER: Date = Date::constant(2026, 12, 1);

    fn on_day(id: &str, day: i8, counterparty: &str) -> BankTransaction {
        bank_transaction(id, Date::constant(2026, 12, day), counterparty)
    }

    fn id(text: &str) -> TransactionId {
        TransactionId(text.to_string())
    }

    fn groceries() -> Assignment {
        Assignment::Category(category("groceries"))
    }

    fn manager_with_stored(vault: &Vault, stored: Vec<Transaction>) -> FileManager {
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        for transaction in stored {
            manager
                .append(&vault.transactions_of_month(DECEMBER), transaction)
                .unwrap();
        }
        manager.save_all().unwrap();
        manager
    }

    fn stored_ids(manager: &mut FileManager, vault: &Vault) -> Vec<TransactionId> {
        manager
            .records::<Transaction>(&vault.transactions_of_month(DECEMBER))
            .unwrap()
            .iter()
            .map(|stored| stored.bank.id.clone())
            .collect()
    }

    #[test]
    fn rows_listed_last_stored_first_with_assignment() {
        let directory = TestDirectory::new("removal-rows");
        let vault = Vault::in_directory(directory.path());
        let dinner = Assignment::GroupPayment(GroupPaymentId::in_year(2026, 3));
        let stored = vec![
            on_day("a1", 11, "REWE").assigned(groceries(), None),
            on_day("b2", 12, "Trattoria").assigned(dinner, None),
            on_day("c3", 13, "PayPal").assigned(Assignment::Transfer {}, None),
        ];
        let mut manager = manager_with_stored(&vault, stored);

        let rows = rows_last_stored_first(&mut manager, &vault, DECEMBER).unwrap();

        let labels: Vec<String> = rows.iter().map(StoredRow::to_string).collect();
        assert_eq!(
            labels,
            [
                "2026-12-13  giro  -42.50  PayPal  [transfer]",
                "2026-12-12  giro  -42.50  Trattoria  [group payment 2026-3]",
                "2026-12-11  giro  -42.50  REWE  [groceries]",
            ]
        );
        assert_eq!(rows[0].id, id("c3"));
    }

    #[test]
    fn account_and_amount_columns_aligned() {
        let directory = TestDirectory::new("removal-aligned");
        let vault = Vault::in_directory(directory.path());
        let salary = BankTransaction {
            account: AccountId("paypal".to_string()),
            amount: rust_decimal::Decimal::new(234567, 2),
            ..on_day("b2", 12, "Employer")
        };
        let stored = vec![
            on_day("a1", 11, "REWE").assigned(groceries(), None),
            salary.assigned(groceries(), None),
        ];
        let mut manager = manager_with_stored(&vault, stored);

        let rows = rows_last_stored_first(&mut manager, &vault, DECEMBER).unwrap();

        let labels: Vec<String> = rows.iter().map(StoredRow::to_string).collect();
        assert_eq!(
            labels,
            [
                "2026-12-12  paypal  2345.67  Employer  [groceries]",
                "2026-12-11  giro     -42.50  REWE  [groceries]",
            ]
        );
    }

    #[test]
    fn removed_transaction_offered_again_by_import() {
        let directory = TestDirectory::new("removal-reimport");
        let vault = Vault::in_directory(directory.path());
        let parsed = vec![on_day("a1", 11, "REWE"), on_day("b2", 12, "Lidl")];
        let stored = parsed
            .iter()
            .map(|row| row.clone().assigned(groceries(), None))
            .collect();
        let mut manager = manager_with_stored(&vault, stored);

        let removal = remove_transaction(&mut manager, &vault, DECEMBER, &id("a1"))
            .unwrap()
            .unwrap();
        drop(manager);

        let mut reopened = FileManager::unencrypted(CacheLimits::default());
        assert_eq!(removal.transaction.bank, parsed[0]);
        assert_eq!(stored_ids(&mut reopened, &vault), [id("b2")]);
        assert_eq!(
            import::not_yet_stored_oldest_first(&mut reopened, &vault, parsed.clone()).unwrap(),
            [parsed[0].clone()]
        );
    }

    #[test]
    fn unknown_id_removes_nothing() {
        let directory = TestDirectory::new("removal-unknown");
        let vault = Vault::in_directory(directory.path());
        let stored = vec![on_day("a1", 11, "REWE").assigned(groceries(), None)];
        let mut manager = manager_with_stored(&vault, stored);

        let removal = remove_transaction(&mut manager, &vault, DECEMBER, &id("zz")).unwrap();

        assert_eq!(removal, None);
        assert_eq!(stored_ids(&mut manager, &vault), [id("a1")]);
    }

    #[test]
    fn repayment_recorded_with_transaction_removed_and_others_kept() {
        let directory = TestDirectory::new("removal-repayment");
        let vault = Vault::in_directory(directory.path());
        let received_on = Date::constant(2026, 12, 14);
        let linh = PersonId(1);
        let repayment_from = |transaction: Option<&str>| Repayment {
            date: received_on,
            person: linh,
            amount: "20".parse().unwrap(),
            transaction: transaction.map(id),
            settled: Vec::new(),
        };
        let repaid = Assignment::Repayment(RepaidGroupPayments {
            person: linh,
            group_payments: Vec::new(),
        });
        let stored = vec![on_day("a1", 14, "Linh").assigned(repaid, None)];
        let mut manager = manager_with_stored(&vault, stored);
        let year_file = vault.repayments_of_year(received_on);
        for transaction in [None, Some("a1"), Some("b2")] {
            manager
                .append(&year_file, repayment_from(transaction))
                .unwrap();
        }
        manager.save_all().unwrap();

        let removal = remove_transaction(&mut manager, &vault, DECEMBER, &id("a1"))
            .unwrap()
            .unwrap();
        drop(manager);

        let mut reopened = FileManager::unencrypted(CacheLimits::default());
        assert_eq!(removal.repayments, [repayment_from(Some("a1"))]);
        assert_eq!(
            reopened.records::<Repayment>(&year_file).unwrap(),
            [repayment_from(None), repayment_from(Some("b2"))]
        );
    }
}

use std::path::{Path, PathBuf};

use inquire::{Confirm, Password, Select, Text};
use jiff::{civil::Date, ZonedDateTime};

use crate::{
    entries::transaction::{AccountId, Transaction},
    errors::KakeboError,
    file_management::FileManager,
    group_payments::{self, prompt::PromptCreator, GroupPaymentSuggestion},
    import::{
        self,
        account_format::{self, AccountFormats},
        prompt::PromptDecider,
    },
    overview::{self, MonthlyBalances, MonthlyOverview},
    removal,
    span_overview::{self, SpanOverview},
    vault::Vault,
    vault_key::VaultKey,
};

const IMPORT_CSV: &str = "Import CSV";
const NEW_GROUP_PAYMENT: &str = "New group payment";
const MONTHLY_OVERVIEW: &str = "Monthly overview";
const OVERVIEW_OF_SEVERAL_MONTHS: &str = "Overview of several months";
const REMOVE_TRANSACTION: &str = "Remove transaction";
const QUIT: &str = "Quit";
const MONTH_LABEL_FORMAT: &str = "%Y-%m";
const HOME_PREFIX: &str = "~/";

pub fn unlocked_or_new_key(vault: &Vault) -> Result<VaultKey, KakeboError> {
    if vault.key.exists() {
        let password = Password::new("Vault password")
            .without_confirmation()
            .prompt()?;
        return VaultKey::unlocked_with(&password, &std::fs::read(&vault.key)?);
    }
    if vault.holds_encrypted_data()? {
        return Err(KakeboError::InvalidKeyFile(format!(
            "{} is missing, but the vault holds encrypted data",
            vault.key.display()
        )));
    }
    println!("New vault. The password cannot be recovered if it is lost.");
    let password = Password::new("Choose vault password").prompt()?;
    let key = VaultKey::generate();
    if let Some(directory) = vault.key.parent() {
        std::fs::create_dir_all(directory)?;
    }
    std::fs::write(&vault.key, key.locked_with(&password)?)?;
    Ok(key)
}

pub fn run(manager: &mut FileManager, vault: &Vault) -> Result<(), KakeboError> {
    loop {
        let actions = vec![
            IMPORT_CSV,
            NEW_GROUP_PAYMENT,
            MONTHLY_OVERVIEW,
            OVERVIEW_OF_SEVERAL_MONTHS,
            REMOVE_TRANSACTION,
            QUIT,
        ];
        let outcome = match Select::new("kakebo", actions).prompt_skippable()? {
            Some(IMPORT_CSV) => import_csv_at_prompted_path(manager, vault),
            Some(NEW_GROUP_PAYMENT) => new_group_payment(manager, vault),
            Some(MONTHLY_OVERVIEW) => show_monthly_overview(manager, vault),
            Some(OVERVIEW_OF_SEVERAL_MONTHS) => show_overview_of_several_months(manager, vault),
            Some(REMOVE_TRANSACTION) => remove_transaction(manager, vault),
            _ => return Ok(()),
        };
        if let Err(error) = outcome {
            println!("{error}");
        }
    }
}

fn new_group_payment(manager: &mut FileManager, vault: &Vault) -> Result<(), KakeboError> {
    let suggestion = GroupPaymentSuggestion::blank_on(ZonedDateTime::now().date());
    let stored = group_payments::create_and_store(manager, vault, &suggestion, &mut PromptCreator)?;
    match stored {
        Some(payment) => println!("Stored group payment {}.", payment.id.0),
        None => println!("Nothing stored."),
    }
    Ok(())
}

pub fn import_v1_group_export(
    manager: &mut FileManager,
    vault: &Vault,
    export_path: &Path,
) -> Result<(), KakeboError> {
    let export = std::fs::read_to_string(export_path)?;
    println!("Esc stops.");
    let counts = group_payments::v1_export::import_until_creator_stops(
        manager,
        vault,
        &export,
        &mut PromptCreator,
    )?;
    println!(
        "\nStored {}, {} already stored, {} left for next time.",
        counts.imported, counts.already_stored, counts.left_for_next_time
    );
    Ok(())
}

fn prompted_month(vault: &Vault) -> Result<Option<Date>, KakeboError> {
    prompted_month_as(vault, "Month")
}

fn prompted_month_as(vault: &Vault, question: &str) -> Result<Option<Date>, KakeboError> {
    let months = vault.months_with_transactions_newest_first()?;
    if months.is_empty() {
        println!("No transactions stored yet.");
        return Ok(None);
    }
    let labels: Vec<String> = months
        .iter()
        .map(|month| month.strftime(MONTH_LABEL_FORMAT).to_string())
        .collect();
    let Some(chosen) = Select::new(question, labels.clone()).prompt_skippable()? else {
        return Ok(None);
    };
    let position = labels.iter().position(|label| *label == chosen);
    Ok(position.map(|position| months[position]))
}

fn show_monthly_overview(manager: &mut FileManager, vault: &Vault) -> Result<(), KakeboError> {
    let Some(month) = prompted_month(vault)? else {
        return Ok(());
    };
    let all_group_payments = group_payments::links::all_group_payments(manager, vault)?;
    let transactions = manager.records::<Transaction>(&vault.transactions_of_month(month))?;
    let overview = MonthlyOverview::of(transactions, &all_group_payments)?;
    println!("\n{}\n", overview::render(month, &overview));
    Ok(())
}

fn show_overview_of_several_months(
    manager: &mut FileManager,
    vault: &Vault,
) -> Result<(), KakeboError> {
    let Some(one_end) = prompted_month_as(vault, "First month")? else {
        return Ok(());
    };
    let Some(other_end) = prompted_month_as(vault, "Last month")? else {
        return Ok(());
    };
    let span = one_end.min(other_end)..=one_end.max(other_end);
    let all_group_payments = group_payments::links::all_group_payments(manager, vault)?;
    let mut months_oldest_first = vault.months_with_transactions_newest_first()?;
    months_oldest_first.reverse();
    let mut balances_by_month = Vec::new();
    for month in months_oldest_first {
        if !span.contains(&month) {
            continue;
        }
        let stored = manager.records::<Transaction>(&vault.transactions_of_month(month))?;
        let balances = MonthlyBalances::of(stored, &all_group_payments)?;
        balances_by_month.push((month, balances));
    }
    let overview = SpanOverview::of(&balances_by_month);
    println!("\n{}\n", span_overview::render(&overview));
    Ok(())
}

fn remove_transaction(manager: &mut FileManager, vault: &Vault) -> Result<(), KakeboError> {
    let Some(month) = prompted_month(vault)? else {
        return Ok(());
    };
    let rows = removal::rows_last_stored_first(manager, vault, month)?;
    if rows.is_empty() {
        println!("No transactions stored in that month.");
        return Ok(());
    }
    let Some(row) = Select::new("Remove (last stored first)", rows).prompt_skippable()? else {
        return Ok(());
    };
    let confirmed = Confirm::new(&format!("Remove {row}"))
        .with_default(false)
        .prompt_skippable()?;
    if confirmed != Some(true) {
        println!("Nothing removed.");
        return Ok(());
    }
    match removal::remove_transaction(manager, vault, month, &row.id)? {
        Some(removed) => println!(
            "Removed, with {} repayment record(s). Import its CSV again to decide it anew.",
            removed.repayments.len()
        ),
        None => println!("Nothing removed."),
    }
    Ok(())
}

fn import_csv_at_prompted_path(
    manager: &mut FileManager,
    vault: &Vault,
) -> Result<(), KakeboError> {
    match Text::new("CSV file").prompt_skippable()? {
        Some(csv_path) => import_csv(manager, vault, &with_home_expanded(csv_path.trim())),
        None => Ok(()),
    }
}

fn account_of<'formats>(
    formats: &'formats AccountFormats,
    content: &[u8],
) -> Result<Option<&'formats str>, KakeboError> {
    if let [only_match] = import::account_csv::accounts_with_columns_in(formats, content)[..] {
        println!("Account: {only_match}");
        return Ok(Some(only_match));
    }
    let accounts: Vec<&str> = formats.keys().map(String::as_str).collect();
    Ok(Select::new("Account", accounts).prompt_skippable()?)
}

pub fn import_csv(
    manager: &mut FileManager,
    vault: &Vault,
    csv_path: &Path,
) -> Result<(), KakeboError> {
    let formats = account_format::load_or_create_default(&vault.accounts)?;
    let content = std::fs::read(csv_path)?;
    let Some(account) = account_of(&formats, &content)? else {
        return Ok(());
    };
    let parsed =
        import::account_csv::parse(&AccountId(account.to_string()), &formats[account], &content)?;
    let parsed_count = parsed.len();
    let undecided = import::not_yet_stored_oldest_first(manager, vault, parsed)?;
    let undecided_count = undecided.len();
    println!(
        "{} already stored, {undecided_count} to decide. Esc stops.",
        parsed_count - undecided_count
    );
    let decided = import::store_until_decider_stops(manager, vault, undecided, &mut PromptDecider)?;
    println!(
        "\nStored {}, {} left for next time ({} of them skipped).",
        decided.stored,
        undecided_count - decided.stored,
        decided.skipped
    );
    Ok(())
}

fn with_home_expanded(path: &str) -> PathBuf {
    match (path.strip_prefix(HOME_PREFIX), dirs::home_dir()) {
        (Some(path_in_home), Some(home)) => home.join(path_in_home),
        _ => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_in_home_expanded() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(
            with_home_expanded("~/Downloads/bank.csv"),
            home.join("Downloads/bank.csv")
        );
    }

    #[test]
    fn other_paths_unchanged() {
        assert_eq!(
            with_home_expanded("/tmp/bank.csv"),
            PathBuf::from("/tmp/bank.csv")
        );
        assert_eq!(with_home_expanded("bank.csv"), PathBuf::from("bank.csv"));
    }
}

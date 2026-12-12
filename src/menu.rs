use std::path::{Path, PathBuf};

use inquire::{Select, Text};

use crate::{
    entries::transaction::AccountId,
    errors::KakeboError,
    file_management::FileManager,
    import::{
        self,
        account_format::{self, AccountFormats},
        prompt::PromptDecider,
    },
    vault::Vault,
};

const IMPORT_CSV: &str = "Import CSV";
const QUIT: &str = "Quit";
const HOME_PREFIX: &str = "~/";

pub fn run(manager: &mut FileManager, vault: &Vault) -> Result<(), KakeboError> {
    loop {
        let actions = vec![IMPORT_CSV, QUIT];
        match Select::new("kakebo", actions).prompt_skippable()? {
            Some(IMPORT_CSV) => {
                if let Err(error) = import_csv_at_prompted_path(manager, vault) {
                    println!("{error}");
                }
            }
            _ => return Ok(()),
        }
    }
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
    let stored_count =
        import::store_until_decider_stops(manager, vault, undecided, &mut PromptDecider)?;
    println!(
        "\nStored {stored_count}, {} left for next time.",
        undecided_count - stored_count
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

use std::{collections::BTreeMap, fs, path::Path};

use serde::Deserialize;

use crate::errors::KakeboError;

const DEFAULT_ACCOUNTS_TOML: &str = r#"[giro]
delimiter = ";"
date_column = "Buchungstag"
date_format = "%d.%m.%y"
amount_column = "Betrag"
decimal_separator = ","
thousands_separator = "."
counterparty_column = "Beguenstigter/Zahlungspflichtiger"
purpose_column = "Verwendungszweck"
skipped_rows = [{ column = "Info", value = "Umsatz vorgemerkt" }]

[paypal]
delimiter = ","
date_column = "Datum"
date_format = "%d.%m.%Y"
amount_column = "Brutto"
decimal_separator = ","
thousands_separator = "."
counterparty_column = "Name"
purpose_column = "Beschreibung"
id_column = "Transaktionscode"
"#;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AccountFormat {
    pub delimiter: char,
    pub date_column: String,
    pub date_format: String,
    pub amount_column: String,
    pub decimal_separator: char,
    pub thousands_separator: Option<char>,
    pub counterparty_column: String,
    pub purpose_column: String,
    pub id_column: Option<String>,
    #[serde(default)]
    pub skipped_rows: Vec<SkippedRows>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SkippedRows {
    pub column: String,
    pub value: String,
}

pub type AccountFormats = BTreeMap<String, AccountFormat>;

pub fn parse(accounts_toml: &str) -> Result<AccountFormats, KakeboError> {
    Ok(toml::from_str(accounts_toml)?)
}

pub fn load_or_create_default(accounts_path: &Path) -> Result<AccountFormats, KakeboError> {
    if !accounts_path.exists() {
        if let Some(directory) = accounts_path.parent() {
            fs::create_dir_all(directory)?;
        }
        fs::write(accounts_path, DEFAULT_ACCOUNTS_TOML)?;
    }
    parse(&fs::read_to_string(accounts_path)?)
}

#[cfg(test)]
pub fn parse_default() -> AccountFormats {
    parse(DEFAULT_ACCOUNTS_TOML).unwrap()
}

#[cfg(test)]
pub fn default_format(account: &str) -> AccountFormat {
    parse_default()[account].clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDirectory;

    #[test]
    fn default_has_giro_and_paypal() {
        let formats = parse(DEFAULT_ACCOUNTS_TOML).unwrap();
        assert_eq!(formats.keys().collect::<Vec<_>>(), ["giro", "paypal"]);
        assert_eq!(formats["giro"].delimiter, ';');
        assert_eq!(formats["giro"].id_column, None);
        assert_eq!(
            formats["giro"].skipped_rows,
            [SkippedRows {
                column: "Info".to_string(),
                value: "Umsatz vorgemerkt".to_string()
            }]
        );
        assert_eq!(
            formats["paypal"].id_column.as_deref(),
            Some("Transaktionscode")
        );
        assert!(formats["paypal"].skipped_rows.is_empty());
    }

    #[test]
    fn missing_file_created_with_default() {
        let directory = TestDirectory::new("accounts-created");
        let path = directory.file("accounts.toml");

        let formats = load_or_create_default(&path).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), DEFAULT_ACCOUNTS_TOML);
        assert_eq!(formats, parse(DEFAULT_ACCOUNTS_TOML).unwrap());
    }

    #[test]
    fn existing_file_kept_and_read() {
        let directory = TestDirectory::new("accounts-existing");
        let path = directory.file("accounts.toml");
        let own_accounts = DEFAULT_ACCOUNTS_TOML.replace("[giro]", "[savings]");
        fs::create_dir_all(directory.path()).unwrap();
        fs::write(&path, &own_accounts).unwrap();

        let formats = load_or_create_default(&path).unwrap();

        assert_eq!(formats.keys().collect::<Vec<_>>(), ["paypal", "savings"]);
        assert_eq!(fs::read_to_string(&path).unwrap(), own_accounts);
    }

    #[test]
    fn misspelled_setting_rejected() {
        let misspelled = DEFAULT_ACCOUNTS_TOML.replace("date_column", "date_colum");
        assert!(matches!(
            parse(&misspelled),
            Err(KakeboError::TomlDeserialization(_))
        ));
    }
}

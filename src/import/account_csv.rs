use std::{collections::HashMap, str::FromStr};

use csv::{Position, Reader, ReaderBuilder, StringRecord};
use jiff::civil::Date;
use rust_decimal::Decimal;

use super::{
    account_format::{AccountFormat, AccountFormats},
    transaction_id,
};
use crate::{
    entries::transaction::{AccountId, BankTransaction, TransactionId},
    errors::KakeboError,
};

const BYTE_ORDER_MARK: char = '\u{feff}';
const STORED_DECIMAL_SEPARATOR: &str = ".";

struct Columns {
    date: usize,
    amount: usize,
    counterparty: usize,
    purpose: usize,
    id: Option<usize>,
    skipped_rows: Vec<(usize, String)>,
}

impl Columns {
    fn located_in(headers: &StringRecord, format: &AccountFormat) -> Result<Self, KakeboError> {
        let index_of = |column: &str| {
            headers
                .iter()
                .position(|header| header == column)
                .ok_or_else(|| KakeboError::MissingCsvColumn(column.to_string()))
        };
        Ok(Self {
            date: index_of(&format.date_column)?,
            amount: index_of(&format.amount_column)?,
            counterparty: index_of(&format.counterparty_column)?,
            purpose: index_of(&format.purpose_column)?,
            id: format.id_column.as_deref().map(index_of).transpose()?,
            skipped_rows: format
                .skipped_rows
                .iter()
                .map(|skipped| Ok((index_of(&skipped.column)?, skipped.value.clone())))
                .collect::<Result<_, KakeboError>>()?,
        })
    }

    fn skips(&self, record: &StringRecord) -> bool {
        self.skipped_rows
            .iter()
            .any(|(column, value)| &record[*column] == value)
    }
}

fn reader_of<'text>(
    text: &'text str,
    format: &AccountFormat,
) -> Result<Reader<&'text [u8]>, KakeboError> {
    let delimiter = u8::try_from(format.delimiter).map_err(|_| {
        KakeboError::InvalidArgument(format!("Delimiter '{}' is not ASCII", format.delimiter))
    })?;
    Ok(ReaderBuilder::new()
        .delimiter(delimiter)
        .from_reader(text.as_bytes()))
}

pub fn accounts_with_columns_in<'formats>(
    formats: &'formats AccountFormats,
    content: &[u8],
) -> Vec<&'formats str> {
    let decoded = decode(content);
    let text = decoded.trim_start_matches(BYTE_ORDER_MARK);
    let has_columns = |format: &AccountFormat| -> Result<(), KakeboError> {
        Columns::located_in(reader_of(text, format)?.headers()?, format)?;
        Ok(())
    };
    formats
        .iter()
        .filter(|(_, format)| has_columns(format).is_ok())
        .map(|(account, _)| account.as_str())
        .collect()
}

pub fn parse(
    account: &AccountId,
    format: &AccountFormat,
    content: &[u8],
) -> Result<Vec<BankTransaction>, KakeboError> {
    let decoded = decode(content);
    let text = decoded.trim_start_matches(BYTE_ORDER_MARK);
    let mut reader = reader_of(text, format)?;
    let columns = Columns::located_in(reader.headers()?, format)?;

    let mut earlier_identical_rows: HashMap<String, usize> = HashMap::new();
    let mut transactions = Vec::new();
    let mut record = StringRecord::new();
    while reader.read_record(&mut record)? {
        if columns.skips(&record) {
            continue;
        }
        let position = record.position().cloned().unwrap_or_else(Position::new);
        let row_start = position.byte() as usize;
        let row_end = reader.position().byte() as usize;
        let raw_csv_row = text[row_start..row_end].trim_end().to_string();

        let repetition = earlier_identical_rows
            .entry(raw_csv_row.clone())
            .or_default();
        let own_id = columns
            .id
            .map(|id_column| record[id_column].trim())
            .filter(|own_id| !own_id.is_empty());
        let id = match own_id {
            Some(own_id) => TransactionId(own_id.to_string()),
            None => transaction_id(account, &raw_csv_row, *repetition),
        };
        *repetition += 1;

        transactions.push(BankTransaction {
            id,
            account: account.clone(),
            booking_date: parse_date(&record[columns.date], format, position.line())?,
            amount: parse_amount(&record[columns.amount], format, position.line())?,
            counterparty: record[columns.counterparty].to_string(),
            purpose: record[columns.purpose].to_string(),
            raw_csv_row,
        });
    }
    Ok(transactions)
}

fn decode(content: &[u8]) -> String {
    match std::str::from_utf8(content) {
        Ok(utf8) => utf8.to_string(),
        Err(_) => content.iter().map(|&latin1| char::from(latin1)).collect(),
    }
}

fn parse_date(value: &str, format: &AccountFormat, line: u64) -> Result<Date, KakeboError> {
    Date::strptime(&format.date_format, value).map_err(|_| KakeboError::InvalidCsvValue {
        line,
        column: format.date_column.clone(),
        value: value.to_string(),
    })
}

fn parse_amount(value: &str, format: &AccountFormat, line: u64) -> Result<Decimal, KakeboError> {
    let without_thousands_separators: String = value
        .chars()
        .filter(|&character| Some(character) != format.thousands_separator)
        .collect();
    let normalized =
        without_thousands_separators.replace(format.decimal_separator, STORED_DECIMAL_SEPARATOR);
    Decimal::from_str(&normalized).map_err(|_| KakeboError::InvalidCsvValue {
        line,
        column: format.amount_column.clone(),
        value: value.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::account_format::{self, default_format};

    const GIRO_COLUMNS: [&str; 17] = [
        "Auftragskonto",
        "Buchungstag",
        "Valutadatum",
        "Buchungstext",
        "Verwendungszweck",
        "Glaeubiger ID",
        "Mandatsreferenz",
        "Kundenreferenz (End-to-End)",
        "Sammlerreferenz",
        "Lastschrift Ursprungsbetrag",
        "Auslagenersatz Ruecklastschrift",
        "Beguenstigter/Zahlungspflichtiger",
        "Kontonummer/IBAN",
        "BIC (SWIFT-Code)",
        "Betrag",
        "Waehrung",
        "Info",
    ];
    const BOOKED: &str = "Umsatz gebucht";
    const PENDING: &str = "Umsatz vorgemerkt";

    fn giro() -> AccountId {
        AccountId("giro".to_string())
    }

    fn quoted_csv_line(fields: &[&str], delimiter: &str) -> String {
        let quoted: Vec<String> = fields.iter().map(|field| format!("\"{field}\"")).collect();
        quoted.join(delimiter)
    }

    fn giro_row(
        booking_date: &str,
        purpose: &str,
        counterparty: &str,
        amount: &str,
        info: &str,
    ) -> String {
        quoted_csv_line(
            &[
                "DE00123",
                booking_date,
                booking_date,
                "KARTENZAHLUNG",
                purpose,
                "",
                "",
                "",
                "",
                "",
                "",
                counterparty,
                "DE00999",
                "BIC",
                amount,
                "EUR",
                info,
            ],
            ";",
        )
    }

    fn giro_csv(rows: &[String]) -> Vec<u8> {
        let header = quoted_csv_line(&GIRO_COLUMNS, ";");
        format!("{header}\n{}\n", rows.join("\n")).into_bytes()
    }

    fn parse_giro(content: &[u8]) -> Result<Vec<BankTransaction>, KakeboError> {
        parse(&giro(), &default_format("giro"), content)
    }

    #[test]
    fn giro_row_becomes_transaction() {
        let grocery_row = giro_row(
            "11.12.26",
            "REWE SAGT DANKE",
            "REWE Markt GmbH",
            "-42,50",
            BOOKED,
        );

        let transactions = parse_giro(&giro_csv(&[grocery_row.clone()])).unwrap();

        assert_eq!(
            transactions,
            [BankTransaction {
                id: transaction_id(&giro(), &grocery_row, 0),
                account: giro(),
                booking_date: Date::constant(2026, 12, 11),
                amount: Decimal::new(-4250, 2),
                counterparty: "REWE Markt GmbH".to_string(),
                purpose: "REWE SAGT DANKE".to_string(),
                raw_csv_row: grocery_row,
            }]
        );
    }

    #[test]
    fn rows_without_transaction_code_get_different_ids() {
        let paypal = AccountId("paypal".to_string());
        let columns = [
            "Datum",
            "Beschreibung",
            "Brutto",
            "Transaktionscode",
            "Name",
        ];
        let header = quoted_csv_line(&columns, ",");
        let fee = quoted_csv_line(&["03.12.2026", "Fee", "-1,00", "", "PayPal"], ",");
        let refund = quoted_csv_line(&["04.12.2026", "Refund", "5,00", "", "Shop"], ",");
        let content = format!("{header}\n{fee}\n{refund}\n");

        let transactions = parse(&paypal, &default_format("paypal"), content.as_bytes()).unwrap();

        assert!(!transactions[0].id.0.is_empty());
        assert_ne!(transactions[0].id, transactions[1].id);
    }

    #[test]
    fn paypal_row_uses_own_columns_and_transaction_code_as_id() {
        let paypal = AccountId("paypal".to_string());
        let header = quoted_csv_line(
            &[
                "Datum",
                "Beschreibung",
                "Brutto",
                "Transaktionscode",
                "Name",
            ],
            ",",
        );
        let row = quoted_csv_line(
            &[
                "03.12.2026",
                "Zahlung im Einzugsverfahren",
                "-1.019,99",
                "4AB12345CD678901E",
                "Fahrradladen",
            ],
            ",",
        );
        let content = format!("\u{feff}{header}\n{row}\n");

        let transactions = parse(&paypal, &default_format("paypal"), content.as_bytes()).unwrap();

        assert_eq!(
            transactions,
            [BankTransaction {
                id: TransactionId("4AB12345CD678901E".to_string()),
                account: paypal,
                booking_date: Date::constant(2026, 12, 3),
                amount: Decimal::new(-101999, 2),
                counterparty: "Fahrradladen".to_string(),
                purpose: "Zahlung im Einzugsverfahren".to_string(),
                raw_csv_row: row,
            }]
        );
    }

    #[test]
    fn recovery_check_csv_holds_two_giro_transactions() {
        let content = include_bytes!("../../docs/recovery-check/fake-bank.csv");

        let transactions = parse(&giro(), &default_format("giro"), content).unwrap();

        let counterparties: Vec<&str> = transactions
            .iter()
            .map(|transaction| transaction.counterparty.as_str())
            .collect();
        assert_eq!(counterparties, ["Fake Landlord", "Fake Market GmbH"]);
    }

    #[test]
    fn account_recognised_by_csv_columns() {
        let formats = account_format::parse_default();
        let giro_file = giro_csv(&[giro_row("11.12.26", "Kaffee", "Mensa", "-1,50", BOOKED)]);
        let unknown_file = "\"Date\";\"Amount\"\n\"11.12.26\";\"-1,50\"\n";

        assert_eq!(accounts_with_columns_in(&formats, &giro_file), ["giro"]);
        assert!(accounts_with_columns_in(&formats, unknown_file.as_bytes()).is_empty());
    }

    #[test]
    fn identical_rows_get_different_ids() {
        let coffee = giro_row("11.12.26", "Kaffee", "Mensa", "-1,50", BOOKED);

        let transactions = parse_giro(&giro_csv(&[coffee.clone(), coffee])).unwrap();

        assert_eq!(transactions.len(), 2);
        assert_ne!(transactions[0].id, transactions[1].id);
    }

    #[test]
    fn row_matching_skip_rule_left_out() {
        let pending = giro_row("11.12.26", "Kaffee", "Mensa", "-1,50", PENDING);
        let booked = giro_row("10.12.26", "Miete", "Vermieter", "-600,00", BOOKED);

        let transactions = parse_giro(&giro_csv(&[pending, booked])).unwrap();

        assert_eq!(transactions.len(), 1);
        assert_eq!(transactions[0].purpose, "Miete");
    }

    #[test]
    fn latin1_file_decoded() {
        let utf8 = giro_csv(&[giro_row(
            "11.12.26",
            "Brötchen",
            "Bäckerei Müller",
            "-3,20",
            BOOKED,
        )]);
        let latin1: Vec<u8> = String::from_utf8(utf8)
            .unwrap()
            .chars()
            .map(|character| character as u8)
            .collect();

        let transactions = parse_giro(&latin1).unwrap();

        assert_eq!(transactions[0].counterparty, "Bäckerei Müller");
        assert_eq!(transactions[0].purpose, "Brötchen");
    }

    #[test]
    fn purpose_with_line_break_kept_in_one_transaction() {
        let two_lines = giro_row(
            "11.12.26",
            "Rechnung 17\nDanke",
            "Werkstatt",
            "-80,00",
            BOOKED,
        );

        let transactions = parse_giro(&giro_csv(&[two_lines.clone()])).unwrap();

        assert_eq!(transactions.len(), 1);
        assert_eq!(transactions[0].purpose, "Rechnung 17\nDanke");
        assert_eq!(transactions[0].raw_csv_row, two_lines);
    }

    #[test]
    fn invalid_date_reported_with_line_and_column() {
        let valid = giro_row("11.12.26", "Kaffee", "Mensa", "-1,50", BOOKED);
        let invalid = giro_row("31.02.26", "Kaffee", "Mensa", "-1,50", BOOKED);

        let parsed = parse_giro(&giro_csv(&[valid, invalid]));

        assert!(matches!(
            parsed,
            Err(KakeboError::InvalidCsvValue { line: 3, column, .. }) if column == "Buchungstag"
        ));
    }

    #[test]
    fn invalid_amount_reported() {
        let invalid = giro_row("11.12.26", "Kaffee", "Mensa", "abc", BOOKED);

        let parsed = parse_giro(&giro_csv(&[invalid]));

        assert!(matches!(
            parsed,
            Err(KakeboError::InvalidCsvValue { column, .. }) if column == "Betrag"
        ));
    }

    #[test]
    fn csv_without_configured_column_rejected() {
        let other_bank = "\"Datum\";\"Betrag\"\n\"11.12.26\";\"-1,50\"\n";

        let parsed = parse_giro(other_bank.as_bytes());

        assert!(matches!(
            parsed,
            Err(KakeboError::MissingCsvColumn(column)) if column == "Buchungstag"
        ));
    }
}

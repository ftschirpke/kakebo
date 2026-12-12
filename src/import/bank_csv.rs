use std::{collections::HashMap, str::FromStr};

use csv::{Position, ReaderBuilder, StringRecord};
use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::Deserialize;

use super::transaction_id;
use crate::{
    entries::transaction::{AccountId, BankTransaction},
    errors::KakeboError,
};

const DELIMITER: u8 = b';';
const BYTE_ORDER_MARK: char = '\u{feff}';
const BOOKING_DATE_COLUMN: &str = "Buchungstag";
const AMOUNT_COLUMN: &str = "Betrag";
const PENDING_INFO: &str = "Umsatz vorgemerkt";
const DATE_SEPARATOR: char = '.';
const THOUSANDS_SEPARATOR: &str = ".";
const DECIMAL_SEPARATOR: &str = ",";
const CENTURY_OF_TWO_DIGIT_YEARS: i16 = 2000;
const FIRST_FOUR_DIGIT_YEAR: i16 = 100;

#[derive(Deserialize)]
struct BankRow {
    #[serde(rename = "Buchungstag")]
    booking_date: String,
    #[serde(rename = "Verwendungszweck")]
    purpose: String,
    #[serde(rename = "Beguenstigter/Zahlungspflichtiger")]
    counterparty: String,
    #[serde(rename = "Betrag")]
    amount: String,
    #[serde(rename = "Info")]
    info: String,
}

pub fn parse(account: &AccountId, content: &[u8]) -> Result<Vec<BankTransaction>, KakeboError> {
    let decoded = decode(content);
    let text = decoded.trim_start_matches(BYTE_ORDER_MARK);
    let mut reader = ReaderBuilder::new()
        .delimiter(DELIMITER)
        .from_reader(text.as_bytes());
    let headers = reader.headers()?.clone();

    let mut earlier_identical_rows: HashMap<String, usize> = HashMap::new();
    let mut transactions = Vec::new();
    let mut record = StringRecord::new();
    while reader.read_record(&mut record)? {
        let position = record.position().cloned().unwrap_or_else(Position::new);
        let row_start = position.byte() as usize;
        let row_end = reader.position().byte() as usize;
        let raw_csv_row = text[row_start..row_end].trim_end().to_string();
        let row: BankRow = record.deserialize(Some(&headers))?;
        if row.info == PENDING_INFO {
            continue;
        }

        let repetition = earlier_identical_rows
            .entry(raw_csv_row.clone())
            .or_default();
        let id = transaction_id(account, &raw_csv_row, *repetition);
        *repetition += 1;

        transactions.push(BankTransaction {
            id,
            account: account.clone(),
            booking_date: parse_date(&row.booking_date, position.line())?,
            amount: parse_amount(&row.amount, position.line())?,
            counterparty: row.counterparty,
            purpose: row.purpose,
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

fn parse_date(value: &str, line: u64) -> Result<Date, KakeboError> {
    let invalid = || KakeboError::InvalidCsvValue {
        line,
        column: BOOKING_DATE_COLUMN,
        value: value.to_string(),
    };
    let parts: Vec<&str> = value.split(DATE_SEPARATOR).collect();
    let [day, month, year] = parts.as_slice() else {
        return Err(invalid());
    };
    let day: i8 = day.parse().map_err(|_| invalid())?;
    let month: i8 = month.parse().map_err(|_| invalid())?;
    let year: i16 = year.parse().map_err(|_| invalid())?;
    let year = if year < FIRST_FOUR_DIGIT_YEAR {
        year + CENTURY_OF_TWO_DIGIT_YEARS
    } else {
        year
    };
    Date::new(year, month, day).map_err(|_| invalid())
}

fn parse_amount(value: &str, line: u64) -> Result<Decimal, KakeboError> {
    let normalized = value
        .replace(THOUSANDS_SEPARATOR, "")
        .replace(DECIMAL_SEPARATOR, ".");
    Decimal::from_str(&normalized).map_err(|_| KakeboError::InvalidCsvValue {
        line,
        column: AMOUNT_COLUMN,
        value: value.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLUMNS: [&str; 17] = [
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

    fn quoted_csv_line(fields: &[&str]) -> String {
        let quoted: Vec<String> = fields.iter().map(|field| format!("\"{field}\"")).collect();
        quoted.join(";")
    }

    fn giro() -> AccountId {
        AccountId("giro".to_string())
    }

    fn row(
        booking_date: &str,
        purpose: &str,
        counterparty: &str,
        amount: &str,
        info: &str,
    ) -> String {
        quoted_csv_line(&[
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
        ])
    }

    fn csv_of(rows: &[String]) -> Vec<u8> {
        let header = quoted_csv_line(&COLUMNS);
        format!("{header}\n{}\n", rows.join("\n")).into_bytes()
    }

    #[test]
    fn row_becomes_transaction() {
        let grocery_row = row(
            "11.12.26",
            "REWE SAGT DANKE",
            "REWE Markt GmbH",
            "-42,50",
            BOOKED,
        );

        let transactions = parse(&giro(), &csv_of(&[grocery_row.clone()])).unwrap();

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
    fn four_digit_year_and_thousands_separator_accepted() {
        let salary = row("01.12.2026", "Gehalt", "Arbeitgeber", "2.345,67", BOOKED);

        let transactions = parse(&giro(), &csv_of(&[salary])).unwrap();

        assert_eq!(transactions[0].booking_date, Date::constant(2026, 12, 1));
        assert_eq!(transactions[0].amount, Decimal::new(234567, 2));
    }

    #[test]
    fn identical_rows_get_different_ids() {
        let coffee = row("11.12.26", "Kaffee", "Mensa", "-1,50", BOOKED);

        let transactions = parse(&giro(), &csv_of(&[coffee.clone(), coffee])).unwrap();

        assert_eq!(transactions.len(), 2);
        assert_ne!(transactions[0].id, transactions[1].id);
    }

    #[test]
    fn pending_row_skipped() {
        let pending = row("11.12.26", "Kaffee", "Mensa", "-1,50", PENDING_INFO);
        let booked = row("10.12.26", "Miete", "Vermieter", "-600,00", BOOKED);

        let transactions = parse(&giro(), &csv_of(&[pending, booked])).unwrap();

        assert_eq!(transactions.len(), 1);
        assert_eq!(transactions[0].purpose, "Miete");
    }

    #[test]
    fn latin1_file_decoded() {
        let utf8 = csv_of(&[row(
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

        let transactions = parse(&giro(), &latin1).unwrap();

        assert_eq!(transactions[0].counterparty, "Bäckerei Müller");
        assert_eq!(transactions[0].purpose, "Brötchen");
    }

    #[test]
    fn purpose_with_line_break_kept_in_one_transaction() {
        let two_lines = row(
            "11.12.26",
            "Rechnung 17\nDanke",
            "Werkstatt",
            "-80,00",
            BOOKED,
        );

        let transactions = parse(&giro(), &csv_of(&[two_lines.clone()])).unwrap();

        assert_eq!(transactions.len(), 1);
        assert_eq!(transactions[0].purpose, "Rechnung 17\nDanke");
        assert_eq!(transactions[0].raw_csv_row, two_lines);
    }

    #[test]
    fn invalid_date_reported_with_line() {
        let valid = row("11.12.26", "Kaffee", "Mensa", "-1,50", BOOKED);
        let invalid = row("31.02.26", "Kaffee", "Mensa", "-1,50", BOOKED);

        let parsed = parse(&giro(), &csv_of(&[valid, invalid]));

        assert!(matches!(
            parsed,
            Err(KakeboError::InvalidCsvValue {
                line: 3,
                column: BOOKING_DATE_COLUMN,
                ..
            })
        ));
    }

    #[test]
    fn invalid_amount_reported() {
        let invalid = row("11.12.26", "Kaffee", "Mensa", "abc", BOOKED);

        let parsed = parse(&giro(), &csv_of(&[invalid]));

        assert!(matches!(
            parsed,
            Err(KakeboError::InvalidCsvValue {
                column: AMOUNT_COLUMN,
                ..
            })
        ));
    }
}

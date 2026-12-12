use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::{prelude::ToPrimitive, Decimal};

use crate::entries::transaction::{Category, Transaction};

const NO_SUBCATEGORY_LABEL: &str = "(no subcategory)";
const SUBCATEGORY_INDENTATION: &str = "  ";
const BAR_CHARACTER: &str = "█";
const LONGEST_BAR_WIDTH: usize = 30;
const MONTH_HEADING_FORMAT: &str = "%B %Y";
const SHOWN_DECIMAL_PLACES: u32 = 2;
const PERCENT: Decimal = Decimal::ONE_HUNDRED;

#[derive(Debug, PartialEq, Eq)]
pub struct CategorySpending {
    pub category: Category,
    pub spent: Decimal,
    pub spent_by_subcategory: Vec<(String, Decimal)>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct MonthlyOverview {
    pub transaction_count: usize,
    pub spent: Decimal,
    pub income: Decimal,
    pub spending_largest_first: Vec<CategorySpending>,
}

impl MonthlyOverview {
    pub fn of(transactions: &[Transaction]) -> Self {
        let mut balance_by_subcategory: BTreeMap<Category, BTreeMap<String, Decimal>> =
            BTreeMap::new();
        for transaction in transactions {
            let (top_level, subcategory) = match transaction.category.parent() {
                Some(parent) => (parent, transaction.category.name_within_parent()),
                None => (transaction.category.clone(), NO_SUBCATEGORY_LABEL),
            };
            *balance_by_subcategory
                .entry(top_level)
                .or_default()
                .entry(subcategory.to_string())
                .or_default() += transaction.bank.amount;
        }

        let mut income = Decimal::ZERO;
        let mut spending_largest_first = Vec::new();
        for (category, balances) in balance_by_subcategory {
            let balance: Decimal = balances.values().sum();
            if balance >= Decimal::ZERO {
                income += balance;
                continue;
            }
            let has_subcategories = balances.keys().any(|name| name != NO_SUBCATEGORY_LABEL);
            let mut spent_by_subcategory: Vec<(String, Decimal)> = balances
                .into_iter()
                .filter(|_| has_subcategories)
                .map(|(subcategory, balance)| (subcategory, -balance))
                .collect();
            spent_by_subcategory.sort_by(|(_, spent), (_, other)| other.cmp(spent));
            spending_largest_first.push(CategorySpending {
                category,
                spent: -balance,
                spent_by_subcategory,
            });
        }
        spending_largest_first.sort_by(|spending, other| other.spent.cmp(&spending.spent));

        Self {
            transaction_count: transactions.len(),
            spent: spending_largest_first
                .iter()
                .map(|spending| spending.spent)
                .sum(),
            income,
            spending_largest_first,
        }
    }
}

struct Row {
    label: String,
    spent: Decimal,
    percent_of_all_spending: Option<Decimal>,
}

fn money(amount: Decimal) -> String {
    format!(
        "{:.places$}",
        amount.round_dp(SHOWN_DECIMAL_PLACES),
        places = SHOWN_DECIMAL_PLACES as usize
    )
}

fn bar(spent: Decimal, largest_spent: Decimal) -> String {
    if spent <= Decimal::ZERO || largest_spent <= Decimal::ZERO {
        return String::new();
    }
    let width = (spent / largest_spent * Decimal::from(LONGEST_BAR_WIDTH))
        .round()
        .to_usize()
        .unwrap_or(LONGEST_BAR_WIDTH);
    BAR_CHARACTER.repeat(width)
}

fn rows(overview: &MonthlyOverview) -> Vec<Row> {
    let mut rows = Vec::new();
    for spending in &overview.spending_largest_first {
        rows.push(Row {
            label: spending.category.0.clone(),
            spent: spending.spent,
            percent_of_all_spending: Some((spending.spent / overview.spent * PERCENT).round()),
        });
        for (subcategory, spent) in &spending.spent_by_subcategory {
            rows.push(Row {
                label: format!("{SUBCATEGORY_INDENTATION}{subcategory}"),
                spent: *spent,
                percent_of_all_spending: None,
            });
        }
    }
    rows
}

pub fn render(day_in_month: Date, overview: &MonthlyOverview) -> String {
    let heading = format!(
        "{}   {} transactions   spent {}   income {}",
        day_in_month.strftime(MONTH_HEADING_FORMAT),
        overview.transaction_count,
        money(overview.spent),
        money(overview.income)
    );
    let rows = rows(overview);
    let label_width = rows
        .iter()
        .map(|row| row.label.chars().count())
        .max()
        .unwrap_or_default();
    let amount_width = rows
        .iter()
        .map(|row| money(row.spent).len())
        .max()
        .unwrap_or_default();
    let largest_spent = rows
        .iter()
        .map(|row| row.spent)
        .max()
        .unwrap_or(Decimal::ZERO);

    let mut lines = vec![heading, String::new()];
    for row in rows {
        let amount = money(row.spent);
        let bar = bar(row.spent, largest_spent);
        let line = match row.percent_of_all_spending {
            Some(percent) => format!(
                "{:<label_width$}  {amount:>amount_width$}  {bar:<LONGEST_BAR_WIDTH$}  {percent:>3} %",
                row.label
            ),
            None => format!("{:<label_width$}  {amount:>amount_width$}  {bar}", row.label),
        };
        lines.push(line.trim_end().to_string());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        entries::transaction::Decision,
        test_support::{bank_transaction, category},
    };

    const DECEMBER: Date = Date::constant(2026, 12, 1);

    fn transaction(amount_in_cents: i64, category_name: &str) -> Transaction {
        let mut bank = bank_transaction("3f9a1c", DECEMBER, "Somebody");
        bank.amount = Decimal::new(amount_in_cents, 2);
        bank.decided(Decision {
            category: category(category_name),
            note: None,
        })
    }

    fn december_transactions() -> Vec<Transaction> {
        vec![
            transaction(-2000, "groceries/vegetables"),
            transaction(-60000, "rent"),
            transaction(-7000, "groceries"),
            transaction(1000, "groceries"),
            transaction(200000, "salary"),
            transaction(-4000, "groceries/sweets"),
        ]
    }

    fn euros(amount: i64) -> Decimal {
        Decimal::new(amount * 100, 2)
    }

    #[test]
    fn spending_grouped_by_category_largest_first() {
        let overview = MonthlyOverview::of(&december_transactions());

        assert_eq!(
            overview,
            MonthlyOverview {
                transaction_count: 6,
                spent: euros(720),
                income: euros(2000),
                spending_largest_first: vec![
                    CategorySpending {
                        category: category("rent"),
                        spent: euros(600),
                        spent_by_subcategory: vec![],
                    },
                    CategorySpending {
                        category: category("groceries"),
                        spent: euros(120),
                        spent_by_subcategory: vec![
                            (NO_SUBCATEGORY_LABEL.to_string(), euros(60)),
                            ("sweets".to_string(), euros(40)),
                            ("vegetables".to_string(), euros(20)),
                        ],
                    },
                ],
            }
        );
    }

    #[test]
    fn refund_reduces_spending_of_its_category() {
        let overview =
            MonthlyOverview::of(&[transaction(-5000, "hobby"), transaction(2000, "hobby")]);

        assert_eq!(overview.spent, euros(30));
        assert_eq!(overview.income, euros(0));
    }

    #[test]
    fn month_without_transactions_has_no_rows() {
        let overview = MonthlyOverview::of(&[]);

        assert_eq!(overview.spent, Decimal::ZERO);
        assert!(overview.spending_largest_first.is_empty());
        assert_eq!(
            render(DECEMBER, &overview),
            "December 2026   0 transactions   spent 0.00   income 0.00\n"
        );
    }

    #[test]
    fn overview_rendered_with_bars_scaled_to_largest_category() {
        let overview = MonthlyOverview::of(&december_transactions());
        let bar_of = |width: usize| BAR_CHARACTER.repeat(width);

        let expected = [
            "December 2026   6 transactions   spent 720.00   income 2000.00".to_string(),
            String::new(),
            format!("rent                600.00  {}   83 %", bar_of(30)),
            format!(
                "groceries           120.00  {}{}   17 %",
                bar_of(6),
                " ".repeat(24)
            ),
            format!("  (no subcategory)   60.00  {}", bar_of(3)),
            format!("  sweets             40.00  {}", bar_of(2)),
            format!("  vegetables         20.00  {}", bar_of(1)),
        ]
        .join("\n");

        assert_eq!(render(DECEMBER, &overview), expected);
    }
}

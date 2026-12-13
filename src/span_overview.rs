use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::{
    entries::transaction::Category,
    overview::{money, MonthlyBalances, NO_SUBCATEGORY_LABEL, SUBCATEGORY_INDENTATION},
};

const MONTH_COLUMN_FORMAT: &str = "%Y-%m";
const MEAN_COLUMN: &str = "mean";
const MEDIAN_COLUMN: &str = "median";
const STATISTICS_SEPARATOR: &str = "  |  ";
const MIDDLE_VALUES_OF_EVEN_COUNT: Decimal = Decimal::TWO;
const SPENT_LABEL: &str = "total spent";
const INCOME_LABEL: &str = "total income";
const COLUMN_SEPARATOR: &str = "  ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRow {
    pub label: String,
    pub by_month: Vec<Decimal>,
}

impl TableRow {
    pub fn mean(&self) -> Decimal {
        if self.by_month.is_empty() {
            return Decimal::ZERO;
        }
        self.by_month.iter().sum::<Decimal>() / Decimal::from(self.by_month.len())
    }

    pub fn median(&self) -> Decimal {
        let mut ascending = self.by_month.clone();
        ascending.sort();
        let upper_middle = ascending.len() / 2;
        let has_single_middle = ascending.len() % 2 == 1;
        match ascending.get(upper_middle) {
            None => Decimal::ZERO,
            Some(middle) if has_single_middle => *middle,
            Some(upper) => (ascending[upper_middle - 1] + upper) / MIDDLE_VALUES_OF_EVEN_COUNT,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct CategoryRows {
    pub category: TableRow,
    pub subcategories: Vec<TableRow>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SpanOverview {
    pub months: Vec<Date>,
    pub spending_largest_mean_first: Vec<CategoryRows>,
    pub income_largest_mean_first: Vec<CategoryRows>,
    pub spent: TableRow,
    pub income: TableRow,
}

struct RowsOfKind<'balances> {
    is_spending: bool,
    month_count: usize,
    of_category: Vec<Decimal>,
    of_subcategory: BTreeMap<&'balances str, Vec<Decimal>>,
    has_month: bool,
}

impl<'balances> RowsOfKind<'balances> {
    fn without_months(is_spending: bool, month_count: usize) -> Self {
        Self {
            is_spending,
            month_count,
            of_category: vec![Decimal::ZERO; month_count],
            of_subcategory: BTreeMap::new(),
            has_month: false,
        }
    }

    fn shown(&self, balance: Decimal) -> Decimal {
        match self.is_spending {
            true => Decimal::ZERO - balance,
            false => balance,
        }
    }

    fn add_month(&mut self, position: usize, of_month: &'balances BTreeMap<String, Decimal>) {
        self.has_month = true;
        for (subcategory, balance) in of_month {
            let shown = self.shown(*balance);
            self.of_category[position] += shown;
            self.of_subcategory
                .entry(subcategory)
                .or_insert_with(|| vec![Decimal::ZERO; self.month_count])[position] += shown;
        }
    }

    fn into_rows(self, category: &Category) -> Option<CategoryRows> {
        let has_subcategories = self
            .of_subcategory
            .keys()
            .any(|subcategory| *subcategory != NO_SUBCATEGORY_LABEL);
        let mut subcategories: Vec<TableRow> = self
            .of_subcategory
            .into_iter()
            .filter(|_| has_subcategories)
            .map(|(subcategory, by_month)| TableRow {
                label: format!("{SUBCATEGORY_INDENTATION}{subcategory}"),
                by_month,
            })
            .collect();
        largest_mean_first(&mut subcategories);
        self.has_month.then_some(CategoryRows {
            category: TableRow {
                label: category.0.clone(),
                by_month: self.of_category,
            },
            subcategories,
        })
    }
}

fn largest_category_mean_first(rows: &mut [CategoryRows]) {
    rows.sort_by(|rows, other| other.category.mean().cmp(&rows.category.mean()));
}

fn total_of(label: &str, rows_of_kind: &[CategoryRows], month_count: usize) -> TableRow {
    let mut by_month = vec![Decimal::ZERO; month_count];
    for rows in rows_of_kind {
        add_to(&mut by_month, &rows.category.by_month);
    }
    TableRow {
        label: label.to_string(),
        by_month,
    }
}

fn add_to(totals: &mut [Decimal], amounts: &[Decimal]) {
    for (total, amount) in totals.iter_mut().zip(amounts) {
        *total += amount;
    }
}

fn largest_mean_first(rows: &mut [TableRow]) {
    rows.sort_by(|row, other| other.mean().cmp(&row.mean()));
}

impl SpanOverview {
    pub fn of(balances_by_month: &[(Date, MonthlyBalances)]) -> Self {
        let month_count = balances_by_month.len();
        let categories: BTreeSet<&Category> = balances_by_month
            .iter()
            .flat_map(|(_, balances)| balances.by_subcategory_of_category.keys())
            .collect();

        let mut spending_largest_mean_first = Vec::new();
        let mut income_largest_mean_first = Vec::new();
        for category in categories {
            let mut spending = RowsOfKind::without_months(true, month_count);
            let mut income = RowsOfKind::without_months(false, month_count);
            for (position, (_, balances)) in balances_by_month.iter().enumerate() {
                let Some(of_month) = balances.by_subcategory_of_category.get(category) else {
                    continue;
                };
                let balance_of_month: Decimal = of_month.values().sum();
                if balance_of_month.is_sign_negative() && !balance_of_month.is_zero() {
                    spending.add_month(position, of_month);
                } else if !balance_of_month.is_zero() {
                    income.add_month(position, of_month);
                }
            }
            spending_largest_mean_first.extend(spending.into_rows(category));
            income_largest_mean_first.extend(income.into_rows(category));
        }
        largest_category_mean_first(&mut spending_largest_mean_first);
        largest_category_mean_first(&mut income_largest_mean_first);

        Self {
            months: balances_by_month.iter().map(|(month, _)| *month).collect(),
            spent: total_of(SPENT_LABEL, &spending_largest_mean_first, month_count),
            income: total_of(INCOME_LABEL, &income_largest_mean_first, month_count),
            spending_largest_mean_first,
            income_largest_mean_first,
        }
    }
}

fn cells_of(row: &TableRow) -> Vec<String> {
    let of_months = row.by_month.iter().map(|amount| match amount.is_zero() {
        true => String::new(),
        false => money(*amount),
    });
    let statistics = [row.mean(), row.median()].map(money);
    of_months.chain(statistics).collect()
}

fn widest(texts: impl Iterator<Item = usize>) -> usize {
    texts.max().unwrap_or_default()
}

struct Line<'overview> {
    label: &'overview str,
    cells: Vec<String>,
}

impl<'overview> Line<'overview> {
    fn of(row: &'overview TableRow) -> Self {
        Self {
            label: &row.label,
            cells: cells_of(row),
        }
    }

    fn blank() -> Self {
        Self {
            label: "",
            cells: Vec::new(),
        }
    }
}

fn lines_of(rows_of_kind: &[CategoryRows]) -> impl Iterator<Item = Line<'_>> {
    rows_of_kind
        .iter()
        .flat_map(|rows| std::iter::once(&rows.category).chain(&rows.subcategories))
        .map(Line::of)
}

pub fn render(overview: &SpanOverview) -> String {
    let header: Vec<String> = overview
        .months
        .iter()
        .map(|month| month.strftime(MONTH_COLUMN_FORMAT).to_string())
        .chain([MEAN_COLUMN.to_string(), MEDIAN_COLUMN.to_string()])
        .collect();
    let month_count = overview.months.len();
    let lines: Vec<Line> = lines_of(&overview.spending_largest_mean_first)
        .chain([Line::of(&overview.spent), Line::blank()])
        .chain(lines_of(&overview.income_largest_mean_first))
        .chain([Line::of(&overview.income)])
        .collect();

    let label_width = widest(lines.iter().map(|line| line.label.chars().count()));
    let cell_width = widest(
        lines
            .iter()
            .flat_map(|line| &line.cells)
            .chain(&header)
            .map(|cell| cell.chars().count()),
    );
    let rendered = |line: &Line| {
        let aligned = |cells: &[String]| {
            cells
                .iter()
                .map(|cell| format!("{cell:>cell_width$}"))
                .collect::<Vec<String>>()
                .join(COLUMN_SEPARATOR)
        };
        let (of_months, statistics) = line.cells.split_at(month_count.min(line.cells.len()));
        let statistics = match statistics {
            [] => String::new(),
            statistics => format!("{STATISTICS_SEPARATOR}{}", aligned(statistics)),
        };
        format!(
            "{:<label_width$}{COLUMN_SEPARATOR}{}{statistics}",
            line.label,
            aligned(of_months)
        )
        .trim_end()
        .to_string()
    };
    let header = Line {
        label: "",
        cells: header,
    };

    std::iter::once(&header)
        .chain(&lines)
        .map(rendered)
        .collect::<Vec<String>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        entries::transaction::{Assignment, Transaction},
        test_support::{bank_transaction, category},
    };

    const OCTOBER: Date = Date::constant(2026, 10, 1);
    const NOVEMBER: Date = Date::constant(2026, 11, 1);
    const DECEMBER: Date = Date::constant(2026, 12, 1);

    fn transaction(amount_in_cents: i64, category_name: &str) -> Transaction {
        let mut bank = bank_transaction("3f9a1c", DECEMBER, "Somebody");
        bank.amount = Decimal::new(amount_in_cents, 2);
        bank.assigned(Assignment::Category(category(category_name)), None)
    }

    fn balances_of(month: Date, transactions: &[Transaction]) -> (Date, MonthlyBalances) {
        (month, MonthlyBalances::of(transactions, &[]).unwrap())
    }

    fn euros(amounts: &[i64]) -> Vec<Decimal> {
        amounts
            .iter()
            .map(|amount| Decimal::new(amount * 100, 2))
            .collect()
    }

    fn by_month_of_categories(rows_of_kind: &[CategoryRows]) -> Vec<(&str, Vec<Decimal>)> {
        rows_of_kind
            .iter()
            .map(|rows| (rows.category.label.as_str(), rows.category.by_month.clone()))
            .collect()
    }

    fn three_months() -> SpanOverview {
        SpanOverview::of(&[
            balances_of(
                OCTOBER,
                &[
                    transaction(-60000, "rent"),
                    transaction(-9000, "groceries"),
                    transaction(200000, "salary"),
                ],
            ),
            balances_of(
                NOVEMBER,
                &[
                    transaction(-60000, "rent"),
                    transaction(-6000, "groceries"),
                    transaction(-3000, "groceries/sweets"),
                    transaction(-3000, "hobby"),
                    transaction(200000, "salary"),
                ],
            ),
            balances_of(
                DECEMBER,
                &[
                    transaction(-60000, "rent"),
                    transaction(-12000, "groceries/sweets"),
                    transaction(230000, "salary"),
                ],
            ),
        ])
    }

    #[test]
    fn categories_listed_per_month_largest_mean_first() {
        let overview = three_months();

        assert_eq!(
            by_month_of_categories(&overview.spending_largest_mean_first),
            [
                ("rent", euros(&[600, 600, 600])),
                ("groceries", euros(&[90, 90, 120])),
                ("hobby", euros(&[0, 30, 0])),
            ]
        );
        assert_eq!(
            by_month_of_categories(&overview.income_largest_mean_first),
            [("salary", euros(&[2000, 2000, 2300]))]
        );
        assert_eq!(overview.spent.by_month, euros(&[690, 720, 720]));
        assert_eq!(overview.income.by_month, euros(&[2000, 2000, 2300]));
    }

    #[test]
    fn category_listed_as_spending_and_income_with_months_of_each() {
        let overview = SpanOverview::of(&[
            balances_of(OCTOBER, &[transaction(-5000, "flea market")]),
            balances_of(
                NOVEMBER,
                &[
                    transaction(-2000, "flea market"),
                    transaction(10000, "flea market"),
                ],
            ),
            balances_of(DECEMBER, &[transaction(-3000, "flea market")]),
        ]);

        assert_eq!(
            by_month_of_categories(&overview.spending_largest_mean_first),
            [("flea market", euros(&[50, 0, 30]))]
        );
        assert_eq!(
            by_month_of_categories(&overview.income_largest_mean_first),
            [("flea market", euros(&[0, 80, 0]))]
        );
        assert_eq!(overview.spent.by_month, euros(&[50, 0, 30]));
        assert_eq!(overview.income.by_month, euros(&[0, 80, 0]));
    }

    #[test]
    fn subcategory_of_any_month_gets_row_for_all_months() {
        let overview = three_months();

        let groceries = &overview.spending_largest_mean_first[1];
        assert_eq!(
            groceries.subcategories,
            [
                TableRow {
                    label: "  (no subcategory)".to_string(),
                    by_month: euros(&[90, 60, 0]),
                },
                TableRow {
                    label: "  sweets".to_string(),
                    by_month: euros(&[0, 30, 120]),
                },
            ]
        );
        assert!(overview.spending_largest_mean_first[0]
            .subcategories
            .is_empty());
    }

    #[test]
    fn mean_taken_over_all_months_of_span() {
        let hobby = &three_months().spending_largest_mean_first[2].category;

        assert_eq!(hobby.mean(), Decimal::new(1000, 2));
    }

    #[test]
    fn median_is_middle_value_or_mean_of_both_middle_values() {
        let row = |amounts: &[i64]| TableRow {
            label: String::new(),
            by_month: euros(amounts),
        };

        assert_eq!(row(&[90, 10, 30]).median(), Decimal::new(3000, 2));
        assert_eq!(row(&[90, 10, 30, 40]).median(), Decimal::new(3500, 2));
        assert_eq!(row(&[]).median(), Decimal::ZERO);
    }

    #[test]
    fn table_rendered_with_month_columns_and_mean() {
        let expected = [
            "                    2026-10  2026-11  2026-12  |     mean   median",
            "rent                 600.00   600.00   600.00  |   600.00   600.00",
            "groceries             90.00    90.00   120.00  |   100.00    90.00",
            "  (no subcategory)    90.00    60.00           |    50.00    60.00",
            "  sweets                       30.00   120.00  |    50.00    30.00",
            "hobby                          30.00           |    10.00     0.00",
            "total spent          690.00   720.00   720.00  |   710.00   720.00",
            "",
            "salary              2000.00  2000.00  2300.00  |  2100.00  2000.00",
            "total income        2000.00  2000.00  2300.00  |  2100.00  2000.00",
        ]
        .join("\n");

        assert_eq!(render(&three_months()), expected);
    }

    #[test]
    fn span_without_months_has_no_rows() {
        let overview = SpanOverview::of(&[]);

        assert!(overview.spending_largest_mean_first.is_empty());
        assert!(overview.income_largest_mean_first.is_empty());
        assert_eq!(overview.spent.mean(), Decimal::ZERO);
    }
}

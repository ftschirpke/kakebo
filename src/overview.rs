use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::{prelude::ToPrimitive, Decimal};

use crate::{
    entries::{
        group_payment::{GroupPayment, GroupPaymentId},
        transaction::{rest_outside_parts, Assignment, Category, Transaction},
    },
    errors::KakeboError,
};

const NO_SUBCATEGORY_LABEL: &str = "(no subcategory)";
const SUBCATEGORY_INDENTATION: &str = "  ";
const BAR_CHARACTER: &str = "█";
const EIGHTHS_PER_CHARACTER: usize = 8;
const PARTIAL_BAR_CHARACTERS: [&str; EIGHTHS_PER_CHARACTER] =
    ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
const SHOWN_PERCENT_DECIMAL_PLACES: u32 = 1;
const PERCENT_WIDTH: usize = 5;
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
    pub lent: Decimal,
    pub repaid: Decimal,
    pub transfer_balance: Decimal,
    pub spending_largest_first: Vec<CategorySpending>,
}

fn paid_group_payment<'payments>(
    transaction: &Transaction,
    payment: &GroupPaymentId,
    group_payments: &'payments [GroupPayment],
) -> Result<&'payments GroupPayment, KakeboError> {
    let known = group_payments.iter().find(|known| known.id == *payment);
    known.ok_or_else(|| {
        KakeboError::InvalidArgument(format!(
            "transaction {} refers to missing group payment {}",
            transaction.bank.id.0, payment.0
        ))
    })
}

fn split_amounts<'transaction>(
    transaction: &'transaction Transaction,
    main: &'transaction Category,
) -> Vec<(&'transaction Category, Decimal)> {
    let parts = &transaction.parts;
    let rest = rest_outside_parts(transaction.bank.amount, parts);
    let is_rest_counted = parts.is_empty() || !rest.is_zero();
    parts
        .iter()
        .map(|part| (&part.category, part.amount))
        .chain(is_rest_counted.then_some((main, rest)))
        .collect()
}

impl MonthlyOverview {
    pub fn of(
        transactions: &[Transaction],
        group_payments: &[GroupPayment],
    ) -> Result<Self, KakeboError> {
        let mut balance_by_subcategory: BTreeMap<Category, BTreeMap<String, Decimal>> =
            BTreeMap::new();
        let mut lent = Decimal::ZERO;
        let mut repaid = Decimal::ZERO;
        let mut transfer_balance = Decimal::ZERO;
        for transaction in transactions {
            let bank_amount = transaction.bank.amount;
            let amounts_by_category = match &transaction.assignment {
                Assignment::Category(category) => split_amounts(transaction, category),
                Assignment::GroupPayment(payment) => {
                    let payment = paid_group_payment(transaction, payment, group_payments)?;
                    let own_amount = payment.user_part_of(bank_amount);
                    lent += own_amount - bank_amount;
                    vec![(&payment.category, own_amount)]
                }
                Assignment::Repayment(_) => {
                    repaid += bank_amount;
                    continue;
                }
                Assignment::Transfer {} => {
                    transfer_balance += bank_amount;
                    continue;
                }
            };
            for (category, own_amount) in amounts_by_category {
                let (top_level, subcategory) = match category.parent() {
                    Some(parent) => (parent, category.name_within_parent()),
                    None => (category.clone(), NO_SUBCATEGORY_LABEL),
                };
                *balance_by_subcategory
                    .entry(top_level)
                    .or_default()
                    .entry(subcategory.to_string())
                    .or_default() += own_amount;
            }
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

        Ok(Self {
            transaction_count: transactions.len(),
            spent: spending_largest_first
                .iter()
                .map(|spending| spending.spent)
                .sum(),
            income,
            lent,
            repaid,
            transfer_balance,
            spending_largest_first,
        })
    }
}

struct Row {
    label: String,
    spent: Decimal,
    percent_of_all_spending: Decimal,
}

fn percent_of(spent: Decimal, all_spending: Decimal) -> Decimal {
    if all_spending.is_zero() {
        return Decimal::ZERO;
    }
    (spent / all_spending * PERCENT).round_dp(SHOWN_PERCENT_DECIMAL_PLACES)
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
    let longest_bar_in_eighths = LONGEST_BAR_WIDTH * EIGHTHS_PER_CHARACTER;
    let eighths = (spent / largest_spent * Decimal::from(longest_bar_in_eighths))
        .round()
        .to_usize()
        .unwrap_or(longest_bar_in_eighths)
        .max(1);
    let full_characters = BAR_CHARACTER.repeat(eighths / EIGHTHS_PER_CHARACTER);
    format!(
        "{full_characters}{}",
        PARTIAL_BAR_CHARACTERS[eighths % EIGHTHS_PER_CHARACTER]
    )
}

fn rows(overview: &MonthlyOverview) -> Vec<Row> {
    let mut rows = Vec::new();
    for spending in &overview.spending_largest_first {
        rows.push(Row {
            label: spending.category.0.clone(),
            spent: spending.spent,
            percent_of_all_spending: percent_of(spending.spent, overview.spent),
        });
        for (subcategory, spent) in &spending.spent_by_subcategory {
            rows.push(Row {
                label: format!("{SUBCATEGORY_INDENTATION}{subcategory}"),
                spent: *spent,
                percent_of_all_spending: percent_of(*spent, overview.spent),
            });
        }
    }
    rows
}

pub fn render(day_in_month: Date, overview: &MonthlyOverview) -> String {
    let mut heading = format!(
        "{}   {} transactions   spent {}   income {}",
        day_in_month.strftime(MONTH_HEADING_FORMAT),
        overview.transaction_count,
        money(overview.spent),
        money(overview.income)
    );
    let has_group_amounts = !overview.lent.is_zero() || !overview.repaid.is_zero();
    if has_group_amounts {
        heading.push_str(&format!(
            "   lent {}   repaid {}",
            money(overview.lent),
            money(overview.repaid)
        ));
    }
    if !overview.transfer_balance.is_zero() {
        heading.push_str(&format!(
            "   transfers {}",
            money(overview.transfer_balance)
        ));
    }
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
        let percent = format!(
            "{:.places$}",
            row.percent_of_all_spending,
            places = SHOWN_PERCENT_DECIMAL_PLACES as usize
        );
        lines.push(format!(
            "{:<label_width$}  {amount:>amount_width$}  {percent:>PERCENT_WIDTH$} %  {bar}",
            row.label
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        entries::{
            group_payment::{PersonId, Share},
            transaction::{Part, RepaidGroupPayments},
        },
        test_support::{bank_transaction, category},
    };

    const DECEMBER: Date = Date::constant(2026, 12, 1);

    fn transaction(amount_in_cents: i64, category_name: &str) -> Transaction {
        let mut bank = bank_transaction("3f9a1c", DECEMBER, "Somebody");
        bank.amount = Decimal::new(amount_in_cents, 2);
        bank.assigned(Assignment::Category(category(category_name)), None)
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

    fn dinner_shared_in_four() -> GroupPayment {
        GroupPayment {
            id: GroupPaymentId::in_year(2026, 1),
            date: DECEMBER,
            description: "Dinner".to_string(),
            category: category("Restaurant"),
            total_amount: euros(80),
            raw_user_amount: euros(20),
            shares: vec![Share {
                person: PersonId(1),
                raw_amount: euros(60),
            }],
            v1_export_line: None,
        }
    }

    fn assigned(amount_in_cents: i64, assignment: Assignment) -> Transaction {
        Transaction {
            assignment,
            ..transaction(amount_in_cents, "unused")
        }
    }

    fn split(amount_in_cents: i64, parts: &[(&str, i64)]) -> Transaction {
        Transaction {
            parts: parts
                .iter()
                .map(|(subcategory, part_in_cents)| Part {
                    category: category(subcategory),
                    amount: Decimal::new(*part_in_cents, 2),
                })
                .collect(),
            ..transaction(amount_in_cents, "groceries")
        }
    }

    #[test]
    fn split_parts_count_under_subcategories_and_rest_under_main() {
        let transactions = [
            split(
                -5000,
                &[("groceries/fruit", -1200), ("groceries/sweets", -800)],
            ),
            split(-1000, &[("groceries/fruit", -1000)]),
        ];

        let overview = MonthlyOverview::of(&transactions, &[]).unwrap();

        assert_eq!(overview.spent, euros(60));
        assert_eq!(
            overview.spending_largest_first[0].spent_by_subcategory,
            [
                (NO_SUBCATEGORY_LABEL.to_string(), euros(30)),
                ("fruit".to_string(), euros(22)),
                ("sweets".to_string(), euros(8)),
            ]
        );
    }

    #[test]
    fn only_own_part_of_group_payment_counts_as_spending() {
        let dinner = dinner_shared_in_four();
        let transactions = [
            assigned(-8000, Assignment::GroupPayment(dinner.id.clone())),
            transaction(-1000, "Restaurant"),
        ];

        let overview = MonthlyOverview::of(&transactions, &[dinner]).unwrap();

        assert_eq!(overview.spent, euros(30));
        assert_eq!(overview.lent, euros(60));
        assert_eq!(
            overview.spending_largest_first[0].category,
            category("Restaurant")
        );
    }

    #[test]
    fn repayment_is_neither_income_nor_spending() {
        let repaid = RepaidGroupPayments {
            person: PersonId(1),
            group_payments: vec![],
        };
        let transactions = [assigned(6000, Assignment::Repayment(repaid))];

        let overview = MonthlyOverview::of(&transactions, &[]).unwrap();

        assert_eq!(overview.income, euros(0));
        assert_eq!(overview.repaid, euros(60));
        assert_eq!(
            render(DECEMBER, &overview),
            "December 2026   1 transactions   spent 0.00   income 0.00   lent 0.00   repaid 60.00\n"
        );
    }

    #[test]
    fn transfers_left_out_and_their_balance_shown_when_not_zero() {
        let both_sides = [
            assigned(-5000, Assignment::Transfer {}),
            assigned(5000, Assignment::Transfer {}),
        ];
        let one_side = [assigned(-5000, Assignment::Transfer {})];

        let balanced = MonthlyOverview::of(&both_sides, &[]).unwrap();
        let unbalanced = MonthlyOverview::of(&one_side, &[]).unwrap();

        assert_eq!((balanced.spent, balanced.income), (euros(0), euros(0)));
        assert_eq!(
            render(DECEMBER, &balanced),
            "December 2026   2 transactions   spent 0.00   income 0.00\n"
        );
        assert_eq!(
            render(DECEMBER, &unbalanced),
            "December 2026   1 transactions   spent 0.00   income 0.00   transfers -50.00\n"
        );
    }

    #[test]
    fn transaction_of_missing_group_payment_rejected() {
        let missing = Assignment::GroupPayment(GroupPaymentId::in_year(2026, 7));

        let overview = MonthlyOverview::of(&[assigned(-8000, missing)], &[]);

        assert!(matches!(overview, Err(KakeboError::InvalidArgument(_))));
    }

    #[test]
    fn spending_grouped_by_category_largest_first() {
        let overview = MonthlyOverview::of(&december_transactions(), &[]).unwrap();

        assert_eq!(
            overview,
            MonthlyOverview {
                transaction_count: 6,
                spent: euros(720),
                income: euros(2000),
                lent: euros(0),
                repaid: euros(0),
                transfer_balance: euros(0),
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
        let refunded = [transaction(-5000, "hobby"), transaction(2000, "hobby")];
        let overview = MonthlyOverview::of(&refunded, &[]).unwrap();

        assert_eq!(overview.spent, euros(30));
        assert_eq!(overview.income, euros(0));
    }

    #[test]
    fn month_without_transactions_has_no_rows() {
        let overview = MonthlyOverview::of(&[], &[]).unwrap();

        assert_eq!(overview.spent, Decimal::ZERO);
        assert!(overview.spending_largest_first.is_empty());
        assert_eq!(
            render(DECEMBER, &overview),
            "December 2026   0 transactions   spent 0.00   income 0.00\n"
        );
    }

    #[test]
    fn overview_rendered_with_bars_scaled_to_largest_category() {
        let overview = MonthlyOverview::of(&december_transactions(), &[]).unwrap();
        let bar_of = |width: usize| BAR_CHARACTER.repeat(width);

        let expected = [
            "December 2026   6 transactions   spent 720.00   income 2000.00".to_string(),
            String::new(),
            format!("rent                600.00   83.3 %  {}", bar_of(30)),
            format!("groceries           120.00   16.7 %  {}", bar_of(6)),
            format!("  (no subcategory)   60.00    8.3 %  {}", bar_of(3)),
            format!("  sweets             40.00    5.6 %  {}", bar_of(2)),
            format!("  vegetables         20.00    2.8 %  {}", bar_of(1)),
        ]
        .join("\n");

        assert_eq!(render(DECEMBER, &overview), expected);
    }

    #[test]
    fn bar_drawn_in_eighths_of_character() {
        let largest = euros(240);

        assert_eq!(bar(euros(240), largest), BAR_CHARACTER.repeat(30));
        assert_eq!(bar(euros(4), largest), "▌");
        assert_eq!(bar(euros(13), largest), "█▋");
        assert_eq!(bar(Decimal::new(1, 2), largest), "▏");
        assert_eq!(bar(euros(0), largest), "");
    }
}

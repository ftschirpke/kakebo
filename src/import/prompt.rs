use inquire::{Confirm, MultiSelect, Select, Text};

use super::{Decider, Outcome, Row};
use crate::{
    entries::{
        group_payment::Person,
        transaction::{subcategories_of, top_level_categories, Category, Decision},
    },
    errors::KakeboError,
    group_payments::{
        links::{
            candidates_likeliest_first, unsettled_shares_open_first, PaymentCandidate,
            RepaymentSplit, ShareOfPerson,
        },
        prompt::{label_of, PromptCreator},
        Creator, GroupPaymentSuggestion,
    },
};

const NEW_CATEGORY: &str = "Add new category";
const NO_SUBCATEGORY: &str = "No subcategory";
const NEW_SUBCATEGORY: &str = "Add new subcategory";
const PAID_FOR_GROUP: &str = "Group payment (paid for others)";
const REPAID_BY_PERSON: &str = "Repayment of group payment";
const TRANSFER: &str = "Transfer between own accounts";
const SKIP_FOR_NOW: &str = "Skip for now";
const NEW_GROUP_PAYMENT: &str = "New group payment";
const FIRST_OPTION: usize = 0;

pub struct PromptDecider;

impl Decider for PromptDecider {
    fn decide(&mut self, row: &Row) -> Result<Outcome, KakeboError> {
        let group_option = if row.transaction.amount.is_sign_negative() {
            PAID_FOR_GROUP
        } else {
            REPAID_BY_PERSON
        };
        loop {
            println!("\n{}", row.transaction);
            let picked = top_level_pick(
                row.categories,
                row.suggestion,
                &[group_option, TRANSFER, SKIP_FOR_NOW],
                row.is_transfer_suggested.then_some(TRANSFER),
            )?;
            let outcome = match picked {
                None => return Ok(Outcome::Stopped),
                Some(Picked::Other(SKIP_FOR_NOW)) => return Ok(Outcome::SkippedForNow),
                Some(Picked::Other(TRANSFER)) => return Ok(Outcome::TransferBetweenOwnAccounts),
                Some(Picked::Other(PAID_FOR_GROUP)) => paid_for_group(row)?,
                Some(Picked::Other(_)) => repaid_by_person(row)?,
                Some(Picked::Category(pick)) => categorized(pick, row)?,
            };
            if let Some(outcome) = outcome {
                return Ok(outcome);
            }
        }
    }
}

fn categorized(pick: CategoryPick, row: &Row) -> Result<Option<Outcome>, KakeboError> {
    let Some(category) = completed_category(pick, row.categories, row.suggestion)? else {
        return Ok(None);
    };
    let Some(note) = Text::new("Note (optional)").prompt_skippable()? else {
        return Ok(None);
    };
    let note = Some(note.trim().to_string()).filter(|note| !note.is_empty());
    Ok(Some(Outcome::Categorized(Decision { category, note })))
}

fn candidate_label(candidate: &PaymentCandidate) -> String {
    let payment = &candidate.payment;
    let linked_mark = if candidate.is_linked {
        "  (already linked)"
    } else {
        ""
    };
    format!(
        "{}  {}  {}  [{}]  #{}{linked_mark}",
        payment.date, payment.total_amount, payment.description, payment.category.0, payment.id.0
    )
}

fn paid_for_group(row: &Row) -> Result<Option<Outcome>, KakeboError> {
    let candidates = candidates_likeliest_first(row.transaction, row.group_payments, row.links);
    let labels: Vec<String> = candidates.iter().map(candidate_label).collect();
    let options: Vec<&str> = [NEW_GROUP_PAYMENT]
        .into_iter()
        .chain(labels.iter().map(String::as_str))
        .collect();
    let first_is_likely = candidates
        .first()
        .is_some_and(PaymentCandidate::is_likely_match);
    let selection = Select::new("Which group payment", options)
        .with_starting_cursor(usize::from(first_is_likely))
        .prompt_skippable()?;
    let Some(selected) = selection else {
        return Ok(None);
    };
    if selected == NEW_GROUP_PAYMENT {
        let suggestion = GroupPaymentSuggestion {
            total_amount: -row.transaction.amount,
            ..GroupPaymentSuggestion::blank_on(row.transaction.booking_date)
        };
        let chosen = PromptCreator.create(&suggestion, row.people, row.categories)?;
        return Ok(chosen.map(Outcome::PaidForNewGroupPayment));
    }
    let chosen = candidates
        .iter()
        .zip(&labels)
        .find(|(_, label)| label.as_str() == selected);
    Ok(chosen.map(|(candidate, _)| Outcome::PaidForGroupPayment(candidate.payment.id.clone())))
}

fn position_of_person_named_in(counterparty: &str, people: &[Person]) -> Option<usize> {
    let counterparty = counterparty.to_lowercase();
    people.iter().position(|person| {
        let name = person.name.trim().to_lowercase();
        !name.is_empty() && counterparty.contains(&name)
    })
}

fn share_label(share: &ShareOfPerson) -> String {
    format!(
        "{}  {}  open {}  repaid before {}  #{}",
        share.date,
        share.description,
        share.open,
        share.repaid_without_transaction,
        share.payment.0
    )
}

fn split_summary(split: &RepaymentSplit) -> String {
    let newly_settled: Vec<String> = split
        .settled
        .iter()
        .map(|settled| format!("{} for #{}", settled.amount, settled.group_payment.0))
        .collect();
    format!(
        "recorded before: {}   newly repaid: {}   credit: {}",
        split.recorded_before,
        if newly_settled.is_empty() {
            "0".to_string()
        } else {
            newly_settled.join(", ")
        },
        split.credit
    )
}

fn repaid_by_person(row: &Row) -> Result<Option<Outcome>, KakeboError> {
    if row.people.is_empty() {
        println!("No people stored yet.");
        return Ok(None);
    }
    let people_labels: Vec<String> = row.people.iter().map(label_of).collect();
    let cursor = position_of_person_named_in(&row.transaction.counterparty, row.people)
        .unwrap_or(FIRST_OPTION);
    let selection = Select::new("From whom", people_labels.clone())
        .with_starting_cursor(cursor)
        .prompt_skippable()?;
    let from = row
        .people
        .iter()
        .zip(&people_labels)
        .find(|(_, label)| Some(*label) == selection.as_ref());
    let Some((person, _)) = from else {
        return Ok(None);
    };
    let shares = unsettled_shares_open_first(
        person.id,
        row.transaction.booking_date,
        row.group_payments,
        row.repayments,
        row.links,
    );
    let covered_shares = if shares.is_empty() {
        println!("{} has no open or unlinked share.", person.name);
        Vec::new()
    } else {
        let share_labels: Vec<String> = shares.iter().map(share_label).collect();
        let ticked =
            MultiSelect::new("Covers (space ticks)", share_labels.clone()).prompt_skippable()?;
        let Some(ticked) = ticked else {
            return Ok(None);
        };
        let is_ticked = |label: &String| ticked.contains(label);
        shares
            .into_iter()
            .zip(&share_labels)
            .filter(|(_, label)| is_ticked(label))
            .map(|(share, _)| share)
            .collect()
    };
    let split = RepaymentSplit::of(row.transaction.amount, &covered_shares);
    println!("{}", split_summary(&split));
    let confirmed = Confirm::new("Store repayment")
        .with_default(true)
        .prompt_skippable()?;
    if confirmed != Some(true) {
        return Ok(None);
    }
    Ok(Some(Outcome::RepaidBy {
        person: person.id,
        covered: covered_shares
            .into_iter()
            .map(|share| share.payment)
            .collect(),
    }))
}

fn position_or_first(options: &[&str], preselected: Option<&str>) -> usize {
    preselected
        .and_then(|preselected| options.iter().position(|option| *option == preselected))
        .unwrap_or(FIRST_OPTION)
}

enum CategoryPick {
    Known(Category),
    New,
}

enum Picked {
    Category(CategoryPick),
    Other(&'static str),
}

pub fn category(
    categories: &[Category],
    suggestion: Option<&Category>,
) -> Result<Option<Category>, KakeboError> {
    match top_level_pick(categories, suggestion, &[], None)? {
        Some(Picked::Category(pick)) => completed_category(pick, categories, suggestion),
        _ => Ok(None),
    }
}

fn unknown_suggestion<'suggestion>(
    categories: &[Category],
    suggestion: Option<&'suggestion Category>,
) -> Option<&'suggestion Category> {
    suggestion.filter(|suggested| !categories.contains(suggested))
}

fn top_level_pick(
    categories: &[Category],
    suggestion: Option<&Category>,
    other_options: &[&'static str],
    suggested_other_option: Option<&'static str>,
) -> Result<Option<Picked>, KakeboError> {
    let top_level = top_level_categories(categories);
    let options: Vec<&str> = top_level
        .iter()
        .map(|category| category.0.as_str())
        .chain([NEW_CATEGORY])
        .chain(other_options.iter().copied())
        .collect();
    let suggested_top_level =
        suggestion.map(|suggested| suggested.parent().unwrap_or(suggested.clone()));
    let preselected = match unknown_suggestion(categories, suggestion) {
        Some(_) => Some(NEW_CATEGORY),
        None => suggested_top_level
            .as_ref()
            .map(|category| category.0.as_str()),
    };
    let cursor = position_or_first(&options, suggested_other_option.or(preselected));
    let selection = Select::new("Category", options)
        .with_starting_cursor(cursor)
        .prompt_skippable()?;
    let Some(selected) = selection else {
        return Ok(None);
    };
    let other = other_options.iter().find(|option| **option == selected);
    Ok(Some(match (other, selected) {
        (Some(other), _) => Picked::Other(other),
        (None, NEW_CATEGORY) => Picked::Category(CategoryPick::New),
        (None, known) => Picked::Category(CategoryPick::Known(Category(known.to_string()))),
    }))
}

fn new_category(
    categories: &[Category],
    suggestion: Option<&Category>,
) -> Result<Option<Category>, KakeboError> {
    let mut new_category = Text::new("New category (or category/subcategory)");
    if let Some(unknown) = unknown_suggestion(categories, suggestion) {
        new_category = new_category.with_default(&unknown.0);
    }
    new_category
        .prompt_skippable()?
        .map(|name| Category::parse(&name))
        .transpose()
}

fn completed_category(
    pick: CategoryPick,
    categories: &[Category],
    suggestion: Option<&Category>,
) -> Result<Option<Category>, KakeboError> {
    let chosen = match pick {
        CategoryPick::Known(known) => Some(known),
        CategoryPick::New => new_category(categories, suggestion)?,
    };
    let Some(chosen) = chosen else {
        return Ok(None);
    };
    let subcategories = subcategories_of(categories, &chosen);
    if subcategories.is_empty() {
        return Ok(Some(chosen));
    }
    let suggested_here =
        suggestion.filter(|suggested| suggested.parent().as_ref() == Some(&chosen));
    subcategory(chosen, &subcategories, suggested_here)
}

fn subcategory(
    parent: Category,
    subcategories: &[Category],
    suggestion: Option<&Category>,
) -> Result<Option<Category>, KakeboError> {
    let options: Vec<&str> = [NO_SUBCATEGORY]
        .into_iter()
        .chain(subcategories.iter().map(Category::name_within_parent))
        .chain([NEW_SUBCATEGORY])
        .collect();
    let cursor = position_or_first(&options, suggestion.map(Category::name_within_parent));
    let selection = Select::new("Subcategory", options)
        .with_starting_cursor(cursor)
        .prompt_skippable()?;
    let Some(selected) = selection else {
        return Ok(None);
    };
    match selected {
        NO_SUBCATEGORY => Ok(Some(parent)),
        NEW_SUBCATEGORY => Text::new("New subcategory")
            .prompt_skippable()?
            .map(|name| parent.subcategory(&name))
            .transpose(),
        existing => Ok(Some(parent.subcategory(existing)?)),
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::Date;

    use super::*;
    use crate::{
        entries::group_payment::{GroupPayment, GroupPaymentId, PersonId, SettledAmount},
        group_payments::test_support::amount,
        test_support::category as category_named,
    };

    #[test]
    fn cursor_starts_on_preselected_option() {
        let options = ["groceries", "restaurant", NEW_CATEGORY];
        assert_eq!(position_or_first(&options, Some("restaurant")), 1);
    }

    #[test]
    fn cursor_starts_on_first_option_without_known_preselection() {
        let options = ["groceries", "restaurant", NEW_CATEGORY];
        assert_eq!(position_or_first(&options, None), FIRST_OPTION);
        assert_eq!(position_or_first(&options, Some("hobby")), FIRST_OPTION);
    }

    fn dinner() -> GroupPayment {
        GroupPayment {
            id: GroupPaymentId::in_year(2024, 17),
            date: Date::constant(2024, 6, 22),
            description: "Dinner".to_string(),
            category: category_named("Restaurant"),
            total_amount: amount("95.8"),
            raw_user_amount: amount("17.4"),
            shares: Vec::new(),
            v1_export_line: None,
        }
    }

    #[test]
    fn group_payment_label_ends_with_id_and_marks_linked_one() {
        let unlinked = PaymentCandidate {
            payment: dinner(),
            is_linked: false,
            has_paid_amount: true,
        };
        let linked = PaymentCandidate {
            is_linked: true,
            ..unlinked.clone()
        };

        assert_eq!(
            candidate_label(&unlinked),
            "2024-06-22  95.8  Dinner  [Restaurant]  #2024-17"
        );
        assert_eq!(
            candidate_label(&linked),
            "2024-06-22  95.8  Dinner  [Restaurant]  #2024-17  (already linked)"
        );
    }

    #[test]
    fn person_found_by_name_in_counterparty() {
        let people = ["Mama", "Linh"].map(|name| Person {
            id: PersonId(1),
            name: name.to_string(),
        });

        assert_eq!(position_of_person_named_in("LINH NGUYEN", &people), Some(1));
        assert_eq!(position_of_person_named_in("REWE Markt", &people), None);
    }

    #[test]
    fn share_and_split_shown_with_amounts() {
        let share = ShareOfPerson {
            payment: GroupPaymentId::in_year(2024, 17),
            date: Date::constant(2024, 6, 22),
            description: "Dinner".to_string(),
            open: amount("8.10"),
            repaid_without_transaction: amount("3"),
        };
        let split = RepaymentSplit {
            recorded_before: amount("3"),
            settled: vec![SettledAmount {
                group_payment: GroupPaymentId::in_year(2024, 17),
                amount: amount("8.10"),
            }],
            credit: amount("1.90"),
        };

        assert_eq!(
            share_label(&share),
            "2024-06-22  Dinner  open 8.10  repaid before 3  #2024-17"
        );
        assert_eq!(
            split_summary(&split),
            "recorded before: 3   newly repaid: 8.10 for #2024-17   credit: 1.90"
        );
    }
}

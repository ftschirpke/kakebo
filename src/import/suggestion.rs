use serde::{Deserialize, Serialize};

use crate::entries::transaction::Category;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RememberedChoice {
    pub counterparty: String,
    pub category: Category,
}

fn comparable(counterparty: &str) -> String {
    counterparty.trim().to_lowercase()
}

pub fn suggested_category<'choices>(
    choices_oldest_first: &'choices [RememberedChoice],
    counterparty: &str,
) -> Option<&'choices Category> {
    let wanted = comparable(counterparty);
    if wanted.is_empty() {
        return None;
    }
    choices_oldest_first
        .iter()
        .rev()
        .find(|choice| comparable(&choice.counterparty) == wanted)
        .map(|choice| &choice.category)
}

pub fn choice_to_remember(
    choices_oldest_first: &[RememberedChoice],
    counterparty: &str,
    chosen: &Category,
) -> Option<RememberedChoice> {
    let is_already_suggested =
        suggested_category(choices_oldest_first, counterparty) == Some(chosen);
    if is_already_suggested || comparable(counterparty).is_empty() {
        return None;
    }
    Some(RememberedChoice {
        counterparty: counterparty.trim().to_string(),
        category: chosen.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::category;

    fn choice(counterparty: &str, category_name: &str) -> RememberedChoice {
        RememberedChoice {
            counterparty: counterparty.to_string(),
            category: category(category_name),
        }
    }

    #[test]
    fn unknown_counterparty_has_no_suggestion() {
        let choices = [choice("Mensa", "canteen")];
        assert_eq!(suggested_category(&choices, "Vermieter"), None);
    }

    #[test]
    fn counterparty_matched_ignoring_case_and_surrounding_spaces() {
        let choices = [choice("REWE Markt GmbH", "groceries")];
        assert_eq!(
            suggested_category(&choices, " rewe markt gmbh "),
            Some(&category("groceries"))
        );
    }

    #[test]
    fn latest_choice_for_counterparty_suggested() {
        let choices = [
            choice("Amazon", "books"),
            choice("Mensa", "canteen"),
            choice("Amazon", "home & household"),
        ];
        assert_eq!(
            suggested_category(&choices, "Amazon"),
            Some(&category("home & household"))
        );
    }

    #[test]
    fn blank_counterparty_neither_suggested_nor_remembered() {
        let choices = [choice("", "fees")];
        assert_eq!(suggested_category(&choices, " "), None);
        assert_eq!(choice_to_remember(&[], " ", &category("fees")), None);
    }

    #[test]
    fn new_or_changed_choice_remembered() {
        let choices = [choice("Amazon", "books")];
        assert_eq!(
            choice_to_remember(&choices, "Mensa", &category("canteen")),
            Some(choice("Mensa", "canteen"))
        );
        assert_eq!(
            choice_to_remember(&choices, "Amazon", &category("home & household")),
            Some(choice("Amazon", "home & household"))
        );
    }

    #[test]
    fn confirmed_suggestion_not_remembered_again() {
        let choices = [choice("Amazon", "books")];
        assert_eq!(
            choice_to_remember(&choices, "amazon", &category("books")),
            None
        );
    }
}

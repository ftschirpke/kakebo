use serde::{Deserialize, Serialize};

use crate::entries::transaction::Category;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Remembered {
    Category(Category),
    Transfer {},
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RememberedChoice {
    pub counterparty: String,
    #[serde(flatten)]
    pub remembered: Remembered,
}

fn comparable(counterparty: &str) -> String {
    counterparty.trim().to_lowercase()
}

fn latest_choice<'choices>(
    choices_oldest_first: &'choices [RememberedChoice],
    counterparty: &str,
) -> Option<&'choices Remembered> {
    let wanted = comparable(counterparty);
    if wanted.is_empty() {
        return None;
    }
    choices_oldest_first
        .iter()
        .rev()
        .find(|choice| comparable(&choice.counterparty) == wanted)
        .map(|choice| &choice.remembered)
}

pub fn suggested_category<'choices>(
    choices_oldest_first: &'choices [RememberedChoice],
    counterparty: &str,
) -> Option<&'choices Category> {
    match latest_choice(choices_oldest_first, counterparty) {
        Some(Remembered::Category(category)) => Some(category),
        _ => None,
    }
}

pub fn is_transfer_suggested(
    choices_oldest_first: &[RememberedChoice],
    counterparty: &str,
) -> bool {
    latest_choice(choices_oldest_first, counterparty) == Some(&Remembered::Transfer {})
}

pub fn choice_to_remember(
    choices_oldest_first: &[RememberedChoice],
    counterparty: &str,
    chosen: Remembered,
) -> Option<RememberedChoice> {
    let is_already_suggested = latest_choice(choices_oldest_first, counterparty) == Some(&chosen);
    if is_already_suggested || comparable(counterparty).is_empty() {
        return None;
    }
    Some(RememberedChoice {
        counterparty: counterparty.trim().to_string(),
        remembered: chosen,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::category;

    fn chosen(category_name: &str) -> Remembered {
        Remembered::Category(category(category_name))
    }

    fn choice(counterparty: &str, category_name: &str) -> RememberedChoice {
        RememberedChoice {
            counterparty: counterparty.to_string(),
            remembered: chosen(category_name),
        }
    }

    fn transfer_choice(counterparty: &str) -> RememberedChoice {
        RememberedChoice {
            counterparty: counterparty.to_string(),
            remembered: Remembered::Transfer {},
        }
    }

    #[test]
    fn unknown_counterparty_has_no_suggestion() {
        let choices = [choice("Mensa", "canteen")];
        assert_eq!(suggested_category(&choices, "Vermieter"), None);
        assert!(!is_transfer_suggested(&choices, "Vermieter"));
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
        let choices = [choice("", "fees"), transfer_choice("")];
        assert_eq!(suggested_category(&choices, " "), None);
        assert!(!is_transfer_suggested(&choices, " "));
        assert_eq!(choice_to_remember(&[], " ", chosen("fees")), None);
    }

    #[test]
    fn new_or_changed_choice_remembered() {
        let choices = [choice("Amazon", "books")];
        assert_eq!(
            choice_to_remember(&choices, "Mensa", chosen("canteen")),
            Some(choice("Mensa", "canteen"))
        );
        assert_eq!(
            choice_to_remember(&choices, "Amazon", chosen("home & household")),
            Some(choice("Amazon", "home & household"))
        );
    }

    #[test]
    fn confirmed_suggestion_not_remembered_again() {
        let choices = [choice("Amazon", "books"), transfer_choice("PayPal")];
        assert_eq!(
            choice_to_remember(&choices, "amazon", chosen("books")),
            None
        );
        assert_eq!(
            choice_to_remember(&choices, "paypal", Remembered::Transfer {}),
            None
        );
    }

    #[test]
    fn latest_of_transfer_and_category_suggested() {
        let became_transfer = [choice("PayPal", "shopping"), transfer_choice("PayPal")];
        let became_category = [transfer_choice("PayPal"), choice("PayPal", "shopping")];

        assert!(is_transfer_suggested(&became_transfer, "paypal"));
        assert_eq!(suggested_category(&became_transfer, "PayPal"), None);
        assert!(!is_transfer_suggested(&became_category, "PayPal"));
        assert_eq!(
            suggested_category(&became_category, "PayPal"),
            Some(&category("shopping"))
        );
    }

    #[test]
    fn stored_lines_keep_format_of_category_choices() {
        let category_line = r#"{"counterparty":"REWE","category":"groceries"}"#;
        let transfer_line = r#"{"counterparty":"PayPal","transfer":{}}"#;

        assert_eq!(
            serde_json::from_str::<RememberedChoice>(category_line).unwrap(),
            choice("REWE", "groceries")
        );
        assert_eq!(
            serde_json::to_string(&choice("REWE", "groceries")).unwrap(),
            category_line
        );
        assert_eq!(
            serde_json::from_str::<RememberedChoice>(transfer_line).unwrap(),
            transfer_choice("PayPal")
        );
        assert_eq!(
            serde_json::to_string(&transfer_choice("PayPal")).unwrap(),
            transfer_line
        );
    }
}

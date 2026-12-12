use inquire::{Select, Text};

use super::Decider;
use crate::{
    entries::transaction::{
        subcategories_of, top_level_categories, BankTransaction, Category, Decision,
    },
    errors::KakeboError,
};

const NEW_CATEGORY: &str = "Add new category";
const NO_SUBCATEGORY: &str = "No subcategory";
const NEW_SUBCATEGORY: &str = "Add new subcategory";
const FIRST_OPTION: usize = 0;

pub struct PromptDecider;

impl Decider for PromptDecider {
    fn decide(
        &mut self,
        transaction: &BankTransaction,
        categories: &[Category],
        suggestion: Option<&Category>,
    ) -> Result<Option<Decision>, KakeboError> {
        println!("\n{transaction}");
        let Some(category) = category(categories, suggestion)? else {
            return Ok(None);
        };
        let Some(note) = Text::new("Note (optional)").prompt_skippable()? else {
            return Ok(None);
        };
        let note = Some(note.trim().to_string()).filter(|note| !note.is_empty());
        Ok(Some(Decision { category, note }))
    }
}

fn position_or_first(options: &[&str], preselected: Option<&str>) -> usize {
    preselected
        .and_then(|preselected| options.iter().position(|option| *option == preselected))
        .unwrap_or(FIRST_OPTION)
}

fn category(
    categories: &[Category],
    suggestion: Option<&Category>,
) -> Result<Option<Category>, KakeboError> {
    let Some(chosen) = top_level_category(categories, suggestion)? else {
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

fn top_level_category(
    categories: &[Category],
    suggestion: Option<&Category>,
) -> Result<Option<Category>, KakeboError> {
    let top_level = top_level_categories(categories);
    let options: Vec<&str> = top_level
        .iter()
        .map(|category| category.0.as_str())
        .chain([NEW_CATEGORY])
        .collect();
    let suggested_top_level =
        suggestion.map(|suggested| suggested.parent().unwrap_or(suggested.clone()));
    let preselected = suggested_top_level
        .as_ref()
        .map(|category| category.0.as_str());
    let cursor = position_or_first(&options, preselected);
    let selection = Select::new("Category", options)
        .with_starting_cursor(cursor)
        .prompt_skippable()?;
    let Some(selected) = selection else {
        return Ok(None);
    };
    if selected != NEW_CATEGORY {
        return Ok(Some(Category(selected.to_string())));
    }
    Text::new("New category (or category/subcategory)")
        .prompt_skippable()?
        .map(|name| Category::parse(&name))
        .transpose()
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
    use super::*;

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
}

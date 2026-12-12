use inquire::{Select, Text};

use super::Decider;
use crate::{
    entries::transaction::{BankTransaction, Category, Decision},
    errors::KakeboError,
};

const NEW_CATEGORY: &str = "Add new category";

pub struct PromptDecider;

impl Decider for PromptDecider {
    fn decide(
        &mut self,
        transaction: &BankTransaction,
        categories: &[Category],
    ) -> Result<Option<Decision>, KakeboError> {
        println!("\n{transaction}");
        let Some(category) = category(categories)? else {
            return Ok(None);
        };
        let Some(note) = Text::new("Note (optional)").prompt_skippable()? else {
            return Ok(None);
        };
        let note = Some(note.trim().to_string()).filter(|note| !note.is_empty());
        Ok(Some(Decision { category, note }))
    }
}

fn category(categories: &[Category]) -> Result<Option<Category>, KakeboError> {
    let options: Vec<&str> = categories
        .iter()
        .map(|category| category.0.as_str())
        .chain([NEW_CATEGORY])
        .collect();
    let Some(selected) = Select::new("Category", options).prompt_skippable()? else {
        return Ok(None);
    };
    if selected != NEW_CATEGORY {
        return Ok(Some(Category(selected.to_string())));
    }
    let new_name = Text::new("New category").prompt_skippable()?;
    Ok(new_name
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .map(Category))
}

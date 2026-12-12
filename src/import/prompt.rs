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
    let Some(chosen) = top_level_category(categories)? else {
        return Ok(None);
    };
    let subcategories = subcategories_of(categories, &chosen);
    if subcategories.is_empty() {
        return Ok(Some(chosen));
    }
    subcategory(chosen, &subcategories)
}

fn top_level_category(categories: &[Category]) -> Result<Option<Category>, KakeboError> {
    let top_level = top_level_categories(categories);
    let options: Vec<&str> = top_level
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
    Text::new("New category (or category/subcategory)")
        .prompt_skippable()?
        .map(|name| Category::parse(&name))
        .transpose()
}

fn subcategory(
    parent: Category,
    subcategories: &[Category],
) -> Result<Option<Category>, KakeboError> {
    let options: Vec<&str> = [NO_SUBCATEGORY]
        .into_iter()
        .chain(subcategories.iter().map(Category::name_within_parent))
        .chain([NEW_SUBCATEGORY])
        .collect();
    let Some(selected) = Select::new("Subcategory", options).prompt_skippable()? else {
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

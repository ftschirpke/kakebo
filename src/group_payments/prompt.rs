use std::str::FromStr;

use inquire::{Select, Text};
use jiff::civil::Date;
use rust_decimal::Decimal;

use super::{
    ChosenGroupPayment, ChosenPerson, ChosenShare, Creator, GroupPaymentSuggestion,
    SuggestedPerson, SuggestedShare,
};
use crate::{
    entries::{group_payment::Person, transaction::Category},
    errors::KakeboError,
    import::prompt::category,
};

const ACCEPT: &str = "Accept";
const EDIT: &str = "Edit";
const NEW_PERSON: &str = "New person";
const NO_FURTHER_PERSON: &str = "No further person";
const UNKNOWN_PERSON: &str = "?";

pub struct PromptCreator;

impl Creator for PromptCreator {
    fn create(
        &mut self,
        suggestion: &GroupPaymentSuggestion,
        people: &[Person],
        categories: &[Category],
    ) -> Result<Option<ChosenGroupPayment>, KakeboError> {
        let is_blank = suggestion.description.is_empty();
        let edits = if is_blank {
            true
        } else {
            println!("\n{}", summary(suggestion, people));
            match Select::new("Group payment", vec![ACCEPT, EDIT]).prompt_skippable()? {
                Some(choice) => choice == EDIT,
                None => return Ok(None),
            }
        };
        if edits {
            edited(suggestion, people, categories)
        } else {
            accepted(suggestion, people, categories)
        }
    }
}

fn name_of(person: &SuggestedPerson, people: &[Person]) -> String {
    match person {
        SuggestedPerson::Named(name) => name.clone(),
        SuggestedPerson::Known(id) => people
            .iter()
            .find(|known| known.id == *id)
            .map_or(UNKNOWN_PERSON.to_string(), |known| known.name.clone()),
    }
}

fn summary(suggestion: &GroupPaymentSuggestion, people: &[Person]) -> String {
    let category = suggestion
        .category
        .as_ref()
        .map_or("", |category| category.0.as_str());
    let shares: Vec<String> = suggestion
        .shares
        .iter()
        .map(|share| format!("{} {}", name_of(&share.person, people), share.raw_amount))
        .collect();
    format!(
        "{}  {}  {}  [{}]\nme {}, {}",
        suggestion.date,
        suggestion.total_amount,
        suggestion.description,
        category,
        suggestion.raw_user_amount,
        shares.join(", ")
    )
}

pub fn label_of(person: &Person) -> String {
    format!("{} (#{})", person.name, person.id.0)
}

fn chosen_person(
    question: &str,
    suggested: Option<&SuggestedPerson>,
    people: &[Person],
    extra_first_option: Option<&str>,
) -> Result<Option<Option<ChosenPerson>>, KakeboError> {
    let labels: Vec<String> = people.iter().map(label_of).collect();
    let options: Vec<&str> = extra_first_option
        .into_iter()
        .chain(labels.iter().map(String::as_str))
        .chain([NEW_PERSON])
        .collect();
    let suggested_name = suggested.map(|person| name_of(person, people));
    let suggested_position = match suggested {
        Some(SuggestedPerson::Known(id)) => people.iter().position(|known| known.id == *id),
        Some(SuggestedPerson::Named(name)) => people.iter().position(|known| known.name == *name),
        None => None,
    };
    let cursor = match (suggested, suggested_position) {
        (_, Some(position)) => position + extra_first_option.iter().count(),
        (Some(_), None) => options.len() - 1,
        (None, None) => 0,
    };
    let selection = Select::new(question, options)
        .with_starting_cursor(cursor)
        .prompt_skippable()?;
    let Some(selected) = selection else {
        return Ok(None);
    };
    if Some(selected) == extra_first_option {
        return Ok(Some(None));
    }
    if selected != NEW_PERSON {
        let known = people
            .iter()
            .zip(&labels)
            .find(|(_, label)| label.as_str() == selected);
        return Ok(known.map(|(person, _)| Some(ChosenPerson::Known(person.id))));
    }
    let mut name = Text::new("Name");
    if let Some(suggested_name) = &suggested_name {
        name = name.with_default(suggested_name);
    }
    Ok(name
        .prompt_skippable()?
        .map(|name| Some(ChosenPerson::New(name.trim().to_string()))))
}

fn parsed_until_valid<Value: FromStr>(
    question: &str,
    default: &str,
    normalised: fn(&str) -> String,
) -> Result<Option<Value>, KakeboError> {
    loop {
        let Some(answer) = Text::new(question)
            .with_default(default)
            .prompt_skippable()?
        else {
            return Ok(None);
        };
        match normalised(answer.trim()).parse() {
            Ok(value) => return Ok(Some(value)),
            Err(_) => println!("Not valid: {answer}"),
        }
    }
}

fn with_decimal_point(amount: &str) -> String {
    amount.replace(',', ".")
}

fn amount(question: &str, default: Decimal) -> Result<Option<Decimal>, KakeboError> {
    parsed_until_valid(question, &default.to_string(), with_decimal_point)
}

fn date(default: Date) -> Result<Option<Date>, KakeboError> {
    parsed_until_valid("Date (YYYY-MM-DD)", &default.to_string(), str::to_string)
}

fn accepted(
    suggestion: &GroupPaymentSuggestion,
    people: &[Person],
    categories: &[Category],
) -> Result<Option<ChosenGroupPayment>, KakeboError> {
    let known_category = suggestion
        .category
        .as_ref()
        .filter(|suggested| categories.contains(suggested));
    let chosen_category = match known_category {
        Some(known) => known.clone(),
        None => match category(categories, suggestion.category.as_ref())? {
            Some(chosen) => chosen,
            None => return Ok(None),
        },
    };
    let mut shares = Vec::new();
    for (position, share) in suggestion.shares.iter().enumerate() {
        let person = match &share.person {
            SuggestedPerson::Known(id) => ChosenPerson::Known(*id),
            named => {
                let question = format!("Who is {}?", name_of(named, people));
                match chosen_person(&question, Some(named), people, None)? {
                    Some(Some(chosen)) => chosen,
                    _ => return Ok(None),
                }
            }
        };
        shares.push(ChosenShare {
            person,
            raw_amount: share.raw_amount,
            already_repaid: share.already_repaid,
            position_in_suggestion: Some(position),
        });
    }
    Ok(Some(ChosenGroupPayment {
        date: suggestion.date,
        description: suggestion.description.clone(),
        category: chosen_category,
        total_amount: suggestion.total_amount,
        raw_user_amount: suggestion.raw_user_amount,
        shares,
    }))
}

fn edited_share(
    share: &SuggestedShare,
    position: usize,
    people: &[Person],
) -> Result<Option<ChosenShare>, KakeboError> {
    let name = name_of(&share.person, people);
    let question = format!("Who is {name}?");
    let Some(Some(person)) = chosen_person(&question, Some(&share.person), people, None)? else {
        return Ok(None);
    };
    let Some(raw_amount) = amount(&format!("Raw amount of {name}"), share.raw_amount)? else {
        return Ok(None);
    };
    Ok(Some(ChosenShare {
        person,
        raw_amount,
        already_repaid: share.already_repaid,
        position_in_suggestion: Some(position),
    }))
}

fn further_share(people: &[Person]) -> Result<Option<Option<ChosenShare>>, KakeboError> {
    let person = match chosen_person("Further person", None, people, Some(NO_FURTHER_PERSON))? {
        Some(Some(person)) => person,
        Some(None) => return Ok(Some(None)),
        None => return Ok(None),
    };
    let Some(raw_amount) = amount("Raw amount", Decimal::ZERO)? else {
        return Ok(None);
    };
    Ok(Some(Some(ChosenShare {
        person,
        raw_amount,
        already_repaid: Decimal::ZERO,
        position_in_suggestion: None,
    })))
}

fn edited(
    suggestion: &GroupPaymentSuggestion,
    people: &[Person],
    categories: &[Category],
) -> Result<Option<ChosenGroupPayment>, KakeboError> {
    let Some(chosen_date) = date(suggestion.date)? else {
        return Ok(None);
    };
    let Some(description) = Text::new("Description")
        .with_default(&suggestion.description)
        .prompt_skippable()?
    else {
        return Ok(None);
    };
    let Some(chosen_category) = category(categories, suggestion.category.as_ref())? else {
        return Ok(None);
    };
    let Some(total_amount) = amount("Total paid", suggestion.total_amount)? else {
        return Ok(None);
    };
    let Some(raw_user_amount) = amount("My raw amount", suggestion.raw_user_amount)? else {
        return Ok(None);
    };
    let mut shares = Vec::new();
    for (position, share) in suggestion.shares.iter().enumerate() {
        match edited_share(share, position, people)? {
            Some(share) => shares.push(share),
            None => return Ok(None),
        }
    }
    loop {
        match further_share(people)? {
            Some(Some(share)) => shares.push(share),
            Some(None) => break,
            None => return Ok(None),
        }
    }
    shares.retain(|share| !share.raw_amount.is_zero());
    Ok(Some(ChosenGroupPayment {
        date: chosen_date,
        description: description.trim().to_string(),
        category: chosen_category,
        total_amount,
        raw_user_amount,
        shares,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        entries::group_payment::PersonId, group_payments::test_support::amount as decimal,
        test_support::category as category_named,
    };

    #[test]
    fn summary_shows_names_of_known_and_named_people() {
        let people = [Person {
            id: PersonId(1),
            name: "Linh".to_string(),
        }];
        let share = |person| SuggestedShare {
            person,
            raw_amount: decimal("7"),
            already_repaid: Decimal::ZERO,
        };
        let suggestion = GroupPaymentSuggestion {
            date: Date::constant(2024, 6, 22),
            description: "Dinner".to_string(),
            category: Some(category_named("Restaurant")),
            total_amount: decimal("40"),
            raw_user_amount: decimal("17.4"),
            shares: vec![
                share(SuggestedPerson::Known(PersonId(1))),
                share(SuggestedPerson::Named("Mama".to_string())),
            ],
        };

        assert_eq!(
            summary(&suggestion, &people),
            "2024-06-22  40  Dinner  [Restaurant]\nme 17.4, Linh 7, Mama 7"
        );
    }

    #[test]
    fn amount_with_decimal_comma_understood() {
        assert_eq!(
            with_decimal_point("12,50").parse::<Decimal>().unwrap(),
            decimal("12.50")
        );
    }
}

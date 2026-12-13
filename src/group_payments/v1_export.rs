use std::collections::{HashMap, HashSet};

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::Deserialize;

use super::{
    store, ChosenGroupPayment, Creator, GroupPaymentSuggestion, SuggestedPerson, SuggestedShare,
};
use crate::{
    entries::{
        group_payment::{GroupPayment, Person, PersonId},
        transaction::Category,
    },
    errors::KakeboError,
    file_management::FileManager,
    vault::Vault,
};

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum V1Category {
    Named(String),
    Other {
        #[serde(rename = "Other")]
        name: String,
    },
}

impl V1Category {
    fn name(&self) -> &str {
        match self {
            V1Category::Named(name) | V1Category::Other { name } => name,
        }
    }
}

#[derive(Debug, Deserialize)]
struct V1Info {
    category: V1Category,
    description: String,
    date: Date,
}

#[derive(Debug, Deserialize)]
struct V1GroupExpense {
    info: V1Info,
    raw_user_amount: Decimal,
    people: Vec<String>,
    raw_amounts: Vec<Decimal>,
    total_amount: Decimal,
    paid_amounts: Vec<Option<Decimal>>,
}

impl V1GroupExpense {
    fn parsed(line: &str, line_number: usize) -> Result<Self, KakeboError> {
        let expense: Self =
            serde_json::from_str(line).map_err(|source| KakeboError::JsonlRecord {
                line_number,
                source,
            })?;
        let person_count = expense.people.len();
        if expense.raw_amounts.len() != person_count || expense.paid_amounts.len() != person_count {
            return Err(KakeboError::InvalidArgument(format!(
                "line {line_number}: different numbers of people and amounts"
            )));
        }
        Ok(expense)
    }
}

#[derive(Default)]
struct ChoicesOfThisRun {
    person_of_v1_name: HashMap<String, PersonId>,
    category_of_v1_name: HashMap<String, Category>,
}

impl ChoicesOfThisRun {
    fn suggestion_for(
        &self,
        expense: &V1GroupExpense,
    ) -> Result<GroupPaymentSuggestion, KakeboError> {
        let v1_category = expense.info.category.name();
        let category = match self.category_of_v1_name.get(v1_category) {
            Some(chosen_before) => chosen_before.clone(),
            None => Category::parse(v1_category)?,
        };
        let shares = expense
            .people
            .iter()
            .zip(&expense.raw_amounts)
            .zip(&expense.paid_amounts)
            .map(|((name, raw_amount), paid)| SuggestedShare {
                person: match self.person_of_v1_name.get(name) {
                    Some(chosen_before) => SuggestedPerson::Known(*chosen_before),
                    None => SuggestedPerson::Named(name.clone()),
                },
                raw_amount: *raw_amount,
                already_repaid: paid.unwrap_or_default(),
            })
            .collect();
        Ok(GroupPaymentSuggestion {
            date: expense.info.date,
            description: expense.info.description.clone(),
            category: Some(category),
            total_amount: expense.total_amount,
            raw_user_amount: expense.raw_user_amount,
            shares,
        })
    }

    fn remember(
        &mut self,
        expense: &V1GroupExpense,
        chosen: &ChosenGroupPayment,
        stored: &GroupPayment,
    ) {
        self.category_of_v1_name.insert(
            expense.info.category.name().to_string(),
            chosen.category.clone(),
        );
        for (chosen_share, stored_share) in chosen.shares.iter().zip(&stored.shares) {
            let v1_name = chosen_share
                .position_in_suggestion
                .and_then(|position| expense.people.get(position));
            if let Some(v1_name) = v1_name {
                self.person_of_v1_name
                    .insert(v1_name.clone(), stored_share.person);
            }
        }
    }
}

fn stored_v1_export_lines(
    manager: &mut FileManager,
    vault: &Vault,
) -> Result<HashSet<String>, KakeboError> {
    let mut lines = HashSet::new();
    for year_file in vault.group_payment_files()? {
        let stored = manager.records::<GroupPayment>(&year_file)?;
        lines.extend(
            stored
                .iter()
                .filter_map(|payment| payment.v1_export_line.clone()),
        );
    }
    Ok(lines)
}

#[derive(Debug, PartialEq, Eq)]
pub struct ImportedGroupPayments {
    pub imported: usize,
    pub already_stored: usize,
    pub left_for_next_time: usize,
}

pub fn import_until_creator_stops(
    manager: &mut FileManager,
    vault: &Vault,
    export: &str,
    creator: &mut dyn Creator,
) -> Result<ImportedGroupPayments, KakeboError> {
    let already_stored_lines = stored_v1_export_lines(manager, vault)?;
    let numbered_lines = export.lines().map(str::trim).zip(1..);
    let (already_stored, not_yet_stored): (Vec<_>, Vec<_>) = numbered_lines
        .filter(|(line, _)| !line.is_empty())
        .partition(|(line, _)| already_stored_lines.contains(*line));
    let mut choices = ChoicesOfThisRun::default();
    let mut imported = 0;
    for (line, line_number) in &not_yet_stored {
        let expense = V1GroupExpense::parsed(line, *line_number)?;
        let suggestion = choices.suggestion_for(&expense)?;
        let people = manager.records::<Person>(&vault.people)?.to_vec();
        let categories = manager.records::<Category>(&vault.categories)?.to_vec();
        let Some(chosen) = creator.create(&suggestion, &people, &categories)? else {
            break;
        };
        let stored = store(manager, vault, chosen.clone(), Some(line.to_string()))?;
        choices.remember(&expense, &chosen, &stored);
        imported += 1;
    }
    Ok(ImportedGroupPayments {
        imported,
        already_stored: already_stored.len(),
        left_for_next_time: not_yet_stored.len() - imported,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        entries::group_payment::Repayment,
        file_management::CacheLimits,
        group_payments::test_support::{amount, AcceptingCreator},
        test_support::{category, TestDirectory},
    };

    const DINNER: &str = concat!(
        r#"{"info":{"category":"Restaurant","description":"Dinner","date":"2024-06-22","#,
        r#""creation_date":"2024-06-22"},"raw_user_amount":"17.4","#,
        r#""people":["Jascha","Mama"],"raw_amounts":["7","10"],"#,
        r#""total_amount":"40","paid_amounts":["8.14",null]}"#,
    );
    const BREAKFAST: &str = concat!(
        r#"{"info":{"category":{"Other":"Bakery"},"description":"Breakfast","#,
        r#""date":"2025-01-03","creation_date":"2025-01-04"},"raw_user_amount":"3","#,
        r#""people":["Mama"],"raw_amounts":["3"],"total_amount":"6","paid_amounts":["0"]}"#,
    );
    const ALL_ENTRIES: usize = 2;

    fn export() -> String {
        format!("{DINNER}\n\n{BREAKFAST}\n")
    }

    #[test]
    fn export_entries_offered_as_suggestions_and_stored_per_year() {
        let directory = TestDirectory::new("v1-export-import");
        let vault = Vault::in_directory(directory.path());
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut creator = AcceptingCreator::accepting(ALL_ENTRIES);

        let counts =
            import_until_creator_stops(&mut manager, &vault, &export(), &mut creator).unwrap();

        let dinner_file = vault.group_payments_of_year(Date::constant(2024, 1, 1));
        let breakfast_file = vault.group_payments_of_year(Date::constant(2025, 1, 1));
        let dinner = manager.records::<GroupPayment>(&dinner_file).unwrap()[0].clone();
        let breakfast = manager.records::<GroupPayment>(&breakfast_file).unwrap()[0].clone();
        assert_eq!(counts.imported, 2);
        assert_eq!(dinner.category, category("Restaurant"));
        assert_eq!(dinner.total_amount, amount("40"));
        assert_eq!(dinner.v1_export_line.as_deref(), Some(DINNER));
        assert_eq!(breakfast.category, category("Bakery"));
        assert_eq!(
            manager
                .records::<Repayment>(&vault.repayments_of_year(dinner.date))
                .unwrap()[0]
                .amount,
            amount("8.14")
        );
    }

    #[test]
    fn renamed_person_suggested_as_known_for_later_entries() {
        let directory = TestDirectory::new("v1-export-rename");
        let vault = Vault::in_directory(directory.path());
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut creator = AcceptingCreator::accepting(ALL_ENTRIES);
        creator.renamed_people = vec![("Mama", "Mom")];

        import_until_creator_stops(&mut manager, &vault, &export(), &mut creator).unwrap();

        let people = manager.records::<Person>(&vault.people).unwrap().to_vec();
        let names: Vec<&str> = people.iter().map(|person| person.name.as_str()).collect();
        assert_eq!(names, ["Jascha", "Mom"]);
        assert_eq!(
            creator.seen[1].shares[0].person,
            SuggestedPerson::Known(people[1].id)
        );
    }

    #[test]
    fn stopped_import_continues_at_first_entry_not_stored() {
        let directory = TestDirectory::new("v1-export-resume");
        let vault = Vault::in_directory(directory.path());
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mut stopping_after_first = AcceptingCreator::accepting(1);
        let mut accepting_rest = AcceptingCreator::accepting(ALL_ENTRIES);

        let first_run =
            import_until_creator_stops(&mut manager, &vault, &export(), &mut stopping_after_first)
                .unwrap();
        let second_run =
            import_until_creator_stops(&mut manager, &vault, &export(), &mut accepting_rest)
                .unwrap();

        assert_eq!(
            first_run,
            ImportedGroupPayments {
                imported: 1,
                already_stored: 0,
                left_for_next_time: 1
            }
        );
        assert_eq!(
            second_run,
            ImportedGroupPayments {
                imported: 1,
                already_stored: 1,
                left_for_next_time: 0
            }
        );
        assert_eq!(accepting_rest.seen[0].description, "Breakfast");
    }

    #[test]
    fn entry_with_missing_amount_rejected() {
        let directory = TestDirectory::new("v1-export-mismatch");
        let vault = Vault::in_directory(directory.path());
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let mismatched = DINNER.replace(r#"["7","10"]"#, r#"["7"]"#);

        let imported = import_until_creator_stops(
            &mut manager,
            &vault,
            &mismatched,
            &mut AcceptingCreator::accepting(ALL_ENTRIES),
        );

        assert!(matches!(imported, Err(KakeboError::InvalidArgument(_))));
    }
}

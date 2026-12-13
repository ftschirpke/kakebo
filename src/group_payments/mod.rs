use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::{
    entries::{
        group_payment::{
            GroupPayment, GroupPaymentId, Person, PersonId, Repayment, SettledAmount, Share,
        },
        transaction::Category,
    },
    errors::KakeboError,
    file_management::FileManager,
    import::add_category_with_parent,
    vault::Vault,
};

pub mod links;
pub mod prompt;
pub mod v1_export;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestedPerson {
    Known(PersonId),
    Named(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedShare {
    pub person: SuggestedPerson,
    pub raw_amount: Decimal,
    pub already_repaid: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupPaymentSuggestion {
    pub date: Date,
    pub description: String,
    pub category: Option<Category>,
    pub total_amount: Decimal,
    pub raw_user_amount: Decimal,
    pub shares: Vec<SuggestedShare>,
}

impl GroupPaymentSuggestion {
    pub fn blank_on(date: Date) -> Self {
        Self {
            date,
            description: String::new(),
            category: None,
            total_amount: Decimal::ZERO,
            raw_user_amount: Decimal::ZERO,
            shares: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChosenPerson {
    Known(PersonId),
    New(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChosenShare {
    pub person: ChosenPerson,
    pub raw_amount: Decimal,
    pub already_repaid: Decimal,
    pub position_in_suggestion: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChosenGroupPayment {
    pub date: Date,
    pub description: String,
    pub category: Category,
    pub total_amount: Decimal,
    pub raw_user_amount: Decimal,
    pub shares: Vec<ChosenShare>,
}

pub trait Creator {
    fn create(
        &mut self,
        suggestion: &GroupPaymentSuggestion,
        people: &[Person],
        categories: &[Category],
    ) -> Result<Option<ChosenGroupPayment>, KakeboError>;
}

fn new_person(
    manager: &mut FileManager,
    vault: &Vault,
    name: &str,
) -> Result<PersonId, KakeboError> {
    let known_count = manager.records::<Person>(&vault.people)?.len();
    let id = PersonId(known_count as u32 + 1);
    let person = Person {
        id,
        name: name.trim().to_string(),
    };
    manager.append(&vault.people, person)?;
    Ok(id)
}

pub fn store(
    manager: &mut FileManager,
    vault: &Vault,
    chosen: ChosenGroupPayment,
    v1_export_line: Option<String>,
) -> Result<GroupPayment, KakeboError> {
    let payment = add_unsaved(manager, vault, chosen, v1_export_line)?;
    manager.save_all()?;
    Ok(payment)
}

pub fn add_unsaved(
    manager: &mut FileManager,
    vault: &Vault,
    chosen: ChosenGroupPayment,
    v1_export_line: Option<String>,
) -> Result<GroupPayment, KakeboError> {
    let year_file = vault.group_payments_of_year(chosen.date);
    let position_in_year = manager.records::<GroupPayment>(&year_file)?.len() + 1;
    let id = GroupPaymentId::in_year(chosen.date.year(), position_in_year);
    let mut shares = Vec::new();
    for share in &chosen.shares {
        let person = match &share.person {
            ChosenPerson::Known(id) => *id,
            ChosenPerson::New(name) => new_person(manager, vault, name)?,
        };
        shares.push(Share {
            person,
            raw_amount: share.raw_amount,
        });
        if !share.already_repaid.is_zero() {
            let repayment = Repayment {
                date: chosen.date,
                person,
                amount: share.already_repaid,
                transaction: None,
                settled: vec![SettledAmount {
                    group_payment: id.clone(),
                    amount: share.already_repaid,
                }],
            };
            manager.append(&vault.repayments_of_year(chosen.date), repayment)?;
        }
    }
    add_category_with_parent(manager, &vault.categories, &chosen.category)?;
    let payment = GroupPayment {
        id,
        date: chosen.date,
        description: chosen.description,
        category: chosen.category,
        total_amount: chosen.total_amount,
        raw_user_amount: chosen.raw_user_amount,
        shares,
        v1_export_line,
    };
    manager.append(&year_file, payment.clone())?;
    Ok(payment)
}

pub fn create_and_store(
    manager: &mut FileManager,
    vault: &Vault,
    suggestion: &GroupPaymentSuggestion,
    creator: &mut dyn Creator,
) -> Result<Option<GroupPayment>, KakeboError> {
    let people = manager.records::<Person>(&vault.people)?.to_vec();
    let categories = manager.records::<Category>(&vault.categories)?.to_vec();
    match creator.create(suggestion, &people, &categories)? {
        Some(chosen) => Ok(Some(store(manager, vault, chosen, None)?)),
        None => Ok(None),
    }
}

#[cfg(test)]
pub mod test_support {
    use std::str::FromStr;

    use super::*;

    pub fn amount(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    pub struct AcceptingCreator {
        pub accepted_before_stop: usize,
        pub renamed_people: Vec<(&'static str, &'static str)>,
        pub seen: Vec<GroupPaymentSuggestion>,
    }

    impl AcceptingCreator {
        pub fn accepting(accepted_before_stop: usize) -> Self {
            Self {
                accepted_before_stop,
                renamed_people: Vec::new(),
                seen: Vec::new(),
            }
        }

        fn chosen_name(&self, suggested_name: &str) -> String {
            self.renamed_people
                .iter()
                .find(|(from, _)| *from == suggested_name)
                .map_or(suggested_name, |(_, to)| to)
                .to_string()
        }
    }

    impl Creator for AcceptingCreator {
        fn create(
            &mut self,
            suggestion: &GroupPaymentSuggestion,
            _people: &[Person],
            _categories: &[Category],
        ) -> Result<Option<ChosenGroupPayment>, KakeboError> {
            if self.seen.len() == self.accepted_before_stop {
                return Ok(None);
            }
            self.seen.push(suggestion.clone());
            let shares = suggestion
                .shares
                .iter()
                .enumerate()
                .map(|(position, share)| ChosenShare {
                    person: match &share.person {
                        SuggestedPerson::Known(id) => ChosenPerson::Known(*id),
                        SuggestedPerson::Named(name) => ChosenPerson::New(self.chosen_name(name)),
                    },
                    raw_amount: share.raw_amount,
                    already_repaid: share.already_repaid,
                    position_in_suggestion: Some(position),
                })
                .collect();
            Ok(Some(ChosenGroupPayment {
                date: suggestion.date,
                description: suggestion.description.clone(),
                category: suggestion.category.clone().unwrap(),
                total_amount: suggestion.total_amount,
                raw_user_amount: suggestion.raw_user_amount,
                shares,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{test_support::amount, *};
    use crate::{
        file_management::CacheLimits,
        test_support::{category, TestDirectory},
    };

    fn share_of(person: ChosenPerson, already_repaid: &str) -> ChosenShare {
        ChosenShare {
            person,
            raw_amount: amount("10"),
            already_repaid: amount(already_repaid),
            position_in_suggestion: None,
        }
    }

    fn dinner(date: Date, shares: Vec<ChosenShare>) -> ChosenGroupPayment {
        ChosenGroupPayment {
            date,
            description: "Dinner".to_string(),
            category: category("Restaurant"),
            total_amount: amount("40"),
            raw_user_amount: amount("10"),
            shares,
        }
    }

    #[test]
    fn stored_payment_gets_year_id_new_people_and_category() {
        let directory = TestDirectory::new("group-store");
        let vault = Vault::in_directory(directory.path());
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let june = Date::constant(2024, 6, 22);
        let linh = ChosenPerson::New("Linh".to_string());

        let first = store(&mut manager, &vault, dinner(june, vec![]), None).unwrap();
        let second = store(
            &mut manager,
            &vault,
            dinner(june, vec![share_of(linh, "0")]),
            None,
        )
        .unwrap();
        let with_known = dinner(june, vec![share_of(ChosenPerson::Known(PersonId(1)), "0")]);
        store(&mut manager, &vault, with_known, None).unwrap();

        assert_eq!(first.id, GroupPaymentId("2024-1".to_string()));
        assert_eq!(second.id, GroupPaymentId("2024-2".to_string()));
        assert_eq!(second.shares[0].person, PersonId(1));
        assert_eq!(
            manager.records::<Person>(&vault.people).unwrap(),
            [Person {
                id: PersonId(1),
                name: "Linh".to_string()
            }]
        );
        assert_eq!(
            manager.records::<Category>(&vault.categories).unwrap(),
            [category("Restaurant")]
        );
        assert_eq!(
            manager
                .records::<GroupPayment>(&vault.group_payments_of_year(june))
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn two_new_people_may_have_same_name() {
        let directory = TestDirectory::new("group-same-name");
        let vault = Vault::in_directory(directory.path());
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let shares = vec![
            share_of(ChosenPerson::New("Moritz".to_string()), "0"),
            share_of(ChosenPerson::New("Moritz".to_string()), "0"),
        ];

        let stored = store(
            &mut manager,
            &vault,
            dinner(Date::constant(2024, 6, 22), shares),
            None,
        )
        .unwrap();

        assert_ne!(stored.shares[0].person, stored.shares[1].person);
    }

    #[test]
    fn already_repaid_amount_becomes_repayment_settling_payment() {
        let directory = TestDirectory::new("group-repaid");
        let vault = Vault::in_directory(directory.path());
        let mut manager = FileManager::unencrypted(CacheLimits::default());
        let june = Date::constant(2024, 6, 22);
        let shares = vec![
            share_of(ChosenPerson::New("Linh".to_string()), "13.33"),
            share_of(ChosenPerson::New("Jascha".to_string()), "0"),
        ];

        store(&mut manager, &vault, dinner(june, shares), None).unwrap();

        assert_eq!(
            manager
                .records::<Repayment>(&vault.repayments_of_year(june))
                .unwrap(),
            [Repayment {
                date: june,
                person: PersonId(1),
                amount: amount("13.33"),
                transaction: None,
                settled: vec![SettledAmount {
                    group_payment: GroupPaymentId("2024-1".to_string()),
                    amount: amount("13.33"),
                }],
            }]
        );
    }
}

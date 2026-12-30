//! Takes the letting of a rental scenario into the income tax. The scenario is only read.
//!
//! It is the source: read again at EACH calculation, so a change in the rental module counts at
//! once. The page also keeps a copy of the last values read (hidden field of the form), saved
//! with an income tax scenario. It serves to:
//! - date the values, and say that they changed;
//! - go on when the rental scenario is DELETED. Only then is it counted, and only for the same
//!   regime and the same year.
//!
//! The taxable base and the deficit do not depend on the marginal rate typed in the rental
//! module. The tax that it calculates is never used.

use jiff::Timestamp;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::Known;
use crate::{
    db::scenarios::Scenario,
    domain::{money::to_cents, rental::Regime},
    i18n::Lang,
    simulators::{
        Failure,
        rental::{RentalForm, simulate_form},
    },
};

const AMOUNT_MAX: i64 = 1_000_000_000_000;
const NAME_LENGTH: usize = 100;

/// Last values read, to the cent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RentalCopy {
    pub scenario: i64,
    pub name: String,
    pub year: i32,
    pub regime: Regime,
    pub read_at: Timestamp,
    pub revenue: Decimal,
    pub base: Decimal,
    /// Taken from the other income, never negative.
    pub deficit: Decimal,
}

impl RentalCopy {
    /// None when the text is empty or cannot be read: it comes from the browser.
    pub fn read(text: &str) -> Option<Self> {
        let mut copy: Self = serde_json::from_str(text).ok()?;
        let accepted = Decimal::ZERO..=Decimal::from(AMOUNT_MAX);
        if !copy
            .amounts()
            .iter()
            .all(|amount| accepted.contains(amount))
        {
            return None;
        }
        copy.name = copy.name.chars().take(NAME_LENGTH).collect();
        Some(copy)
    }

    /// For the hidden field.
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    fn amounts(&self) -> [Decimal; 3] {
        [self.revenue, self.base, self.deficit]
    }

    fn answers(&self, id: i64, regime: Regime, year: i32) -> bool {
        (self.scenario, self.regime, self.year) == (id, regime, year)
    }
}

/// What was taken from the rental module.
#[derive(Debug, Default)]
pub struct Import {
    /// The only values that count: read now, or those of the copy of a deleted scenario.
    pub values: Option<RentalCopy>,
    /// To keep in the page.
    pub copy: Option<RentalCopy>,
    pub message: String,
    /// The scenario changed since the previous copy.
    pub is_changed: bool,
    /// The scenario does not exist any more, but there is a copy.
    pub is_deleted: bool,
}

/// `previous`: copy that the page already had.
pub fn import(
    lang: Lang,
    id: i64,
    regime: Regime,
    year: i32,
    previous: Option<RentalCopy>,
    known: &Known,
) -> Import {
    let Some(scenarios) = &known.rental_scenarios else {
        // The copy waits for the module to come back.
        return Import {
            copy: previous,
            message: lang.text("income_tax.import.module_off"),
            ..Import::default()
        };
    };
    let Some(scenario) = scenarios.iter().find(|scenario| scenario.id == id) else {
        return match previous.filter(|copy| copy.scenario == id) {
            Some(copy) => from_copy(lang, copy, regime, year, known),
            None => Import {
                message: lang.text("income_tax.import.not_found"),
                ..Import::default()
            },
        };
    };
    let mut read = match read_scenario(lang, scenario, regime, year, known) {
        Ok(read) => read,
        Err(message) => {
            return Import {
                message,
                ..Import::default()
            };
        }
    };
    let mut is_changed = false;
    if let Some(previous) = previous.filter(|copy| copy.answers(id, regime, year)) {
        if previous.amounts() == read.amounts() {
            // Nothing moved: the date stays.
            read.read_at = previous.read_at;
        } else {
            is_changed = true;
        }
    }
    Import {
        values: Some(read.clone()),
        copy: Some(read),
        is_changed,
        ..Import::default()
    }
}

/// The copy of a deleted scenario counts when it answers the question.
fn from_copy(lang: Lang, copy: RentalCopy, regime: Regime, year: i32, known: &Known) -> Import {
    let counts = copy.answers(copy.scenario, regime, year);
    let message = if counts {
        let read_at = copy
            .read_at
            .to_zoned_datetime(known.now.time_zone().clone());
        let date = lang.short_date(read_at.date());
        let values = [("name", copy.name.as_str()), ("date", &date)];
        lang.text_with("income_tax.import.deleted", &values)
    } else {
        let regime = lang.text(&format!("rental.regime.{}", copy.regime.code()));
        lang.text_with(
            "income_tax.import.deleted_other_choice",
            &[
                ("name", &copy.name),
                ("year", &copy.year.to_string()),
                ("regime", &regime),
            ],
        )
    };
    Import {
        values: counts.then(|| copy.clone()),
        copy: Some(copy),
        message,
        is_deleted: true,
        ..Import::default()
    }
}

/// Values of the year of the projection that is `year`, or why there are none.
fn read_scenario(
    lang: Lang,
    scenario: &Scenario,
    regime: Regime,
    year: i32,
    known: &Known,
) -> Result<RentalCopy, String> {
    let name = scenario.name.as_str();
    let form = RentalForm::saved(
        lang,
        &scenario.inputs,
        &known.parameters,
        known.current_year(),
    );
    if let Some(start) = form.year().filter(|start| *start > year) {
        let values = [
            ("name", name),
            ("year", &year.to_string()),
            ("start", &start.to_string()),
        ];
        return Err(lang.text_with("income_tax.import.not_let_yet", &values));
    }
    let simulation = simulate_form(&form, &known.parameters).map_err(|failure| match failure {
        Failure::MissingParameters(missing) => lang.text_with(
            "income_tax.import.missing_parameters",
            &[("name", name), ("year", &missing.year.to_string())],
        ),
        Failure::Mistakes(_) => lang.text_with("income_tax.import.to_correct", &[("name", name)]),
    })?;
    let years = &simulation.projection.years;
    let found = years
        .iter()
        .find(|projected| projected.calendar_year == year);
    let Some(result) = found.and_then(|projected| projected.regimes.get(&regime)) else {
        let last = years
            .last()
            .map_or(simulation.year, |last| last.calendar_year);
        let values = [("name", name), ("year", &last.to_string())];
        return Err(lang.text_with("income_tax.import.ended", &values));
    };
    Ok(RentalCopy {
        scenario: scenario.id,
        name: name.to_owned(),
        year,
        regime,
        read_at: known.now.timestamp(),
        revenue: result.rents,
        base: to_cents(result.tax.base),
        deficit: to_cents(result.tax.deficit_on_income),
    })
}

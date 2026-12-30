//! Income tax simulator: what it reads, and its form.

mod calculation;
pub mod rental_import;
pub mod withholding;

use std::{ops::RangeInclusive, sync::LazyLock};

use jiff::ZonedDateTime;
use rust_decimal::Decimal;
use sqlx::PgConnection;

pub use calculation::{Rental, RentalEffect, Simulation, simulate_form};

use super::{
    fields::{Field, Options, Owner},
    form::{Form, Inputs, Listed, Source, Surroundings},
    rental::{self, Years},
};
use crate::{
    db::{self, scenarios::Scenario},
    domain::{
        income_tax::{
            benefits::{Benefits, Childcare, FilerBenefits},
            household::{Filer, Filers, Household},
            parameters::default_year,
            rental_income::TypedRental,
        },
        rental::Regime,
    },
    i18n::Lang,
    modules::Module,
};
use rental_import::RentalCopy;

const TAX: &str = "income_tax";
/// Start of the names of the fields of each partner.
pub const PARTNERS: [&str; 2] = ["partner1", "partner2"];
/// Children under 6 whose care can be typed.
pub const CHILDCARE_MAX: usize = 3;
const CHILDREN_MAX: i64 = 15;
/// Years accepted besides those with parameters: a saved scenario can be older.
const YEARS: RangeInclusive<i32> = 2000..=2100;

pub const YEAR: &str = "year";
pub const FILING: &str = "filing";
pub const COUPLE: &str = "couple";
pub const SINGLE: &str = "single";
const FILINGS: Options = &[
    (COUPLE, "income_tax.option.filing.couple"),
    (SINGLE, "income_tax.option.filing.single"),
];

const ACTUAL: &str = "actual";
const WORK_EXPENSES_MODES: Options = &[
    ("flat", "income_tax.option.work_expenses.flat"),
    (ACTUAL, "income_tax.option.work_expenses.actual"),
];

pub const RENTAL_MODE: &str = "rental_mode";
pub const NO_RENTAL: &str = "none";
pub const TYPED: &str = "typed";
pub const SCENARIO: &str = "scenario";
const RENTAL_MODES: Options = &[
    (NO_RENTAL, "income_tax.option.rental_mode.none"),
    (TYPED, "income_tax.option.rental_mode.typed"),
    (SCENARIO, "income_tax.option.rental_mode.scenario"),
];

const TO_CHOOSE: &str = "income_tax.option.to_choose";
const FONCIER_PROFIT: &str = "foncier_profit";
const FONCIER_DEFICIT: &str = "foncier_deficit";
/// A profit and a deficit of foncier reel are not typed the same way.
const TYPED_REGIMES: Options = &[
    ("", TO_CHOOSE),
    (
        "micro_foncier",
        "income_tax.option.rental_regime.micro_foncier",
    ),
    (
        FONCIER_PROFIT,
        "income_tax.option.rental_regime.foncier_profit",
    ),
    (
        FONCIER_DEFICIT,
        "income_tax.option.rental_regime.foncier_deficit",
    ),
    ("micro_bic", "income_tax.option.rental_regime.micro_bic"),
    ("lmnp_reel", "income_tax.option.rental_regime.lmnp_reel"),
];
const SCENARIO_REGIMES: Options = &[
    ("", TO_CHOOSE),
    ("micro_foncier", "rental.regime.micro_foncier"),
    ("foncier_reel", "rental.regime.foncier_reel"),
    ("micro_bic", "rental.regime.micro_bic"),
    ("lmnp_reel", "rental.regime.lmnp_reel"),
];
/// Typed amount, and the regimes that use it. For the others it is hidden and ignored.
pub const RENTAL_AMOUNTS: [(&str, &[&str]); 4] = [
    ("rental_revenue", &["micro_foncier", "micro_bic"]),
    ("rental_costs", &["micro_bic"]),
    ("rental_result", &[FONCIER_PROFIT, "lmnp_reel"]),
    ("rental_deficit", &[FONCIER_DEFICIT]),
];
pub const RENTAL_SCENARIO: &str = "rental_scenario";
pub const RENTAL_COPY: &str = "rental_copy";

/// Income of a partner.
pub const INCOME_FIELDS: [&str; 6] = [
    "taxable_salary",
    "work_expenses_mode",
    "actual_work_expenses",
    "overtime",
    "other_income",
    "withheld_tax",
];
pub const CAPITAL_FIELDS: [&str; 3] = ["dividends", "interest", "capital_tax_withheld"];
pub const PARTNER_BENEFIT_FIELDS: [&str; 3] = ["union_dues", "per_contribution", "per_cap"];

/// "partner1_dividends".
pub fn partner_field(rank: usize, name: &str) -> String {
    format!("{}_{name}", PARTNERS[rank])
}

/// "childcare2_expenses".
pub fn childcare_field(child: usize, name: &str) -> String {
    format!("childcare{child}_{name}")
}

pub static FIELDS: LazyLock<Vec<Field>> = LazyLock::new(|| {
    let amount = |name| Field::amount(TAX, name).with_info().example("0");
    let count = |name, max| Field::whole(TAX, name, 0, max).with_info().example("0");
    let flag = |name| Field::flag(TAX, name).with_info();
    let mut fields = vec![
        Field::list(TAX, YEAR).required(),
        Field::choice(TAX, FILING, FILINGS).example(COUPLE),
        count("children", CHILDREN_MAX),
        amount("deductible_csg"),
        amount("credit_advances"),
        amount("home_help_expenses"),
        amount("home_help_subsidies"),
        count("people_over_65", 10),
        flag("home_help_first_year"),
        count("children_under_6", CHILDCARE_MAX as i64),
        amount("donations"),
        amount("aid_donations"),
        flag("per_shared_cap"),
        amount("adult_child_support"),
        amount("other_deductions"),
        amount("other_reduction"),
        flag("other_reduction_is_capped"),
        amount("other_credit"),
        flag("other_credit_is_capped"),
        Field::choice(TAX, RENTAL_MODE, RENTAL_MODES)
            .optional()
            .example(NO_RENTAL),
        Field::choice(TAX, "rental_regime", TYPED_REGIMES)
            .optional()
            .with_info(),
    ];
    fields.extend(RENTAL_AMOUNTS.map(|(name, regimes)| {
        let field = if name == "rental_result" {
            Field::signed_amount(TAX, name)
        } else {
            Field::amount(TAX, name)
        };
        field
            .with_info()
            .visible_if(format!("rental_regime:{}", regimes.join(",")))
    }));
    fields.extend([
        Field::list(TAX, RENTAL_SCENARIO),
        Field::choice(TAX, "rental_scenario_regime", SCENARIO_REGIMES)
            .optional()
            .with_info(),
        Field::hidden(TAX, RENTAL_COPY),
    ]);
    fields.extend((0..PARTNERS.len()).flat_map(partner_fields));
    fields.extend((1..=CHILDCARE_MAX).flat_map(|child| {
        ["expenses", "subsidies"].map(|name| {
            Field::amount("income_tax.childcare", name)
                .with_info()
                .with_short_label()
                .example("0")
                .of(Owner::Numbered(child), &format!("childcare{child}"))
        })
    }));
    fields
});

fn partner_fields(rank: usize) -> impl Iterator<Item = Field> {
    let amount = |name| Field::amount(TAX, name).with_info().example("0");
    let fields = [
        amount("taxable_salary").example(["32000", "24000"][rank]),
        Field::choice(TAX, "work_expenses_mode", WORK_EXPENSES_MODES)
            .with_info()
            .example("flat"),
        amount("actual_work_expenses").with_help().example(""),
        amount("overtime"),
        amount("other_income"),
        amount("withheld_tax"),
        amount("dividends"),
        amount("interest"),
        amount("capital_tax_withheld"),
        amount("union_dues"),
        amount("per_contribution"),
        amount("per_cap").example(""),
    ];
    let fields = fields.into_iter();
    fields.map(move |field| field.of(Owner::Named(rank), PARTNERS[rank]))
}

/// What the simulator reads: once for all the scenarios of a page. Never kept longer, so that a
/// change of a tax parameter or of a rental scenario counts at once.
pub struct Known {
    pub names: [String; 2],
    /// Years with brackets, latest first, and whether they are an estimate.
    pub years: Vec<(i32, bool)>,
    pub parameters: Years,
    /// None when the rental module is off: nothing is taken from it.
    pub rental_scenarios: Option<Vec<Scenario>>,
    pub now: ZonedDateTime,
}

impl Known {
    pub async fn load(
        db: &mut PgConnection,
        lang: Lang,
        now: &ZonedDateTime,
        is_rental_enabled: bool,
    ) -> sqlx::Result<Self> {
        // The shared member has no name.
        let members = db::members::all(&mut *db).await?;
        let mut names = members.into_iter().filter_map(|member| member.name);
        Ok(Self {
            names: [1, 2].map(|number: usize| {
                let missing =
                    || lang.text_with("income_tax.partner", &[("number", &number.to_string())]);
                names.next().unwrap_or_else(missing)
            }),
            years: db::tax_parameters::income_tax_years(&mut *db).await?,
            parameters: db::tax_parameters::load(&mut *db).await?,
            rental_scenarios: if is_rental_enabled {
                Some(db::scenarios::without_accounts(db, Module::Rental, None).await?)
            } else {
                None
            },
            now: now.clone(),
        })
    }

    pub fn current_year(&self) -> i32 {
        self.now.year().into()
    }

    fn has_year(&self, year: i32) -> bool {
        self.years.iter().any(|(known, _)| *known == year)
    }

    pub fn is_estimated(&self, year: i32) -> bool {
        self.years.contains(&(year, true))
    }
}

/// The invented household, for this year.
pub fn example(year: i32) -> Inputs {
    let mut inputs: Inputs = FIELDS
        .iter()
        .map(|field| (field.name.clone(), field.example.to_owned()))
        .collect();
    inputs.insert(YEAR.to_owned(), year.to_string());
    inputs
}

pub struct IncomeTaxForm {
    pub form: Form,
}

impl IncomeTaxForm {
    pub fn example(lang: Lang, known: &Known) -> Self {
        let year = default_year(&known.years).unwrap_or_else(|| known.current_year());
        Self::saved(lang, &example(year), known)
    }

    /// A field that the scenario does not have is empty: an invented salary must never enter a
    /// real household.
    pub fn saved(lang: Lang, inputs: &Inputs, known: &Known) -> Self {
        let get = |name: &str| inputs.get(name).cloned().unwrap_or_default();
        Self::read(lang, &Source::Saved(inputs), &get, known)
    }

    pub fn typed(lang: Lang, get: &dyn Fn(&str) -> String, known: &Known) -> Self {
        Self::read(lang, &Source::Typed(get), get, known)
    }

    fn read(lang: Lang, source: &Source<'_>, get: &dyn Fn(&str) -> String, known: &Known) -> Self {
        let scenario = get(RENTAL_SCENARIO);
        let copy = RentalCopy::read(&get(RENTAL_COPY));
        let around = Surroundings {
            owners: known.names.to_vec(),
            lists: [
                (YEAR, listed_years(lang, &get(YEAR), known)),
                (
                    RENTAL_SCENARIO,
                    listed_scenarios(lang, &scenario, copy.as_ref(), known),
                ),
            ]
            .into(),
        };
        let mut read = Self {
            form: Form::read(lang, &FIELDS, around, source),
        };
        read.check();
        read
    }

    fn refuse(&mut self, field: &str, key: &str) {
        let message = self.form.lang.text(key);
        self.form.refuse(field, message);
    }

    /// Rules between several fields. A field that is not shown never blocks.
    fn check(&mut self) {
        if self.is_single() {
            let fields = [&INCOME_FIELDS[..], &CAPITAL_FIELDS, &PARTNER_BENEFIT_FIELDS].concat();
            for name in fields {
                self.form.forgive(&partner_field(1, name));
            }
            self.form.forgive("per_shared_cap");
        }
        for rank in 0..self.filer_count() {
            let field = partner_field(rank, "actual_work_expenses");
            let has_actual = self
                .form
                .is(&partner_field(rank, "work_expenses_mode"), ACTUAL);
            if has_actual && self.form.is_empty(&field) {
                self.refuse(&field, "income_tax.error.actual_work_expenses");
            }
        }
        self.check_childcare();
        self.check_rental();
    }

    fn check_childcare(&mut self) {
        if self.form.is_wrong("children_under_6") || self.form.is_wrong("children") {
            return;
        }
        let young = self.children_under_6();
        if young > self.form.whole("children").unwrap_or_default() {
            self.refuse("children_under_6", "income_tax.error.children_under_6");
        }
        for child in young + 1..=CHILDCARE_MAX {
            for name in ["expenses", "subsidies"] {
                self.form.forgive(&childcare_field(child, name));
            }
        }
    }

    fn check_rental(&mut self) {
        if self.form.is_wrong(RENTAL_MODE) {
            return;
        }
        let mode = self.rental_mode();
        let (is_typed, is_scenario) = (mode == TYPED, mode == SCENARIO);
        if !is_typed {
            self.form.forgive("rental_regime");
        }
        if !is_scenario {
            self.form.forgive(RENTAL_SCENARIO);
            self.form.forgive("rental_scenario_regime");
        }
        let regime = self.form.text("rental_regime").to_owned();
        for (name, regimes) in RENTAL_AMOUNTS {
            if !is_typed || !regimes.contains(&regime.as_str()) {
                self.form.forgive(name);
            }
        }
        if is_typed && regime == FONCIER_PROFIT && self.form.amount("rental_result") < Decimal::ZERO
        {
            self.refuse("rental_result", "income_tax.error.negative_result");
        }
    }

    pub fn is_single(&self) -> bool {
        self.form.is(FILING, SINGLE)
    }

    pub fn filer_count(&self) -> usize {
        if self.is_single() { 1 } else { 2 }
    }

    /// Of the people who file.
    pub fn names(&self) -> &[String] {
        &self.form.around.owners[..self.filer_count()]
    }

    fn children_under_6(&self) -> usize {
        self.form.whole("children_under_6").unwrap_or_default()
    }

    /// Year when the income is received. The brackets voted for 2027 are those of 2026.
    pub fn year(&self) -> Option<i32> {
        self.form.text(YEAR).parse().ok()
    }

    pub fn rental_mode(&self) -> &str {
        match self.form.text(RENTAL_MODE) {
            "" => NO_RENTAL,
            mode => mode,
        }
    }

    /// Of a valid form, without the letting nor the benefits.
    pub fn household(&self) -> Household {
        let form = &self.form;
        let of = |rank, name| form.amount(&partner_field(rank, name));
        let filer = |rank| Filer {
            taxable_salary: of(rank, "taxable_salary"),
            overtime: of(rank, "overtime"),
            actual_work_expenses: form
                .is(&partner_field(rank, "work_expenses_mode"), ACTUAL)
                .then(|| of(rank, "actual_work_expenses")),
            other_income: of(rank, "other_income"),
            dividends: of(rank, "dividends"),
            interest: of(rank, "interest"),
            capital_tax_withheld: of(rank, "capital_tax_withheld"),
        };
        Household {
            filers: Filers {
                first: filer(0),
                second: (!self.is_single()).then(|| filer(1)),
            },
            children: form.whole("children").unwrap_or_default(),
            deductible_csg: form.amount("deductible_csg"),
            withheld_tax: (0..self.filer_count())
                .map(|rank| of(rank, "withheld_tax"))
                .sum(),
            credit_advances: form.amount("credit_advances"),
            ..Household::default()
        }
    }

    /// Of a valid form, before any limit.
    pub fn benefits(&self) -> Benefits {
        let form = &self.form;
        Benefits {
            home_help_expenses: form.amount("home_help_expenses"),
            home_help_subsidies: form.amount("home_help_subsidies"),
            home_help_first_year: form.is_ticked("home_help_first_year"),
            people_over_65: form.whole("people_over_65").unwrap_or_default(),
            childcare: (1..=self.children_under_6())
                .map(|child| Childcare {
                    expenses: form.amount(&childcare_field(child, "expenses")),
                    subsidies: form.amount(&childcare_field(child, "subsidies")),
                })
                .collect(),
            donations: form.amount("donations"),
            aid_donations: form.amount("aid_donations"),
            filers: (0..self.filer_count())
                .map(|rank| FilerBenefits {
                    union_dues: form.amount(&partner_field(rank, "union_dues")),
                    per: form.amount(&partner_field(rank, "per_contribution")),
                    // Empty: to estimate.
                    per_cap: form.number(&partner_field(rank, "per_cap")),
                })
                .collect(),
            per_shared_cap: form.is_ticked("per_shared_cap"),
            adult_child_support: form.amount("adult_child_support"),
            other_deductions: form.amount("other_deductions"),
            other_reduction: form.amount("other_reduction"),
            other_reduction_is_capped: form.is_ticked("other_reduction_is_capped"),
            other_credit: form.amount("other_credit"),
            other_credit_is_capped: form.is_ticked("other_credit_is_capped"),
        }
    }

    /// Letting typed by hand. None while its regime is not chosen.
    fn typed_rental(&self) -> Option<TypedRental> {
        let amount = |name| self.form.amount(name);
        Some(match self.form.text("rental_regime") {
            "micro_foncier" => TypedRental::MicroFoncier {
                revenue: amount("rental_revenue"),
            },
            "micro_bic" => TypedRental::MicroBic {
                revenue: amount("rental_revenue"),
                recharged_costs: amount("rental_costs"),
            },
            FONCIER_PROFIT => TypedRental::FoncierProfit {
                result: amount("rental_result"),
            },
            FONCIER_DEFICIT => TypedRental::FoncierDeficit {
                deficit: amount("rental_deficit"),
            },
            "lmnp_reel" => TypedRental::LmnpReel {
                result: amount("rental_result"),
            },
            _ => return None,
        })
    }

    /// Chosen rental scenario, and the regime to take from it.
    fn chosen_scenario(&self) -> Option<(i64, Regime)> {
        let id = self.form.text(RENTAL_SCENARIO).parse().ok()?;
        let regime = Regime::from_code(self.form.text("rental_scenario_regime"))?;
        Some((id, regime))
    }

    fn has_scenario(&self) -> bool {
        !self.form.is_empty(RENTAL_SCENARIO)
    }

    fn copy(&self) -> Option<RentalCopy> {
        RentalCopy::read(self.form.text(RENTAL_COPY))
    }

    /// What a scenario keeps of a valid form, with the rental values of the moment: the page can
    /// be one calculation late.
    pub fn to_inputs(&self, known: &Known) -> Inputs {
        let mut inputs = self.form.to_inputs();
        let copy = if self.rental_mode() == SCENARIO {
            calculation::import(self, known).and_then(|import| import.copy)
        } else {
            None
        };
        let copy = copy.map(|copy| copy.to_text()).unwrap_or_default();
        inputs.insert(RENTAL_COPY.to_owned(), copy);
        inputs
    }
}

/// `asked` is accepted when it is a likely year, even without parameters: the page then says
/// what is missing.
fn listed_years(lang: Lang, asked: &str, known: &Known) -> Listed {
    let mut years = known.years.clone();
    let asked = asked.parse().ok().filter(|year| YEARS.contains(year));
    if let Some(asked) = asked.filter(|asked| !known.has_year(*asked)) {
        years.push((asked, false));
    }
    if years.is_empty() {
        years.push((known.current_year(), false));
    }
    years.sort_unstable_by(|a, b| b.cmp(a));
    years
        .into_iter()
        .map(|(year, is_estimate)| {
            let key = if is_estimate {
                "income_tax.option.estimated_year"
            } else {
                "income_tax.option.year"
            };
            let (year, next) = (year.to_string(), (year + 1).to_string());
            let label = lang.text_with(key, &[("year", &year), ("next", &next)]);
            (year, label)
        })
        .collect()
}

/// `asked` is always accepted: the results say when it does not exist any more. Its name comes
/// from its copy. With the rental module off, it is the only one listed.
fn listed_scenarios(lang: Lang, asked: &str, copy: Option<&RentalCopy>, known: &Known) -> Listed {
    let scenarios = known.rental_scenarios.as_deref().unwrap_or_default();
    let mut listed = vec![(String::new(), lang.text(TO_CHOOSE))];
    listed.extend(scenarios.iter().map(|scenario| {
        let year = scenario
            .inputs
            .get(rental::YEAR)
            .map_or("?", String::as_str);
        let values = [("name", scenario.name.as_str()), ("year", year)];
        let label = lang.text_with("income_tax.option.rental_scenario", &values);
        (scenario.id.to_string(), label)
    }));
    let id: Option<i64> = asked.parse().ok().filter(|id| *id > 0);
    if let Some(id) = id.filter(|_| !listed.iter().any(|(value, _)| value == asked)) {
        let copy = copy.filter(|copy| copy.scenario == id);
        let name = copy.map_or_else(|| format!("n\u{b0} {id}"), |copy| copy.name.clone());
        let key = if known.rental_scenarios.is_some() {
            "income_tax.option.deleted_scenario"
        } else {
            "income_tax.option.unread_scenario"
        };
        listed.push((asked.to_owned(), lang.text_with(key, &[("name", &name)])));
    }
    listed
}

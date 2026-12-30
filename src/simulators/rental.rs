//! Rental simulator: its form, and the calculation.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    sync::LazyLock,
};

use rust_decimal::Decimal;

use super::{
    Failure,
    fields::{Field, Options, Owner},
    form::{Form, Inputs, Source, Surroundings, TICKED},
};
use crate::{
    domain::{
        rental::{
            RentalError,
            checks::{
                EnergyClass, RentControl, energy_class_calendar, lmp_warning, rent_control_check,
            },
            depreciation::Component,
            existing_loans::{CalendarYear, ComputedLoan, ExistingLoan, LoanTerms, loans_summary},
            parameters::{ParametersByYear, available_years, load_years},
            projection::{
                Assumptions, OwnedProperty, ProjectedYear, Projection, Property, Purchase,
                RegimeYear, project, year_count,
            },
            purchase::agency_fee,
            sale::SaleRequest,
        },
        tax_parameters::YearValues,
    },
    i18n::Lang,
};

const RENTAL: &str = "rental";
/// Texts of the fields of an existing loan, the same for the three.
const LOAN: &str = "rental.loan";
pub const LOAN_COUNT: usize = 3;

/// Years accepted besides those with parameters: a saved scenario can be older.
const YEARS: RangeInclusive<i32> = 2000..=2100;
/// Of the payments of an existing loan. Far beyond, its growing insurance has no meaning.
const LOAN_YEARS: RangeInclusive<i16> = 1950..=2100;

pub const PROPERTY_MODE: &str = "property_mode";
pub const PURCHASE: &str = "purchase";
pub const OWNED: &str = "owned";
pub const PROPERTY_MODES: Options = &[
    (PURCHASE, "rental.option.property_mode.purchase"),
    (OWNED, "rental.option.property_mode.owned"),
];

const SHARE_OF_PRICE: &str = "percent";
const AGENCY_FEE_MODES: Options = &[
    ("amount", "unit.euro"),
    (SHARE_OF_PRICE, "rental.option.agency_fee.percent"),
];

const TAX_RATES: Options = &[
    ("0", "rental.option.tax_rate.0"),
    ("11", "rental.option.tax_rate.11"),
    ("30", "rental.option.tax_rate.30"),
    ("41", "rental.option.tax_rate.41"),
    ("45", "rental.option.tax_rate.45"),
];
const OTHER_TAX_RATES: Options = &[
    ("", "rental.option.tax_rate.none"),
    ("0", "rental.option.tax_rate.0"),
    ("11", "rental.option.tax_rate.11"),
    ("30", "rental.option.tax_rate.30"),
    ("41", "rental.option.tax_rate.41"),
    ("45", "rental.option.tax_rate.45"),
];

const BY_COMPONENT: &str = "components";
const DEPRECIATION_MODES: Options = &[
    (BY_COMPONENT, "rental.option.depreciation.components"),
    ("simple", "rental.option.depreciation.simple"),
];

const OFFER: &str = "offer";
const BALANCE: &str = "balance";
const LOAN_KINDS: Options = &[
    (OFFER, "rental.option.loan_kind.offer"),
    (BALANCE, "rental.option.loan_kind.balance"),
];

const ENERGY_CLASSES: Options = &[
    ("", "rental.option.energy_class.unknown"),
    ("A", "rental.option.energy_class.a"),
    ("B", "rental.option.energy_class.b"),
    ("C", "rental.option.energy_class.c"),
    ("D", "rental.option.energy_class.d"),
    ("E", "rental.option.energy_class.e"),
    ("F", "rental.option.energy_class.f"),
    ("G", "rental.option.energy_class.g"),
];

pub const YEAR: &str = "year";

/// Parts of a building that wear out at their own speed: (fields of the share in % and of the
/// duration in years, and their usual values). An accounting habit, not a tax parameter.
pub const COMPONENTS: [(&str, &str, &str, &str, &str); 4] = [
    (
        "structure",
        "structure_share",
        "50",
        "structure_years",
        "50",
    ),
    ("facade", "facade_share", "15", "facade_years", "25"),
    (
        "installations",
        "installations_share",
        "20",
        "installations_years",
        "20",
    ),
    ("fittings", "fittings_share", "15", "fittings_years", "12"),
];

/// Fields used only for a purchase.
pub const PURCHASE_FIELDS: [&str; 7] = [
    "price",
    "agency_fee",
    "agency_fee_mode",
    "notary_rate",
    "works",
    "furniture",
    "bank_fees",
];
pub const FINANCING_FIELDS: [&str; 4] = [
    "down_payment",
    "nominal_rate",
    "duration_months",
    "insurance_rate",
];
/// Fields used only for a property already owned, with those of its loans.
pub const OWNED_FIELDS: [&str; 5] = [
    "purchase_date",
    "purchase_price",
    "actual_purchase_costs",
    "works_done",
    "was_main_home",
];
pub const LETTING_FIELDS: [&str; 3] = ["market_value", "letting_works", "letting_furniture"];
pub const LOAN_FIELDS: [&str; 11] = [
    "label",
    "kind",
    "capital",
    "rate",
    "duration_months",
    "first_payment_on",
    "monthly_payment",
    "insurance",
    "insurance_growth",
    "remaining_capital",
    "remaining_capital_on",
];
/// An owned property cannot do without them.
const NEEDED_WHEN_OWNED: [&str; 5] = [
    "purchase_price",
    "purchase_date",
    "market_value",
    "letting_works",
    "letting_furniture",
];

/// "loan2_rate".
pub fn loan_field(number: usize, name: &str) -> String {
    format!("loan{number}_{name}")
}

pub static FIELDS: LazyLock<Vec<Field>> = LazyLock::new(|| {
    let amount = |name| Field::amount(RENTAL, name).required();
    let optional_amount = |name| Field::amount(RENTAL, name);
    let monthly = |name| amount(name).unit("unit.euro_month");
    let yearly = |name| amount(name).unit("unit.euro_year");
    let rate = |name, max| Field::percentage(RENTAL, name, max).required();
    let years = |name| {
        Field::whole(RENTAL, name, 1, 100)
            .unit("unit.years")
            .required()
    };
    let mut fields = vec![
        Field::choice(RENTAL, PROPERTY_MODE, PROPERTY_MODES).example(PURCHASE),
        amount("price").example("150000"),
        amount("agency_fee").example("0"),
        Field::choice(RENTAL, "agency_fee_mode", AGENCY_FEE_MODES).example("amount"),
        rate("notary_rate", 100).with_help().example("7.5"),
        amount("works").example("0"),
        amount("furniture").with_help().example("5000"),
        amount("bank_fees").example("1500"),
        Field::date(RENTAL, "purchase_date"),
        optional_amount("purchase_price"),
        optional_amount("actual_purchase_costs").with_help(),
        optional_amount("works_done").with_info(),
        Field::flag(RENTAL, "was_main_home"),
        optional_amount("market_value").with_help(),
        optional_amount("letting_works").example("0"),
        optional_amount("letting_furniture")
            .with_help()
            .example("0"),
        amount("down_payment").example("15000"),
        rate("nominal_rate", 30).example("3.5"),
        Field::whole(RENTAL, "duration_months", 1, 480)
            .unit("unit.months")
            .required()
            .example("240"),
        rate("insurance_rate", 5).with_help().example("0.3"),
        monthly("unfurnished_rent").example("650"),
        monthly("furnished_rent").example("750"),
        Field::number(RENTAL, "vacancy_months", 12)
            .unit("unit.months_year")
            .required()
            .example("0.5"),
        yearly("non_recoverable_condo_fees").example("600"),
        yearly("recoverable_charges").with_help().example("0"),
        yearly("property_tax").example("900"),
        yearly("landlord_insurance").example("150"),
        rate("management_rate", 100).with_help().example("0"),
        rate("rent_guarantee_rate", 100).with_help().example("0"),
        rate("maintenance_rate", 100).with_help().example("0"),
        yearly("yearly_maintenance").example("300"),
        yearly("cfe").example("250"),
        Field::flag(RENTAL, "cfe_exempt_first_year").example(TICKED),
        yearly("accountant_fee").example("450"),
        rate("rent_growth", 20).with_help().example("1"),
        rate("cost_growth", 20).with_help().example("1.5"),
        Field::list(RENTAL, YEAR).required().with_help(),
        Field::choice(RENTAL, "marginal_tax_rate", TAX_RATES).example("30"),
        Field::choice(RENTAL, "alternative_marginal_tax_rate", OTHER_TAX_RATES).optional(),
        rate("land_share", 100).example("15"),
        Field::choice(RENTAL, "depreciation_mode", DEPRECIATION_MODES).example(BY_COMPONENT),
        years("building_years").with_help().example("30"),
        years("furniture_years").example("7"),
        years("works_years").example("15"),
    ];
    for (_, share, usual_share, duration, usual_years) in COMPONENTS {
        fields.push(rate(share, 100).example(usual_share));
        fields.push(years(duration).example(usual_years));
    }
    fields.extend([
        rate("property_growth", 20).with_help().example("0"),
        Field::whole(
            RENTAL,
            "sale_year",
            (*YEARS.start()).into(),
            (*YEARS.end()).into(),
        )
        .with_help(),
        optional_amount("sale_price").with_help(),
        amount("sale_costs").with_help().example("0"),
        Field::number(RENTAL, "floor_area", 9999)
            .unit("unit.square_metres")
            .with_help(),
        Field::number(RENTAL, "increased_reference_rent", 999)
            .unit("unit.euro_square_metre")
            .with_help(),
        Field::choice(RENTAL, "energy_class", ENERGY_CLASSES).optional(),
    ]);
    fields.extend((1..=LOAN_COUNT).flat_map(existing_loan_fields));
    fields
});

/// All optional: an empty loan is ignored.
fn existing_loan_fields(number: usize) -> impl Iterator<Item = Field> {
    let amount = |name| Field::amount(LOAN, name);
    let fields = [
        Field::text(LOAN, "label", 60),
        Field::choice(LOAN, "kind", LOAN_KINDS).example(OFFER),
        amount("capital").with_help(),
        Field::percentage(LOAN, "rate", 30),
        Field::whole(LOAN, "duration_months", 1, 480)
            .unit("unit.months")
            .with_help(),
        Field::date(LOAN, "first_payment_on").with_help(),
        amount("monthly_payment")
            .unit("unit.euro_month")
            .with_help(),
        amount("insurance").unit("unit.euro_month").with_help(),
        Field::percentage(LOAN, "insurance_growth", 20),
        amount("remaining_capital").with_help(),
        Field::date(LOAN, "remaining_capital_on").with_help(),
    ];
    fields.into_iter().map(move |field| {
        field
            .with_short_label()
            .of(Owner::Numbered(number), &format!("loan{number}"))
    })
}

pub struct RentalForm {
    pub form: Form,
}

/// The invented example, with the tax year of today.
fn example(current_year: i32) -> Inputs {
    let mut inputs: Inputs = FIELDS
        .iter()
        .map(|field| (field.name.clone(), field.example.to_owned()))
        .collect();
    inputs.insert(YEAR.to_owned(), current_year.to_string());
    inputs
}

impl RentalForm {
    pub fn example(lang: Lang, parameters: &Years, current_year: i32) -> Self {
        Self::saved(lang, &Inputs::new(), parameters, current_year)
    }

    /// A field that the scenario does not have, such as those of the other situation, takes its
    /// example.
    pub fn saved(lang: Lang, saved: &Inputs, parameters: &Years, current_year: i32) -> Self {
        let mut inputs = example(current_year);
        inputs.extend(saved.clone());
        let year = inputs.get(YEAR).cloned().unwrap_or_default();
        Self::read(
            lang,
            &Source::Saved(&inputs),
            &year,
            parameters,
            current_year,
        )
    }

    pub fn typed(
        lang: Lang,
        get: &dyn Fn(&str) -> String,
        parameters: &Years,
        current_year: i32,
    ) -> Self {
        Self::read(
            lang,
            &Source::Typed(get),
            &get(YEAR),
            parameters,
            current_year,
        )
    }

    /// `year`: always accepted when it is a likely one, so that a scenario of a year without
    /// parameters says what is missing.
    fn read(
        lang: Lang,
        source: &Source<'_>,
        year: &str,
        parameters: &Years,
        current_year: i32,
    ) -> Self {
        let asked = year.parse().ok().filter(|year| YEARS.contains(year));
        let years: BTreeSet<i32> = available_years(parameters)
            .into_iter()
            .chain([current_year])
            .chain(asked)
            .collect();
        let listed = years.into_iter().rev();
        let listed = listed.map(|year| (year.to_string(), year.to_string()));
        let around = Surroundings {
            lists: BTreeMap::from([(YEAR, listed.collect())]),
            ..Surroundings::default()
        };
        let form = Form::read(lang, &FIELDS, around, source);
        let mut read = Self { form };
        for name in read.fields_of_the_other_situation() {
            read.form.ignore(&name);
        }
        read.check();
        read
    }

    pub fn is_owned(&self) -> bool {
        self.form.typed(PROPERTY_MODE) == OWNED
    }

    /// They are neither checked nor saved.
    fn fields_of_the_other_situation(&self) -> Vec<String> {
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        if self.is_owned() {
            return names(&[&PURCHASE_FIELDS[..], &FINANCING_FIELDS].concat());
        }
        let mut hidden: Vec<String> = names(&[&OWNED_FIELDS[..], &LETTING_FIELDS].concat());
        for number in 1..=LOAN_COUNT {
            hidden.extend(LOAN_FIELDS.iter().map(|name| loan_field(number, name)));
        }
        hidden
    }

    /// Rules between several fields.
    fn check(&mut self) {
        if self.is_owned() {
            self.check_owned();
        } else if self
            .form
            .number("price")
            .is_some_and(|price| price.is_zero())
        {
            self.refuse("price", "rental.error.price_not_above_zero");
        }
        self.check_components();
        // One without the other checks nothing.
        let pair = ["floor_area", "increased_reference_rent"];
        if !pair.iter().any(|name| self.form.is_wrong(name)) {
            let [area, reference] = pair.map(|name| !self.form.amount(name).is_zero());
            if area && !reference {
                self.refuse(pair[1], "rental.error.with_floor_area");
            } else if reference && !area {
                self.refuse(pair[0], "rental.error.with_reference_rent");
            }
        }
        self.check_sale_year();
    }

    fn refuse(&mut self, field: &str, key: &str) {
        let message = self.form.lang.text(key);
        self.form.refuse(field, message);
    }

    fn check_owned(&mut self) {
        for name in NEEDED_WHEN_OWNED {
            if self.form.is_empty(name) {
                self.refuse(name, "rental.error.needed_when_owned");
            }
        }
        if self
            .form
            .number("market_value")
            .is_some_and(|value| value.is_zero())
        {
            self.refuse("market_value", "rental.error.market_value_not_above_zero");
        }
        if let Some((year, bought)) = self.year().zip(self.form.date("purchase_date"))
            && i32::from(bought.year()) > year
        {
            let message = self.form.lang.text_with(
                "rental.error.bought_too_late",
                &[("year", &year.to_string())],
            );
            self.form.refuse("purchase_date", message);
        }
        for number in 1..=LOAN_COUNT {
            self.check_loan(number);
        }
    }

    fn check_loan(&mut self, number: usize) {
        let field = |name| loan_field(number, name);
        let is_balance = self.form.is(&field("kind"), BALANCE);
        let (capital, needed): (_, &[&str]) = if is_balance {
            (
                "remaining_capital",
                &["remaining_capital_on", "monthly_payment"],
            )
        } else {
            ("capital", &["rate", "duration_months", "first_payment_on"])
        };
        if self.form.amount(&field(capital)).is_zero() {
            return;
        }
        for name in needed {
            if self.form.is_empty(&field(name)) {
                self.refuse(&field(name), "rental.error.needed_for_loan");
            }
            let date = self.form.date(&field(name));
            if date.is_some_and(|date| !LOAN_YEARS.contains(&date.year())) {
                let (from, to) = (LOAN_YEARS.start().to_string(), LOAN_YEARS.end().to_string());
                let values = [("from", from.as_str()), ("to", to.as_str())];
                let message = self.form.lang.text_with("form.date_range", &values);
                self.form.refuse(&field(name), message);
            }
        }
        let payment = self.form.number(&field("monthly_payment"));
        if is_balance && payment.is_some_and(|payment| payment.is_zero()) {
            self.refuse(
                &field("monthly_payment"),
                "rental.error.payment_not_above_zero",
            );
        }
    }

    fn check_components(&mut self) {
        if !self.form.is("depreciation_mode", BY_COMPONENT) {
            return;
        }
        let shares = COMPONENTS.map(|(_, share, ..)| self.form.number(share));
        let Some(total) = shares.into_iter().sum::<Option<Decimal>>() else {
            return;
        };
        if total != Decimal::ONE_HUNDRED {
            let lang = self.form.lang;
            let total = lang.rate(total / Decimal::ONE_HUNDRED);
            let message = lang.text_with("rental.error.components_total", &[("total", &total)]);
            self.form.refuse("", message);
        }
    }

    /// Checked only when the rest is right: the length of the projection depends on the loans.
    fn check_sale_year(&mut self) {
        let sale_year: Option<i32> = self.form.whole("sale_year");
        let Some((sale_year, year)) = sale_year.zip(self.year()) else {
            return;
        };
        if !self.form.is_valid() {
            return;
        }
        let last = year + year_count(&self.assumptions().property, year) - 1;
        if !(year..=last).contains(&sale_year) {
            let message = self.form.lang.text_with(
                "rental.error.sale_year",
                &[("from", &year.to_string()), ("to", &last.to_string())],
            );
            self.form.refuse("sale_year", message);
        }
    }

    pub fn year(&self) -> Option<i32> {
        self.form.text(YEAR).parse().ok()
    }

    /// Of a valid form.
    pub fn assumptions(&self) -> Assumptions {
        let form = &self.form;
        let amount = |name| form.amount(name);
        let fraction = |name| form.fraction(name);
        let years = |name| form.whole(name).unwrap_or_default();
        let rate = |name| {
            let percentage: Option<Decimal> = form.text(name).parse().ok();
            percentage.map(super::fields::fraction)
        };
        let is_owned = self.is_owned();
        let property = if is_owned {
            Property::Owned(OwnedProperty {
                market_value: amount("market_value"),
                purchase_price: amount("purchase_price"),
                purchase_date: form.date("purchase_date"),
                actual_purchase_costs: form.number("actual_purchase_costs"),
                works_done: amount("works_done"),
                was_main_home: form.is_ticked("was_main_home"),
                loans: (1..=LOAN_COUNT).map(|number| self.loan(number)).collect(),
            })
        } else {
            let price = amount("price");
            let is_share = form.is("agency_fee_mode", SHARE_OF_PRICE);
            let fee = if is_share {
                fraction("agency_fee")
            } else {
                amount("agency_fee")
            };
            Property::Purchase(Purchase {
                price,
                agency_fee: agency_fee(price, fee, is_share),
                notary_rate: fraction("notary_rate"),
                bank_fees: amount("bank_fees"),
                down_payment: amount("down_payment"),
                nominal_rate: fraction("nominal_rate"),
                duration_months: years("duration_months"),
                insurance_rate: fraction("insurance_rate"),
            })
        };
        let (works, furniture) = if is_owned {
            ("letting_works", "letting_furniture")
        } else {
            ("works", "furniture")
        };
        let components = COMPONENTS.map(|(_, share, _, duration, _)| Component {
            share: fraction(share),
            years: years(duration),
        });
        Assumptions {
            property,
            works: amount(works),
            furniture: amount(furniture),
            unfurnished_rent: amount("unfurnished_rent"),
            furnished_rent: amount("furnished_rent"),
            vacancy_months: amount("vacancy_months"),
            non_recoverable_condo_fees: amount("non_recoverable_condo_fees"),
            property_tax: amount("property_tax"),
            landlord_insurance: amount("landlord_insurance"),
            management_rate: fraction("management_rate"),
            rent_guarantee_rate: fraction("rent_guarantee_rate"),
            maintenance_rate: fraction("maintenance_rate"),
            yearly_maintenance: amount("yearly_maintenance"),
            cfe: amount("cfe"),
            cfe_exempt_first_year: form.is_ticked("cfe_exempt_first_year"),
            recoverable_charges: amount("recoverable_charges"),
            accountant_fee: amount("accountant_fee"),
            rent_growth: fraction("rent_growth"),
            cost_growth: fraction("cost_growth"),
            marginal_tax_rate: rate("marginal_tax_rate").unwrap_or_default(),
            alternative_marginal_tax_rate: rate("alternative_marginal_tax_rate"),
            land_share: fraction("land_share"),
            building_years: years("building_years"),
            furniture_years: years("furniture_years"),
            works_years: years("works_years"),
            components: form
                .is("depreciation_mode", BY_COMPONENT)
                .then(|| components.into()),
            property_growth: fraction("property_growth"),
            sale: form.whole("sale_year").map(|year| SaleRequest {
                year,
                price: form.number("sale_price"),
                costs: amount("sale_costs"),
            }),
        }
    }

    fn loan(&self, number: usize) -> ExistingLoan {
        let form = &self.form;
        let field = |name| loan_field(number, name);
        let terms = if form.is(&field("kind"), BALANCE) {
            LoanTerms::Balance {
                remaining_capital: form.amount(&field("remaining_capital")),
                remaining_capital_on: form.date(&field("remaining_capital_on")),
            }
        } else {
            LoanTerms::Offer {
                capital: form.amount(&field("capital")),
                duration_months: form.whole(&field("duration_months")).unwrap_or_default(),
                first_payment_on: form.date(&field("first_payment_on")),
            }
        };
        ExistingLoan {
            label: form.text(&field("label")).to_owned(),
            terms,
            rate: form.fraction(&field("rate")),
            monthly_payment: form.number(&field("monthly_payment")),
            monthly_insurance: form.amount(&field("insurance")),
            insurance_growth: form.fraction(&field("insurance_growth")),
        }
    }

    fn energy_class(&self) -> Option<EnergyClass> {
        Some(match self.form.text("energy_class") {
            "A" => EnergyClass::A,
            "B" => EnergyClass::B,
            "C" => EnergyClass::C,
            "D" => EnergyClass::D,
            "E" => EnergyClass::E,
            "F" => EnergyClass::F,
            "G" => EnergyClass::G,
            _ => return None,
        })
    }

    /// What a scenario keeps of a valid form.
    pub fn to_inputs(&self) -> Inputs {
        let mut inputs = self.form.to_inputs();
        for name in self.fields_of_the_other_situation() {
            inputs.remove(&name);
        }
        inputs
    }
}

/// Tax parameters of all the years, as stored.
pub type Years = BTreeMap<i32, YearValues>;

/// What the energy class forbids during the projection.
pub struct EnergyNotice {
    /// "G".
    pub class: String,
    pub banned_years: Vec<i32>,
    /// Can come after the projection. None: never.
    pub ban_year: Option<i32>,
    pub is_banned_from_start: bool,
    /// Year of the projection, from 1, when the ban starts.
    pub ban_number: Option<i32>,
    pub is_rent_frozen: bool,
    /// Fraction typed, which a freeze makes wrong.
    pub rent_growth: Decimal,
}

pub struct LmpWarning {
    pub threshold: Decimal,
    pub year: i32,
    pub is_from_start: bool,
}

/// A simulation, and what to know about it.
pub struct Simulation {
    pub is_owned: bool,
    /// Year 1.
    pub year: i32,
    pub projection: Projection,
    pub property_growth: Decimal,
    /// The highest limit of depreciation of a household among the years. None: no limit.
    pub household_cap: Option<Decimal>,
    pub lmp_warning: Option<LmpWarning>,
    pub rent_control: Option<RentControl>,
    pub energy: Option<EnergyNotice>,
}

impl Simulation {
    pub fn first_year(&self) -> Option<&ProjectedYear> {
        self.projection.first_year()
    }

    /// Best regime of year 1. None when the rents exceed every ceiling.
    pub fn best(&self) -> Option<&RegimeYear> {
        self.projection.best_of_first_year()
    }

    /// Years of the loans: from this one, if it comes before year 1, to the end of the
    /// projection.
    pub fn loan_years(&self, current_year: i32) -> RangeInclusive<i32> {
        let last = self.projection.years.last();
        current_year.min(self.year)..=last.map_or(self.year, |year| year.calendar_year)
    }

    /// All the existing loans together, year by year.
    pub fn loans_summary(&self, current_year: i32) -> Vec<CalendarYear> {
        let payments = |loan: &'_ ComputedLoan| loan.payments.clone();
        let schedules: Vec<_> = self.projection.loans.iter().map(payments).collect();
        let schedules: Vec<_> = schedules.iter().map(Vec::as_slice).collect();
        loans_summary(&schedules, self.loan_years(current_year))
    }
}

/// The page, the scenarios and the comparisons all go through here.
pub fn simulate_form(form: &RentalForm, parameters: &Years) -> Result<Simulation, Failure> {
    let lang = form.form.lang;
    let year = form.year().filter(|_| form.form.is_valid());
    let Some(year) = year else {
        return Err(Failure::Mistakes(form.form.labelled_mistakes()));
    };
    let assumptions = form.assumptions();
    let last = year + year_count(&assumptions.property, year) - 1;
    let parameters = load_years(parameters, year, last).map_err(Failure::MissingParameters)?;
    calculate(form, &assumptions, &parameters, year).map_err(|error| {
        // The form checks what these errors are about.
        tracing::error!(%error, "a valid rental form cannot be calculated");
        Failure::Mistakes(vec![(String::new(), lang.text("rental.error.unexpected"))])
    })
}

fn calculate(
    form: &RentalForm,
    assumptions: &Assumptions,
    parameters: &ParametersByYear,
    year: i32,
) -> Result<Simulation, RentalError> {
    let projection = project(assumptions, parameters, year)?;
    let lmp = lmp_warning(&projection.years, parameters)?;
    let caps = projection.years.iter().filter_map(|year| {
        let applied = parameters.get(&year.parameters_year)?;
        Some(applied.depreciation.household_cap)
    });
    Ok(Simulation {
        is_owned: form.is_owned(),
        year,
        household_cap: caps.max().filter(|cap| !cap.is_zero()),
        lmp_warning: lmp.map(|(first, threshold)| LmpWarning {
            threshold,
            year: first,
            is_from_start: first == year,
        }),
        rent_control: rent_control_check(
            assumptions.furnished_rent,
            form.form.number("floor_area"),
            form.form.number("increased_reference_rent"),
        ),
        energy: energy_notice(form, assumptions, parameters, &projection.years)?,
        property_growth: assumptions.property_growth,
        projection,
    })
}

fn energy_notice(
    form: &RentalForm,
    assumptions: &Assumptions,
    parameters: &ParametersByYear,
    projection: &[ProjectedYear],
) -> Result<Option<EnergyNotice>, RentalError> {
    let years: Vec<i32> = projection.iter().map(|year| year.calendar_year).collect();
    let Some(class) = form.energy_class() else {
        return Ok(None);
    };
    let calendar = energy_class_calendar(Some(class), &years, parameters)?;
    let (Some(first), Some(last)) = (calendar.first(), calendar.last()) else {
        return Ok(None);
    };
    let ban_year = Some(last.ban_year).filter(|year| *year != 0);
    let is_rent_frozen = calendar.iter().any(|status| status.is_rent_frozen());
    if ban_year.is_none() && !is_rent_frozen {
        return Ok(None);
    }
    let banned = calendar.iter().filter(|status| status.is_banned());
    let banned_years: Vec<i32> = banned.map(|status| status.year).collect();
    let first_banned = banned_years.first().copied();
    Ok(Some(EnergyNotice {
        class: form.form.text("energy_class").to_owned(),
        is_banned_from_start: first_banned == Some(first.year),
        ban_number: first_banned.map(|year| year - first.year + 1),
        banned_years,
        ban_year,
        is_rent_frozen,
        rent_growth: assumptions.rent_growth,
    }))
}

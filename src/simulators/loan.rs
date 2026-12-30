//! Loan simulator: its form, and the calculation.

use std::sync::LazyLock;

use rust_decimal::Decimal;
use sqlx::PgExecutor;

use super::{
    fields::{Field, Options, fraction},
    form::{Form, Inputs, Source, Surroundings, TICKED},
};
use crate::{
    db,
    domain::{
        loan::{
            LoanError,
            debt_ratio::{DebtRatio, DebtRatioRequest, debt_ratio},
            parameters::LoanParameters,
            prepayment::{EarlyFee, Keep, LoanKind, Prepayment, PrepaymentRequest, prepay},
            schedule::{Insurance, MAX_MONTHS},
            simulation::{Loan, LoanRequest, Question, simulate},
        },
        tax_parameters::MissingParameters,
    },
    i18n::Lang,
};

const LOAN: &str = "loan";
const FIRST_YEAR: i16 = 1970;
const LAST_YEAR: i16 = 2100;
/// In percent: what banks usually do. It can be changed in the page.
const USUAL_RENT_SHARE: Decimal = Decimal::from_parts(70, 0, 0, false, 0);

pub const NEW: &str = "new";
pub const CURRENT: &str = "current";
pub const SITUATIONS: Options = &[
    (NEW, "loan.option.situation.new"),
    (CURRENT, "loan.option.situation.current"),
];

pub const MORTGAGE: &str = "mortgage";
pub const KINDS: Options = &[
    (MORTGAGE, "loan.option.kind.mortgage"),
    ("car", "loan.option.kind.car"),
    ("works", "loan.option.kind.works"),
    ("personal", "loan.option.kind.personal"),
];

pub const MONTHLY_PAYMENT: &str = "monthly_payment";
pub const PRINCIPAL: &str = "principal";
pub const DURATION: &str = "duration";
const SEARCHED: Options = &[
    (MONTHLY_PAYMENT, "loan.option.solve_for.monthly_payment"),
    (PRINCIPAL, "loan.option.solve_for.principal"),
    (DURATION, "loan.option.solve_for.duration"),
];
const PAYMENT_OR_DURATION: Options = &[
    (MONTHLY_PAYMENT, "loan.option.solve_for.monthly_payment"),
    (DURATION, "loan.option.solve_for.duration"),
];

const YEARS: &str = "years";
const UNITS: Options = &[(YEARS, "unit.years"), ("months", "unit.months")];

const INITIAL_CAPITAL: &str = "initial_capital";
const REMAINING_CAPITAL: &str = "remaining_capital";
const EUROS: &str = "amount";
const INSURANCE_MODES: Options = &[
    (INITIAL_CAPITAL, "loan.option.insurance.initial_capital"),
    (REMAINING_CAPITAL, "loan.option.insurance.remaining_capital"),
    (EUROS, "loan.option.insurance.amount"),
];
/// The initial capital of a current loan is not known.
const CURRENT_INSURANCE_MODES: Options = &[
    (EUROS, "loan.option.insurance.amount"),
    (REMAINING_CAPITAL, "loan.option.insurance.remaining_capital"),
];

const LEGAL: &str = "legal";
const NONE: &str = "none";
const TYPED: &str = "typed";
const EARLY_FEES: Options = &[
    (LEGAL, "loan.option.early_fee.legal"),
    (NONE, "loan.option.early_fee.none"),
    (TYPED, "loan.option.early_fee.typed"),
];

/// Which schedule is shown: a choice of display, not kept in the scenarios.
pub const SCHEDULE_VIEW: &str = "schedule_view";
pub const WITH: &str = "with";
pub const WITHOUT: &str = "without";
const VIEWS: Options = &[
    (WITH, "loan.schedule.with"),
    (WITHOUT, "loan.schedule.without"),
];

/// Shown fields that cannot stay empty. The others then count as zero. Those of the optional
/// sections are told in their section, without blocking the rest of the page.
const NEEDED: [&str; 6] = [
    "principal",
    "duration",
    "remaining_capital",
    "remaining_payments",
    "total_monthly_payment",
    "loan_monthly_payment",
];
const ABOVE_ZERO: [&str; 4] = [
    "principal",
    "remaining_capital",
    "total_monthly_payment",
    "loan_monthly_payment",
];

pub static FIELDS: LazyLock<Vec<Field>> = LazyLock::new(|| {
    const NEW_LOAN: &str = "situation:new";
    const CURRENT_LOAN: &str = "situation:current";
    const MAX_DURATION: i64 = MAX_MONTHS as i64;
    let amount = |name| Field::amount(LOAN, name);
    let monthly = |name| Field::amount(LOAN, name).unit("unit.euro_month");
    let whole = |name| Field::whole(LOAN, name, 1, MAX_DURATION);
    let rate = |name, max| Field::rate(LOAN, name, max);
    let choice = |name, options| Field::choice(LOAN, name, options);
    vec![
        choice("situation", SITUATIONS).example(NEW),
        choice("loan_kind", KINDS).example(MORTGAGE),
        choice("solve_for", SEARCHED)
            .visible_if(NEW_LOAN)
            .without_js("loan.without_js.new")
            .example(MONTHLY_PAYMENT),
        choice("current_solve_for", PAYMENT_OR_DURATION)
            .visible_if(CURRENT_LOAN)
            .without_js("loan.without_js.current")
            .example(MONTHLY_PAYMENT),
        amount("principal")
            .visible_if(format!("{NEW_LOAN};solve_for:monthly_payment,duration"))
            .without_js("loan.without_js.principal")
            .example("200000"),
        amount("remaining_capital")
            .visible_if(CURRENT_LOAN)
            .without_js("loan.without_js.current")
            .example("120000"),
        monthly("total_monthly_payment")
            .visible_if(format!("{NEW_LOAN};solve_for:principal"))
            .without_js("loan.without_js.total_monthly_payment")
            .example("1200"),
        monthly("loan_monthly_payment")
            .visible_if(format!(
                "{NEW_LOAN};solve_for:duration|{CURRENT_LOAN};current_solve_for:duration"
            ))
            .without_js("loan.without_js.loan_monthly_payment")
            .example("1300"),
        whole("duration")
            .visible_if(format!("{NEW_LOAN};solve_for:monthly_payment,principal"))
            .without_js("loan.without_js.duration")
            .example("20"),
        choice("duration_unit", UNITS)
            .visible_if(format!("{NEW_LOAN};solve_for:monthly_payment,principal"))
            .example(YEARS),
        whole("remaining_payments")
            .unit("unit.months")
            .visible_if(format!("{CURRENT_LOAN};current_solve_for:monthly_payment"))
            .without_js("loan.without_js.remaining_payments")
            .example("120"),
        rate("rate", 30).required().example("3.60"),
        Field::date(LOAN, "first_payment_on").with_help(),
        choice("insurance_mode", INSURANCE_MODES)
            .visible_if(NEW_LOAN)
            .without_js("loan.without_js.new")
            .example(INITIAL_CAPITAL),
        choice("current_insurance_mode", CURRENT_INSURANCE_MODES)
            .visible_if(CURRENT_LOAN)
            .without_js("loan.without_js.current")
            .example(EUROS),
        rate("insurance_rate", 10)
            .unit("unit.percent_year")
            .visible_if(format!(
                "{NEW_LOAN};insurance_mode:initial_capital,remaining_capital\
                 |{CURRENT_LOAN};current_insurance_mode:remaining_capital"
            ))
            .without_js("loan.without_js.insurance_rate")
            .example("0.30"),
        monthly("insurance_amount")
            .visible_if(format!(
                "{NEW_LOAN};insurance_mode:amount|{CURRENT_LOAN};current_insurance_mode:amount"
            ))
            .without_js("loan.without_js.insurance_amount")
            .example("50"),
        amount("arrangement_fee")
            .visible_if(NEW_LOAN)
            .without_js("loan.without_js.new")
            .example("1000"),
        amount("guarantee_fee")
            .visible_if(NEW_LOAN)
            .without_js("loan.without_js.new")
            .example("2500"),
        amount("other_fees")
            .visible_if(NEW_LOAN)
            .without_js("loan.without_js.new")
            .example("0"),
        Field::flag(LOAN, "insurance_required")
            .with_info()
            .visible_if(NEW_LOAN)
            .without_js("loan.without_js.new")
            .example(TICKED),
        // Without an amount, there is no early repayment. The optional sections open empty: an
        // invented figure hidden there would mix with the real loan.
        amount("prepayment_amount"),
        whole("prepayment_after"),
        choice("prepayment_keeps", PAYMENT_OR_DURATION)
            .optional()
            .example(MONTHLY_PAYMENT),
        choice("prepayment_fee_mode", EARLY_FEES)
            .optional()
            .with_info()
            .example(LEGAL),
        amount("prepayment_fee_amount")
            .visible_if("prepayment_fee_mode:typed")
            .without_js("loan.without_js.prepayment_fee_amount"),
        Field::flag(LOAN, "signed_since_threshold")
            .with_info()
            .visible_if(format!("{NEW_LOAN};loan_kind:car,works,personal"))
            .without_js("loan.without_js.signed_since_threshold")
            .example(TICKED),
        choice(SCHEDULE_VIEW, VIEWS).optional().example(WITH),
        // Without an income, there is no debt ratio.
        monthly("income"),
        monthly("other_loans").with_help(),
        monthly("rents"),
        rate("rent_share_counted", 100).with_info().example("70"),
    ]
});

pub struct LoanForm {
    pub form: Form,
}

impl LoanForm {
    pub fn read(lang: Lang, source: &Source<'_>) -> Self {
        let mut form = Form::read(lang, &FIELDS, Surroundings::default(), source);
        // All decided before anything is ignored: a rule depends on other fields.
        let hidden: Vec<&Field> = FIELDS
            .iter()
            .filter(|field| !form.is_shown(field))
            .collect();
        for field in &hidden {
            form.forgive(&field.name);
        }
        let is_hidden = |name: &str| hidden.iter().any(|field| field.name == name);
        for name in NEEDED {
            if !is_hidden(name) && !form.is_wrong(name) && form.is_empty(name) {
                form.refuse(name, lang.text("loan.error.value_missing"));
            }
        }
        for name in ABOVE_ZERO {
            if !is_hidden(name) && form.number(name).is_some_and(|value| value.is_zero()) {
                form.refuse(name, lang.text("loan.error.not_above_zero"));
            }
        }
        if !is_hidden("duration") && typed_months(&form).is_some_and(|months| months > MAX_MONTHS) {
            let (years, months) = ((MAX_MONTHS / 12).to_string(), MAX_MONTHS.to_string());
            let values = [("years", years.as_str()), ("months", months.as_str())];
            form.refuse("duration", lang.text_with("loan.error.duration", &values));
        }
        // The schedule goes up to 35 years further.
        let first_payment = form.date("first_payment_on");
        if first_payment.is_some_and(|date| !(FIRST_YEAR..=LAST_YEAR).contains(&date.year())) {
            let (from, to) = (FIRST_YEAR.to_string(), LAST_YEAR.to_string());
            let values = [("from", from.as_str()), ("to", to.as_str())];
            form.refuse(
                "first_payment_on",
                lang.text_with("loan.error.first_payment_year", &values),
            );
        }
        Self { form }
    }

    pub fn is_mortgage(&self) -> bool {
        self.form.is("loan_kind", MORTGAGE)
    }

    pub fn is_current(&self) -> bool {
        self.form.is("situation", CURRENT)
    }

    fn kind(&self) -> LoanKind {
        if self.is_mortgage() {
            LoanKind::Mortgage
        } else {
            LoanKind::Consumer
        }
    }

    /// What is searched: the monthly payment, the principal or the duration.
    pub fn searched(&self) -> &str {
        self.form.text(if self.is_current() {
            "current_solve_for"
        } else {
            "solve_for"
        })
    }

    pub fn hides_prepayment_in_schedule(&self) -> bool {
        self.form.is(SCHEDULE_VIEW, WITHOUT)
    }

    fn insurance(&self) -> Insurance {
        let mode = self.form.text(if self.is_current() {
            "current_insurance_mode"
        } else {
            "insurance_mode"
        });
        let rate = self.form.fraction("insurance_rate");
        match mode {
            INITIAL_CAPITAL => Insurance::InitialCapital(rate),
            REMAINING_CAPITAL => Insurance::RemainingCapital(rate),
            _ => Insurance::Amount(self.form.amount("insurance_amount")),
        }
    }

    /// Of a valid form. The hidden fields are not read.
    pub fn request(&self) -> LoanRequest {
        let form = &self.form;
        let is_running = self.is_current();
        let (principal, months) = if is_running {
            ("remaining_capital", form.whole("remaining_payments"))
        } else {
            ("principal", typed_months(form))
        };
        let (principal, months) = (form.amount(principal), months.unwrap_or_default());
        let question = match self.searched() {
            PRINCIPAL => Question::Principal {
                monthly_payment: form.amount("total_monthly_payment"),
                months,
            },
            DURATION => Question::Duration {
                principal,
                monthly_payment: form.amount("loan_monthly_payment"),
            },
            _ => Question::MonthlyPayment { principal, months },
        };
        LoanRequest {
            question,
            rate: form.fraction("rate"),
            insurance: self.insurance(),
            is_insurance_required: is_running || form.is_ticked("insurance_required"),
            fees: ["arrangement_fee", "guarantee_fee", "other_fees"]
                .iter()
                .map(|name| form.amount(name))
                .sum(),
            first_payment_on: form.date("first_payment_on"),
            is_running,
        }
    }

    /// None when the section is empty, or its amount zero.
    pub fn prepayment(&self) -> Option<PrepaymentRequest> {
        let form = &self.form;
        let amount = form.amount("prepayment_amount");
        if amount.is_zero() {
            return None;
        }
        let refunds_fees =
            !self.is_current() && !self.is_mortgage() && form.is_ticked("signed_since_threshold");
        Some(PrepaymentRequest {
            amount,
            after: form.whole("prepayment_after"),
            keep: if form.is("prepayment_keeps", DURATION) {
                Keep::Duration
            } else {
                Keep::MonthlyPayment
            },
            kind: self.kind(),
            early_fee: match form.text("prepayment_fee_mode") {
                NONE => EarlyFee::None,
                TYPED => EarlyFee::Typed(form.number("prepayment_fee_amount")),
                _ => EarlyFee::Legal,
            },
            lender_fees: if refunds_fees {
                form.amount("arrangement_fee")
            } else {
                Decimal::ZERO
            },
        })
    }

    /// None without an income. An income of zero is told by the calculation.
    fn debt_ratio(&self) -> Option<DebtRatioRequest> {
        let share = self.form.number("rent_share_counted");
        Some(DebtRatioRequest {
            income: self.form.number("income")?,
            other_loans: self.form.amount("other_loans"),
            rents: self.form.amount("rents"),
            rent_share_counted: fraction(share.unwrap_or(USUAL_RENT_SHARE)),
            kind: self.kind(),
        })
    }

    /// What a scenario keeps. The hidden numbers are emptied: the page leaves there those of
    /// the invented example, which must never come back in a real scenario.
    pub fn to_inputs(&self) -> Inputs {
        let mut inputs = self.form.to_inputs();
        inputs.remove(SCHEDULE_VIEW);
        for field in FIELDS.iter() {
            if field.neutral().is_empty() && !self.form.is_shown(field) {
                inputs.insert(field.name.clone(), String::new());
            }
        }
        inputs
    }
}

fn typed_months(form: &Form) -> Option<usize> {
    let duration: usize = form.whole("duration")?;
    let factor = if form.is("duration_unit", YEARS) {
        12
    } else {
        1
    };
    Some(duration * factor)
}

/// A loan, and its optional sections: None when they are empty, or what they miss.
pub struct Simulation {
    pub request: LoanRequest,
    pub loan: Loan,
    pub prepayment: Option<Result<(PrepaymentRequest, Prepayment), String>>,
    pub debt_ratio: Option<Result<DebtRatio, String>>,
}

impl Simulation {
    pub fn done_prepayment(&self) -> Option<&(PrepaymentRequest, Prepayment)> {
        self.prepayment.as_ref()?.as_ref().ok()
    }

    pub fn done_debt_ratio(&self) -> Option<&DebtRatio> {
        self.debt_ratio.as_ref()?.as_ref().ok()
    }

    /// The insurance goes down every month with the remaining capital.
    pub fn has_falling_insurance(&self) -> bool {
        matches!(self.request.insurance, Insurance::RemainingCapital(_))
            && !self.loan.insurance().is_zero()
    }

    pub fn has_insurance_outside_apr(&self) -> bool {
        !self.loan.insurance().is_zero() && !self.request.is_insurance_required
    }
}

/// Parameters of the current year. To read once, then give to every [`simulate_form`].
pub async fn load_parameters(db: impl PgExecutor<'_>, year: i16) -> sqlx::Result<LoanParameters> {
    let years = db::tax_parameters::load(db).await?;
    Ok(LoanParameters::in_force(&years, year.into()))
}

/// The result, or what prevents it: (label of the field or nothing, message).
pub fn simulate_form(
    form: &LoanForm,
    parameters: &LoanParameters,
) -> Result<Simulation, Vec<(String, String)>> {
    let lang = form.form.lang;
    if !form.form.is_valid() {
        return Err(form.form.labelled_mistakes());
    }
    let explain = |error: LoanError| explain(lang, &error);
    let request = form.request();
    let loan = simulate(&request).map_err(|error| vec![(String::new(), explain(error))])?;
    let prepayment = form.prepayment().map(|asked| {
        prepay(&request, &loan, &asked, parameters)
            .map(|done| (asked, done))
            .map_err(explain)
    });
    let debt_ratio = form
        .debt_ratio()
        .map(|asked| debt_ratio(&request, &loan, &asked, parameters).map_err(explain));
    Ok(Simulation {
        request,
        loan,
        prepayment,
        debt_ratio,
    })
}

fn explain(lang: Lang, error: &LoanError) -> String {
    match error {
        LoanError::PaymentTooLow(interest) => lang.text_with(
            "loan.error.payment_too_low",
            &[("amount", &lang.money(*interest))],
        ),
        LoanError::TooLong => {
            let (years, months) = ((MAX_MONTHS / 12).to_string(), MAX_MONTHS.to_string());
            lang.text_with(
                "loan.error.too_long",
                &[("years", &years), ("months", &months)],
            )
        }
        LoanError::InsuranceTooHigh => lang.text("loan.error.insurance_too_high"),
        LoanError::NothingToBorrow => lang.text("loan.error.nothing_to_borrow"),
        LoanError::FeesTooHigh => lang.text("loan.error.fees_too_high"),
        LoanError::PrepaymentDateMissing => lang.text("loan.error.prepayment_date_missing"),
        LoanError::PrepaymentTooLate(last) => lang.text_with(
            "loan.error.prepayment_too_late",
            &[("last", &last.to_string())],
        ),
        LoanError::TooShort => lang.text("loan.error.too_short"),
        LoanError::EarlyFeeMissing => lang.text("loan.error.early_fee_missing"),
        LoanError::NoIncome => lang.text("loan.error.no_income"),
        LoanError::MissingParameters(missing) => explain_missing(lang, missing),
    }
}

fn explain_missing(lang: Lang, missing: &MissingParameters) -> String {
    let year = missing.year.to_string();
    let names = super::parameter_names(lang, &missing.missing).join(" ; ");
    lang.text_with(
        "loan.error.missing_parameters",
        &[("year", &year), ("names", &names)],
    )
}

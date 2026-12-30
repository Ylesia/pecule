//! Results of the loan simulator, ready for the template.

use std::collections::BTreeMap;

use askama::filters::Safe;
use rust_decimal::Decimal;

use super::charts;
use crate::{
    domain::{
        legal_rules::REFUSABLE_PREPAYMENT_SHARE,
        loan::{
            debt_ratio::DebtRatio,
            parameters::LoanParameters,
            prepayment::{Keep, Prepayment},
            schedule::{LoanYear, Payment, by_year},
            simulation::Loan,
        },
    },
    simulators::loan::{DURATION, LoanForm, PRINCIPAL, Simulation, simulate_form},
    web::{
        error::AppError,
        page::{Page, Plain},
        simulator::{embedded_json, view::Mistakes},
    },
};

pub enum Results {
    Wrong(Mistakes),
    Done(Box<Done>),
}

pub struct PrepaymentView {
    pub done: Prepayment,
    pub is_gain: bool,
    /// "in January 2032" or "after payment 12".
    pub when: String,
    pub effect: String,
    /// The contract can refuse a small early repayment.
    pub can_be_refused: bool,
    /// The same for a current loan, whose first amount is not known.
    pub could_be_refused: bool,
    pub has_unknown_fees: bool,
    pub shows_refunded_fees: bool,
}

pub struct Done {
    pub loan: Loan,
    pub is_current: bool,
    /// Without insurance.
    pub last_payment: Decimal,
    pub result_label: String,
    pub result: String,
    /// What the main figure is made of.
    pub details: String,
    pub insurance_outside_apr: bool,
    pub prepayment: Option<PrepaymentView>,
    pub debt_ratio: Option<DebtRatio>,
    /// The usual limit of the banks, when the loan is longer.
    pub exceeded_duration: Option<String>,
    /// What an optional section misses.
    pub no_prepayment: String,
    pub no_debt_ratio: String,
    pub section_mistakes: Option<Safe<String>>,
    /// The schedule and the bars take the early repayment into account.
    pub schedule_has_prepayment: bool,
    pub has_dates: bool,
    pub is_schedule_open: bool,
    pub years: Vec<LoanYear>,
    pub curve: Safe<String>,
    pub curve_description: String,
    pub cost_title: String,
    pub bars_title: String,
    pub schedule_summary: String,
    pub bars: Safe<String>,
}

impl Done {
    /// "2027", or "Year 2" when the date of the first payment is not known.
    pub fn year_name(&self, page: &Page, year: &LoanYear) -> String {
        year_name(page, year, self.has_dates)
    }

    pub fn has_insurance(&self) -> bool {
        !self.loan.insurance().is_zero()
    }
}

impl Page {
    /// The monthly payment is rounded to the cent: the loan can end a few months earlier.
    pub fn ends_early(&self, loan: &Loan) -> String {
        self.lang.text_with(
            "loan.result.ends_early",
            &[
                ("months", &loan.months().to_string()),
                ("requested", &loan.requested_months.to_string()),
            ],
        )
    }

    pub fn loan_apr(&self, loan: &Loan) -> String {
        loan.apr.map_or_else(
            || "\u{2014}".to_owned(),
            |apr| self.percent(apr * Decimal::ONE_HUNDRED, 2),
        )
    }

    /// 0.3512 gives "35,1 %".
    pub fn share(&self, fraction: impl Plain<Decimal>) -> String {
        self.percent(fraction.plain() * Decimal::ONE_HUNDRED, 1)
    }

    /// Text that says how much is repaid early, and when.
    pub fn repaid(&self, key: &str, prepayment: &PrepaymentView) -> String {
        self.lang.text_with(
            key,
            &[
                ("amount", &self.money(prepayment.done.amount)),
                ("when", &prepayment.when),
            ],
        )
    }

    /// "17 years and 3 months".
    pub fn duration(&self, months: usize) -> String {
        let (years, months) = (months / 12, months % 12);
        let mut parts = Vec::new();
        if years > 0 {
            parts.push(self.count("loan.duration.years", years));
        }
        if months > 0 {
            parts.push(self.count("loan.duration.months", months));
        }
        parts.join(&format!(" {} ", self.t("loan.duration.and")))
    }
}

pub fn year_name(page: &Page, year: &LoanYear, has_dates: bool) -> String {
    let number = year.year.to_string();
    if has_dates {
        number
    } else {
        page.with("loan.year", "number", number)
    }
}

impl Results {
    pub fn new(
        page: &Page,
        form: &LoanForm,
        parameters: &LoanParameters,
        is_schedule_open: bool,
    ) -> Result<Self, AppError> {
        let simulation = match simulate_form(form, parameters) {
            Ok(simulation) => simulation,
            Err(mistakes) => return Ok(Self::Wrong(Mistakes::new(&form.form, mistakes)?)),
        };
        let (result_label, result) = main_figure(page, form, &simulation);
        let details = details(page, form, &simulation);
        let insurance_outside_apr = simulation.has_insurance_outside_apr();
        let section_mistakes = section_mistakes(form, &simulation)?;
        let prepayment = prepayment_view(page, form, &simulation);
        let schedule_has_prepayment = prepayment.is_some() && !form.hides_prepayment_in_schedule();
        let reason = |message: Option<&String>| message.cloned().unwrap_or_default();
        let Simulation {
            request,
            loan,
            prepayment: asked_prepayment,
            debt_ratio,
        } = simulation;
        let no_debt_ratio = reason(debt_ratio.as_ref().and_then(|r| r.as_ref().err()));
        let debt_ratio = debt_ratio.and_then(Result::ok);
        let has_dates = request.first_payment_on.is_some();
        let shown = prepayment.as_ref().filter(|_| schedule_has_prepayment);
        let has_prepayment = prepayment.is_some();
        // The cost is always that of the loan without its early repayment.
        let cost_title = if has_prepayment {
            "loan.cost.title_without_prepayment"
        } else {
            "loan.cost.title"
        };
        let bars_title = match (has_prepayment, schedule_has_prepayment) {
            (false, _) => "loan.chart.bars_title",
            (true, true) => "loan.chart.bars_title_with",
            (true, false) => "loan.chart.bars_title_without",
        };
        let schedule_summary = if has_dates {
            "loan.schedule.summary"
        } else {
            "loan.schedule.summary_without_dates"
        };
        let years = by_year(shown.map_or(&loan.payments, |shown| &shown.done.payments));
        Ok(Self::Done(Box::new(Done {
            is_current: request.is_running,
            last_payment: loan
                .last_payment()
                .map_or(Decimal::ZERO, Payment::without_insurance),
            result_label,
            result,
            details,
            insurance_outside_apr,
            no_prepayment: reason(asked_prepayment.as_ref().and_then(|p| p.as_ref().err())),
            no_debt_ratio,
            exceeded_duration: exceeded_duration(page, debt_ratio.as_ref()),
            debt_ratio,
            section_mistakes,
            schedule_has_prepayment,
            has_dates,
            is_schedule_open,
            curve: charts::remaining_capital(page, &loan, prepayment.as_ref().map(|p| &p.done))?,
            curve_description: curve_description(page, &loan, prepayment.as_ref()),
            cost_title: page.t(cost_title),
            bars_title: page.t(bars_title),
            schedule_summary: page.t(schedule_summary),
            bars: charts::yearly_bars(page, &years, has_dates)?,
            years,
            prepayment,
            loan,
        })))
    }
}

fn exceeded_duration(page: &Page, debt_ratio: Option<&DebtRatio>) -> Option<String> {
    let benchmark = debt_ratio?.benchmark.as_ref()?;
    let months = usize::try_from(benchmark.months_max).ok()?;
    benchmark.is_too_long.then(|| page.duration(months))
}

fn main_figure(page: &Page, form: &LoanForm, simulation: &Simulation) -> (String, String) {
    let loan = &simulation.loan;
    let (label, figure) = match form.searched() {
        PRINCIPAL => ("loan.result.principal", page.whole_money(loan.principal)),
        DURATION if form.is_current() => (
            "loan.result.remaining_duration",
            page.duration(loan.months()),
        ),
        DURATION => ("loan.result.duration", page.duration(loan.months())),
        _ => {
            let label = if loan.monthly_insurance().is_zero() {
                "loan.result.monthly_payment"
            } else {
                "loan.result.monthly_payment_insured"
            };
            (label, page.money(loan.total_monthly_payment()))
        }
    };
    (page.t(label), figure)
}

/// What the curve shows, for someone who does not see it.
fn curve_description(page: &Page, loan: &Loan, prepayment: Option<&PrepaymentView>) -> String {
    let months = loan.months().to_string();
    let amount = page.money(loan.principal);
    let mut values = vec![("amount", amount.as_str()), ("months", months.as_str())];
    let shorter = prepayment.map(|shown| shown.done.payments.len().to_string());
    let key = if let Some(shorter) = &shorter {
        values.push(("shorter", shorter));
        "loan.chart.description_with_prepayment"
    } else {
        "loan.chart.description"
    };
    page.lang.text_with(key, &values)
}

fn details(page: &Page, form: &LoanForm, simulation: &Simulation) -> String {
    let loan = &simulation.loan;
    let mut sentences = Vec::new();
    if form.searched() == DURATION {
        sentences.push(page.count("loan.result.months", loan.months()));
    }
    let is_other_figure = matches!(form.searched(), DURATION | PRINCIPAL);
    if loan.monthly_insurance().is_zero() {
        sentences.push(if is_other_figure {
            let amount = page.money(loan.total_monthly_payment());
            page.with("loan.result.payment", "amount", amount)
        } else {
            page.t("loan.result.no_insurance")
        });
        return sentences.join(" ");
    }
    let falling = if simulation.has_falling_insurance() {
        format!(" {}", page.t("loan.result.falling_insurance"))
    } else {
        String::new()
    };
    let key = if is_other_figure {
        "loan.result.payment_split"
    } else {
        "loan.result.split"
    };
    sentences.push(page.lang.text_with(
        key,
        &[
            ("amount", &page.money(loan.total_monthly_payment())),
            ("loan", &page.money(loan.monthly_payment)),
            ("insurance", &page.money(loan.monthly_insurance())),
            ("falling", &falling),
        ],
    ));
    sentences.join(" ")
}

/// Message of an incomplete section, for the field to fill.
fn section_mistakes(
    form: &LoanForm,
    simulation: &Simulation,
) -> Result<Option<Safe<String>>, AppError> {
    let mut messages = BTreeMap::new();
    if let Some(Err(message)) = &simulation.prepayment {
        let field = if form.form.is_empty("prepayment_after") {
            "prepayment_after"
        } else {
            "prepayment_amount"
        };
        messages.insert(field, message);
    }
    if let Some(Err(message)) = &simulation.debt_ratio {
        messages.insert("income", message);
    }
    if messages.is_empty() {
        return Ok(None);
    }
    embedded_json(&messages).map(Some)
}

pub fn prepayment_view(
    page: &Page,
    form: &LoanForm,
    simulation: &Simulation,
) -> Option<PrepaymentView> {
    let (asked, done) = simulation.done_prepayment()?;
    let loan = &simulation.loan;
    let is_small = done.amount <= REFUSABLE_PREPAYMENT_SHARE * loan.principal;
    let (is_current, is_mortgage) = (form.is_current(), form.is_mortgage());
    let when = match done.date {
        Some(date) => page.with("loan.prepayment.in_month", "month", page.month_year(date)),
        None => page.with(
            "loan.prepayment.after_payment",
            "number",
            done.after.to_string(),
        ),
    };
    let mut effect = Vec::new();
    if done.is_settled() {
        effect.push(page.count("loan.prepayment.settled", done.months_saved));
    } else {
        if done.months_saved > 0 {
            effect.push(page.count("loan.prepayment.shorter", done.months_saved));
        } else if asked.keep != Keep::Duration {
            effect.push(page.t("loan.prepayment.same_duration"));
        }
        if asked.keep == Keep::Duration {
            let new = done.new_monthly_payment.unwrap_or_default();
            effect.push(page.lang.text_with(
                "loan.prepayment.new_payment",
                &[
                    ("new", &page.money(new)),
                    ("old", &page.money(loan.monthly_payment)),
                ],
            ));
        }
    }
    effect.push(if done.early_fee.is_zero() {
        page.t("loan.prepayment.no_fee")
    } else {
        page.with("loan.prepayment.fee", "amount", page.money(done.early_fee))
    });
    Some(PrepaymentView {
        when,
        effect: effect.join(" "),
        can_be_refused: is_mortgage && !is_current && is_small && !done.is_settled(),
        could_be_refused: is_mortgage && is_current && !done.is_settled(),
        has_unknown_fees: is_current && !is_mortgage && done.is_settled(),
        shows_refunded_fees: asked.lender_fees > Decimal::ZERO,
        is_gain: done.net_gain() > Decimal::ZERO,
        done: done.clone(),
    })
}

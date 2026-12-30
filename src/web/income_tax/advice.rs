//! "Have I thought of it?": benefits that are not used, income not to declare. No calculation.

use rust_decimal::Decimal;

use super::steps::say;
use crate::{
    domain::income_tax::{benefits::Benefits, parameters::IncomeTaxParameters},
    web::page::Page,
};

/// Lower limits of some kinds of home help. Only for this reminder: check them once a year with
/// the tax parameters.
const GARDENING_LIMIT: i64 = 5_000;
const COMPUTING_LIMIT: i64 = 3_000;
const REPAIRS_LIMIT: i64 = 500;

pub struct Advice {
    pub title: String,
    pub text: String,
}

pub struct AdvicePanel {
    pub unused: Vec<Advice>,
    pub exempt: Vec<Advice>,
    pub removed: Advice,
}

impl AdvicePanel {
    pub fn new(page: &Page, benefits: &Benefits, parameters: &IncomeTaxParameters) -> Self {
        Self {
            unused: unused_benefits(page, benefits, parameters),
            exempt: exempt_income(page, parameters),
            removed: Advice {
                title: page.t("income_tax.advice.school_fees.title"),
                text: page.t("income_tax.advice.school_fees.text"),
            },
        }
    }
}

fn unused_benefits(
    page: &Page,
    benefits: &Benefits,
    parameters: &IncomeTaxParameters,
) -> Vec<Advice> {
    let euros = |amount: i64| page.whole_money(Decimal::from(amount));
    let rate = |fraction| ("rate", page.rate(fraction));
    let limit = |amount| ("limit", page.whole_money(amount));
    let share = |fraction| ("limit", page.rate(fraction));
    let is_used = |amount: Decimal| !amount.is_zero();
    let mut filers = benefits.filers.iter();
    let advice = [
        (
            is_used(benefits.home_help_expenses),
            "income_tax.advice.home_help.title",
            say(
                page,
                "income_tax.advice.home_help.text",
                [
                    rate(parameters.home_help_rate),
                    limit(parameters.home_help_cap),
                    ("gardening", euros(GARDENING_LIMIT)),
                    ("computing", euros(COMPUTING_LIMIT)),
                    ("repairs", euros(REPAIRS_LIMIT)),
                ],
            ),
        ),
        (
            benefits
                .childcare
                .iter()
                .any(|child| is_used(child.expenses)),
            "income_tax.advice.childcare.title",
            say(
                page,
                "income_tax.advice.childcare.text",
                [
                    rate(parameters.childcare_rate),
                    limit(parameters.childcare_cap),
                ],
            ),
        ),
        (
            is_used(benefits.donations),
            "income_tax.advice.donations.title",
            say(
                page,
                "income_tax.advice.donations.text",
                [
                    rate(parameters.donations_rate),
                    share(parameters.donations_income_limit),
                ],
            ),
        ),
        (
            is_used(benefits.aid_donations),
            "income_tax.advice.aid_donations.title",
            say(
                page,
                "income_tax.advice.aid_donations.text",
                [
                    rate(parameters.aid_donations_rate),
                    limit(parameters.aid_donations_cap),
                ],
            ),
        ),
        (
            filers.clone().any(|filer| is_used(filer.union_dues)),
            "income_tax.advice.union_dues.title",
            say(
                page,
                "income_tax.advice.union_dues.text",
                [
                    rate(parameters.union_dues_rate),
                    share(parameters.union_dues_salary_limit),
                ],
            ),
        ),
        (
            filers.any(|filer| is_used(filer.per)),
            "income_tax.advice.per.title",
            page.t("income_tax.advice.per.text"),
        ),
        (
            is_used(benefits.adult_child_support),
            "income_tax.advice.adult_child_support.title",
            say(
                page,
                "income_tax.advice.adult_child_support.text",
                [limit(parameters.adult_child_support_max)],
            ),
        ),
        (
            is_used(benefits.other_reduction) || is_used(benefits.other_credit),
            "income_tax.advice.others.title",
            say(
                page,
                "income_tax.advice.others.text",
                [limit(parameters.tax_breaks_overall_cap)],
            ),
        ),
    ];
    advice
        .into_iter()
        .filter(|(is_used, ..)| !is_used)
        .map(|(_, title, text)| Advice {
            title: page.t(title),
            text,
        })
        .collect()
}

fn exempt_income(page: &Page, parameters: &IncomeTaxParameters) -> Vec<Advice> {
    let limit = page.whole_money(parameters.overtime_exemption_cap);
    let overtime = Advice {
        title: page.t("income_tax.advice.overtime.title"),
        text: page.with("income_tax.advice.overtime.text", "limit", limit),
    };
    let others = [
        "savings_books",
        "profit_sharing",
        "employer_top_up",
        "pea",
        "family_benefits",
        "value_bonus",
    ];
    let others = others.map(|name| Advice {
        title: page.t(&format!("income_tax.advice.{name}.title")),
        text: page.t(&format!("income_tax.advice.{name}.text")),
    });
    std::iter::once(overtime).chain(others).collect()
}

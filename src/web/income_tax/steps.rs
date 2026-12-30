//! The income tax explained step by step, in plain sentences. No calculation here: all comes
//! from the simulation.

use rust_decimal::Decimal;

use crate::{
    domain::{
        income_tax::{
            benefits::{BenefitKind, BenefitLine},
            brackets::BracketTable,
            household::{Filer, FilerIncome, increase_as_salary},
        },
        rental::Regime,
    },
    simulators::income_tax::Simulation,
    web::page::Page,
};

pub struct Step {
    pub title: String,
    pub sentences: Vec<String>,
    pub result: String,
}

/// Text of `key` with several values.
pub fn say<const N: usize>(page: &Page, key: &str, values: [(&str, String); N]) -> String {
    let values = values.each_ref().map(|(name, text)| (*name, text.as_str()));
    page.lang.text_with(key, &values)
}

fn is_nonzero(amount: &Decimal) -> bool {
    !amount.is_zero()
}

/// "Home help", or "PER: Partner1".
pub fn benefit_name(page: &Page, line: &BenefitLine, names: &[String]) -> String {
    let key = match line.kind {
        BenefitKind::HomeHelp => "income_tax.benefit.home_help",
        BenefitKind::Childcare => "income_tax.benefit.childcare",
        BenefitKind::Donations => "income_tax.benefit.donations",
        BenefitKind::AidDonations => "income_tax.benefit.aid_donations",
        BenefitKind::UnionDues => "income_tax.benefit.union_dues",
        BenefitKind::Per => "income_tax.benefit.per",
        BenefitKind::AdultChildSupport => "income_tax.benefit.adult_child_support",
        BenefitKind::OtherDeductions => "income_tax.benefit.other_deductions",
        BenefitKind::OtherReduction => "income_tax.benefit.other_reduction",
        BenefitKind::OtherCredit => "income_tax.benefit.other_credit",
    };
    let benefit = page.t(key);
    match line.filer.and_then(|rank| names.get(rank)) {
        Some(name) => {
            let values = [("benefit", benefit), ("name", name.clone())];
            say(page, "income_tax.benefit.of_partner", values)
        }
        None => benefit,
    }
}

/// The steps in order. Those that change nothing are left out.
pub fn tax_steps(page: &Page, simulation: &Simulation, names: &[String]) -> Vec<Step> {
    let result = simulation.result();
    let filers = simulation.household.filers.iter();
    let mut steps: Vec<Step> = names
        .iter()
        .zip(&result.filers)
        .zip(filers)
        .map(|((name, income), filer)| filer_step(page, simulation, name, income, filer))
        .collect();
    steps.extend(rental_step(page, simulation));
    steps.push(taxable_income_step(page, simulation));
    steps.extend(share_steps(page, simulation));
    steps.extend(relief_step(page, simulation));
    steps.extend(break_steps(page, simulation));
    steps.extend(waived_step(page, simulation));
    if simulation.rental.income.is_some() {
        steps.push(Step {
            title: page.t("income_tax.step.social"),
            sentences: vec![page.t("income_tax.step.social_text")],
            result: page.money(result.social_contributions),
        });
    }
    steps.push(balance_step(page, simulation));
    steps
}

fn filer_step(
    page: &Page,
    simulation: &Simulation,
    name: &str,
    income: &FilerIncome,
    filer: &Filer,
) -> Step {
    let parameters = &simulation.parameters;
    let amount = |key: &str, amount: Decimal| page.with(key, "amount", page.money(amount));
    let mut sentences = vec![amount("income_tax.step.salary", income.salary)];
    if is_nonzero(&income.taxable_overtime) {
        let limit = page.whole_money(parameters.overtime_exemption_cap);
        let values = [
            ("amount", page.money(income.taxable_overtime)),
            ("limit", limit),
        ];
        sentences.push(say(page, "income_tax.step.taxable_overtime", values));
    } else if is_nonzero(&filer.overtime) {
        sentences.push(amount("income_tax.step.exempt_overtime", filer.overtime));
    }
    if income.has_actual_expenses {
        sentences.push(amount(
            "income_tax.step.actual_expenses",
            income.work_expenses,
        ));
    } else if is_nonzero(&income.salary) {
        let share = parameters.work_expenses_rate * income.salary;
        let key = if income.work_expenses > share {
            "income_tax.step.flat_expenses_min"
        } else if income.work_expenses < share {
            "income_tax.step.flat_expenses_max"
        } else {
            "income_tax.step.flat_expenses"
        };
        let rate = page.rate(parameters.work_expenses_rate);
        let values = [("rate", rate), ("amount", page.money(income.work_expenses))];
        sentences.push(say(page, key, values));
    }
    if is_nonzero(&income.other_income) {
        sentences.push(amount("income_tax.step.other_income", income.other_income));
    }
    let name = page.lang.of_name(name);
    Step {
        title: page.with("income_tax.step.income_of", "of_name", name),
        sentences,
        result: page.money(income.net),
    }
}

fn rental_step(page: &Page, simulation: &Simulation) -> Option<Step> {
    let rental = &simulation.rental;
    let (income, parameters) = (rental.income.as_ref()?, rental.parameters.as_ref()?);
    let mut sentences = Vec::new();
    let values = rental
        .import
        .as_ref()
        .and_then(|import| import.values.as_ref());
    if let Some(values) = values {
        sentences.push(page.with("income_tax.step.rental_scenario", "name", &values.name));
    }
    let allowance = match income.regime {
        Regime::MicroFoncier => Some(parameters.micro_foncier_allowance),
        Regime::MicroBic => Some(parameters.micro_bic_allowance),
        Regime::FoncierReel | Regime::LmnpReel => None,
    };
    sentences.push(if let Some(allowance) = allowance {
        let values = [
            ("amount", page.money(income.revenue)),
            ("rate", page.rate(allowance)),
        ];
        say(page, "income_tax.step.allowance", values)
    } else if is_nonzero(&income.deficit_on_income) {
        let limit = page.whole_money(parameters.rental_deficit_income_cap);
        page.with("income_tax.step.deficit", "limit", limit)
    } else {
        page.t("income_tax.step.real_result")
    });
    Some(Step {
        title: page.t("income_tax.step.rental"),
        sentences,
        result: page.money(income.taxable()),
    })
}

fn taxable_income_step(page: &Page, simulation: &Simulation) -> Step {
    let (result, household) = (simulation.result(), &simulation.tax.household);
    let parameters = &simulation.parameters;
    let amount = |key: &str, amount: Decimal| page.with(key, "amount", page.money(amount));
    let incomes = result.total_income - result.rental_income - result.capital_income;
    let first = if household.filers.second.is_some() {
        "income_tax.step.both_incomes"
    } else {
        "income_tax.step.one_income"
    };
    let mut sentences = vec![amount(first, incomes)];
    if simulation.rental.income.is_some() {
        sentences.push(if result.rental_income < Decimal::ZERO {
            amount("income_tax.step.minus_deficit", -result.rental_income)
        } else {
            amount("income_tax.step.plus_rental", result.rental_income)
        });
    }
    if is_nonzero(&result.capital_income) {
        let dividends = household.dividends();
        let key = if dividends.is_zero() {
            "income_tax.step.plus_interest"
        } else if dividends == household.capital() {
            "income_tax.step.plus_dividends"
        } else {
            "income_tax.step.plus_capital"
        };
        let values = [
            ("amount", page.money(result.capital_income)),
            ("rate", page.rate(parameters.dividend_allowance)),
        ];
        sentences.push(say(page, key, values));
        let values = [
            ("amount", page.money(result.capital_csg)),
            ("rate", page.rate(parameters.capital_deductible_csg)),
            ("capital", page.money(household.capital())),
        ];
        sentences.push(say(page, "income_tax.step.capital_csg", values));
    }
    let deductions = [
        ("income_tax.step.minus_csg", household.deductible_csg),
        ("income_tax.step.minus_per", household.per),
        ("income_tax.step.minus_support", household.support_paid),
        ("income_tax.step.minus_other", household.other_deductions),
    ];
    let used = deductions
        .into_iter()
        .filter(|(_, value)| is_nonzero(value));
    sentences.extend(used.map(|(key, value)| amount(key, value)));
    sentences.push(page.t("income_tax.step.to_the_euro"));
    Step {
        title: page.t("income_tax.step.taxable_income"),
        sentences,
        result: page.whole_money(result.taxable_income),
    }
}

/// Shares, tax of the brackets, effect of the children.
fn share_steps(page: &Page, simulation: &Simulation) -> Vec<Step> {
    let result = simulation.result();
    let (quotient, children) = (&result.quotient, simulation.household.children);
    let shares = if result.filers.len() == 1 {
        "income_tax.step.single_share"
    } else {
        "income_tax.step.couple_shares"
    };
    let mut sentences = vec![page.with(shares, "shares", page.quantity(quotient.adult_shares))];
    if children > 0 {
        let more = page.quantity(quotient.shares - quotient.adult_shares);
        sentences.push(page.lang.count_with(
            "income_tax.step.child_shares",
            children as usize,
            &[("shares", &more)],
        ));
    }
    let per_share = result.taxable_income.checked_div(quotient.shares);
    let per_share = page.money(per_share.unwrap_or_default());
    let mut steps = vec![
        Step {
            title: page.t("income_tax.step.shares"),
            sentences,
            result: page.quantity(quotient.shares),
        },
        Step {
            title: page.t("income_tax.step.bracket_tax"),
            sentences: vec![
                page.with("income_tax.step.per_share", "amount", per_share),
                page.t("income_tax.step.apply_brackets"),
            ],
            result: page.money(quotient.tax_with_children),
        },
    ];
    if children > 0 {
        let without = page.money(quotient.tax_without_children);
        let gain = ("amount", page.money(quotient.gain));
        let limit = simulation.parameters.family_quotient_half_share_cap;
        steps.push(Step {
            title: page.t("income_tax.step.children"),
            sentences: vec![
                page.with("income_tax.step.without_children", "amount", without),
                if quotient.is_capped {
                    let values = [("limit", page.whole_money(limit)), gain];
                    say(page, "income_tax.step.capped_gain", values)
                } else {
                    say(page, "income_tax.step.gain", [gain])
                },
            ],
            result: page.money(quotient.gross_tax),
        });
    }
    steps
}

fn relief_step(page: &Page, simulation: &Simulation) -> Option<Step> {
    let (result, parameters) = (simulation.result(), &simulation.parameters);
    if result.low_tax_relief.is_zero() {
        return None;
    }
    let flat = if result.filers.len() == 1 {
        parameters.low_tax_relief_single
    } else {
        parameters.low_tax_relief_couple
    };
    let values = [
        ("flat", page.whole_money(flat)),
        ("rate", page.rate(parameters.low_tax_relief_rate)),
    ];
    Some(Step {
        title: page.t("income_tax.step.relief"),
        sentences: vec![
            page.with(
                "income_tax.step.relief_amount",
                "amount",
                page.money(result.low_tax_relief),
            ),
            say(page, "income_tax.step.relief_formula", values),
        ],
        result: page.money(result.tax_after_relief),
    })
}

/// Reductions, flat tax, credits.
fn break_steps(page: &Page, simulation: &Simulation) -> Vec<Step> {
    let (result, household) = (simulation.result(), &simulation.tax.household);
    let parameters = &simulation.parameters;
    let amount = |key: &str, amount: Decimal| page.with(key, "amount", page.money(amount));
    let mut steps = Vec::new();
    // The last step that the overall limit touches.
    let mut capped = None;
    if is_nonzero(&household.reductions) {
        let mut sentences = vec![amount(
            "income_tax.step.minus_reductions",
            household.reductions,
        )];
        if is_nonzero(&result.lost_reductions) {
            let lost = result.lost_reductions;
            sentences.push(amount("income_tax.step.lost_reductions", lost));
        }
        capped = Some(steps.len());
        steps.push(Step {
            title: page.t("income_tax.step.reductions"),
            sentences,
            result: page.money(result.tax_after_reductions),
        });
    }
    if is_nonzero(&result.flat_tax) {
        let values = [
            ("rate", page.rate(parameters.flat_tax_rate)),
            ("capital", page.money(household.capital())),
            ("amount", page.money(result.flat_tax)),
        ];
        steps.push(Step {
            title: page.t("income_tax.step.flat_tax"),
            sentences: vec![
                say(page, "income_tax.step.flat_tax_amount", values),
                page.t("income_tax.step.flat_tax_after"),
            ],
            result: page.money(result.tax_before_credits()),
        });
    }
    if is_nonzero(&household.credits) {
        let mut sentences = vec![amount("income_tax.step.minus_credits", household.credits)];
        if result.tax_after_credits < Decimal::ZERO {
            sentences.push(page.t("income_tax.step.credits_refund"));
        }
        capped = Some(steps.len());
        steps.push(Step {
            title: page.t("income_tax.step.credits"),
            sentences,
            result: page.money(result.tax_after_credits),
        });
    }
    let lost = simulation.tax.tax_breaks_lost;
    if let Some(step) = capped.and_then(|rank| steps.get_mut(rank))
        && is_nonzero(&lost)
    {
        let limit = page.whole_money(parameters.tax_breaks_overall_cap);
        let values = [("limit", limit), ("amount", page.money(lost))];
        step.sentences
            .push(say(page, "income_tax.step.overall_cap", values));
    }
    steps
}

fn waived_step(page: &Page, simulation: &Simulation) -> Option<Step> {
    let (result, parameters) = (simulation.result(), &simulation.parameters);
    if !result.is_waived {
        return None;
    }
    let before = parameters.collection_threshold_before_credits;
    let (key, limit) = if result.tax_before_credits() < before {
        ("income_tax.step.waived_before", before)
    } else {
        let after = parameters.collection_threshold_after_credits;
        ("income_tax.step.waived_after", after)
    };
    let values = [
        ("amount", page.money(result.tax_after_credits)),
        ("limit", page.whole_money(limit)),
    ];
    Some(Step {
        title: page.t("income_tax.step.waived"),
        sentences: vec![say(page, key, values)],
        result: page.whole_money(Decimal::ZERO),
    })
}

fn balance_step(page: &Page, simulation: &Simulation) -> Step {
    let (result, household) = (simulation.result(), &simulation.tax.household);
    let amount = |key: &str, amount: Decimal| page.with(key, "amount", page.money(amount));
    let tax = page.whole_money(result.rounded_net_tax());
    let mut sentences = vec![page.with("income_tax.step.rounded_tax", "amount", tax)];
    let social = result.social_contributions;
    if is_nonzero(&social) {
        sentences.push(amount("income_tax.step.plus_social", social));
    }
    let withheld = household.withheld_tax;
    sentences.push(amount("income_tax.step.minus_withheld", withheld));
    let bank = household.capital_tax_withheld();
    if is_nonzero(&bank) {
        sentences.push(amount("income_tax.step.minus_bank", bank));
    }
    let advances = household.credit_advances;
    if is_nonzero(&advances) {
        sentences.push(amount("income_tax.step.plus_advances", advances));
    }
    sentences.push(page.t("income_tax.step.sign"));
    Step {
        title: page.t("income_tax.step.balance"),
        sentences,
        result: page.whole_money(result.rounded_balance()),
    }
}

/// Under the table of the brackets.
pub fn bracket_sentences(
    page: &Page,
    simulation: &Simulation,
    table: &BracketTable,
) -> Vec<String> {
    let result = simulation.result();
    let mut sentences = Vec::new();
    match table.next().zip(table.room_left()) {
        Some((next, room)) => {
            // With deductions above the income, a higher salary first makes up for them.
            let salary = (result.total_income >= result.deductions)
                .then(|| increase_as_salary(room, &result.filers, &simulation.parameters))
                .flatten();
            let (amount, rate) = (
                ("amount", page.whole_money(room)),
                ("rate", page.rate(next.rate)),
            );
            sentences.push(match salary {
                Some(salary) => {
                    let values = [amount, rate, ("salary", page.whole_money(salary))];
                    say(page, "income_tax.bracket.room_as_salary", values)
                }
                None => say(page, "income_tax.bracket.room", [amount, rate]),
            });
        }
        None => sentences.push(page.t("income_tax.bracket.highest")),
    }
    sentences.push(page.t("income_tax.bracket.only_above"));
    if is_nonzero(&result.low_tax_relief) {
        sentences.push(page.t("income_tax.bracket.relief"));
    }
    if let Some((moved, without)) = table.moved.as_ref().zip(table.start_without_cap) {
        let values = [
            ("rate", page.rate(moved.rate)),
            ("start", page.whole_money(moved.start)),
            ("without", page.whole_money(without)),
        ];
        sentences.push(say(page, "income_tax.bracket.moved", values));
    }
    if table.rows.iter().any(|row| row.is_skipped()) {
        sentences.push(page.t("income_tax.bracket.skipped"));
    }
    if is_nonzero(&result.flat_tax) {
        sentences.push(page.t("income_tax.bracket.flat"));
    } else if is_nonzero(&result.capital_income) {
        sentences.push(page.t("income_tax.bracket.with_capital"));
    }
    sentences
}

/// What the household paid without any benefit.
pub fn losses(page: &Page, simulation: &Simulation, names: &[String]) -> Vec<String> {
    let (tax, parameters) = (&simulation.tax, &simulation.parameters);
    let result = simulation.result();
    let mut sentences = Vec::new();
    for line in &tax.lines {
        let benefit = ("benefit", benefit_name(page, line, names));
        let cap = line.filer.and_then(|rank| tax.per_caps.get(rank));
        let filer = line.filer.and_then(|rank| result.filers.get(rank));
        let lost = ("amount", page.money(line.lost));
        if is_nonzero(&line.lost) {
            sentences.push(match cap.filter(|_| line.kind == BenefitKind::Per) {
                Some(cap) => {
                    let key = if cap.is_estimated {
                        "income_tax.lost.per_estimated"
                    } else {
                        "income_tax.lost.per"
                    };
                    say(
                        page,
                        key,
                        [benefit, lost, ("limit", page.money(cap.amount))],
                    )
                }
                None => say(page, "income_tax.lost.above_limit", [benefit, lost]),
            });
        } else if line.kind == BenefitKind::UnionDues
            && filer.is_some_and(|filer| filer.has_actual_expenses)
        {
            sentences.push(say(page, "income_tax.lost.union_dues", [benefit]));
        }
    }
    if is_nonzero(&tax.carried_donations) {
        let values = [
            ("amount", page.money(tax.carried_donations)),
            ("rate", page.rate(parameters.donations_income_limit)),
        ];
        sentences.push(say(page, "income_tax.lost.donations", values));
    }
    if is_nonzero(&tax.tax_breaks_lost) {
        let limit = page.whole_money(parameters.tax_breaks_overall_cap);
        let values = [
            ("limit", limit),
            ("amount", page.money(tax.tax_breaks_lost)),
        ];
        sentences.push(say(page, "income_tax.lost.overall_cap", values));
    }
    if is_nonzero(&result.lost_reductions) {
        let lost = page.money(result.lost_reductions);
        sentences.push(page.with("income_tax.lost.reductions", "amount", lost));
    }
    sentences
}

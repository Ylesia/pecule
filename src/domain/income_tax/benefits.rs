//! Reductions, credits and deductions, with their limits and what each one really saves.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    household::{FilerIncome, Household, filer_income},
    parameters::IncomeTaxParameters,
    tax::{IncomeTax, compute_tax},
};

/// Care outside the home of one child under six.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Childcare {
    pub expenses: Decimal,
    pub subsidies: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FilerBenefits {
    pub union_dues: Decimal,
    pub per: Decimal,
    /// From the tax notice; None: estimated. 0 is a real limit.
    pub per_cap: Option<Decimal>,
}

/// What is typed, before any limit.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Benefits {
    pub home_help_expenses: Decimal,
    pub home_help_subsidies: Decimal,
    pub home_help_first_year: bool,
    pub people_over_65: u32,
    pub childcare: Vec<Childcare>,
    /// Of general interest.
    pub donations: Decimal,
    /// To help people in need: higher rate.
    pub aid_donations: Decimal,
    /// Same order as the filers of the household.
    pub filers: Vec<FilerBenefits>,
    pub per_shared_cap: bool,
    pub adult_child_support: Decimal,
    pub other_deductions: Decimal,
    pub other_reduction: Decimal,
    /// Counted in the overall limit.
    pub other_reduction_is_capped: bool,
    pub other_credit: Decimal,
    pub other_credit_is_capped: bool,
}

/// Result of a rule.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Granted {
    /// Base that counts.
    pub kept: Decimal,
    pub benefit: Decimal,
    /// Base above the limit.
    pub lost: Decimal,
}

impl Granted {
    fn whole(amount: Decimal) -> Self {
        Self {
            kept: amount,
            benefit: amount,
            lost: Decimal::ZERO,
        }
    }
}

pub fn home_help_cap(
    children: u32,
    people_over_65: u32,
    is_first_year: bool,
    parameters: &IncomeTaxParameters,
) -> Decimal {
    let (base, highest) = if is_first_year {
        (
            parameters.home_help_cap_first_year,
            parameters.home_help_cap_max_first_year,
        )
    } else {
        (parameters.home_help_cap, parameters.home_help_cap_max)
    };
    let people = Decimal::from(children) + Decimal::from(people_over_65);
    (base + parameters.home_help_increase_per_person * people).min(highest)
}

pub fn home_help_credit(
    expenses: Decimal,
    subsidies: Decimal,
    cap: Decimal,
    parameters: &IncomeTaxParameters,
) -> Granted {
    let left = (expenses - subsidies).max(Decimal::ZERO);
    let kept = left.min(cap);
    Granted {
        kept,
        benefit: parameters.home_help_rate * kept,
        lost: left - kept,
    }
}

/// The limit is for each child: what one does not use does not serve another.
pub fn childcare_credit(children: &[Childcare], parameters: &IncomeTaxParameters) -> Granted {
    let left: Vec<_> = children
        .iter()
        .map(|child| (child.expenses - child.subsidies).max(Decimal::ZERO))
        .collect();
    let kept: Decimal = left
        .iter()
        .map(|amount| (*amount).min(parameters.childcare_cap))
        .sum();
    Granted {
        kept,
        benefit: parameters.childcare_rate * kept,
        lost: left.iter().sum::<Decimal>() - kept,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Donations {
    pub general: Granted,
    /// With the part above its own limit, at the lower rate.
    pub aid: Granted,
    /// Above the limit on income: usable in the next five years.
    pub carried: Decimal,
}

/// Aid donations have the higher rate up to a limit; the rest joins the others. The limit on
/// income is for the lower rate only: general donations first, then the rest of the aid ones.
pub fn donation_reduction(
    donations: Decimal,
    aid_donations: Decimal,
    taxable_income: Decimal,
    parameters: &IncomeTaxParameters,
) -> Donations {
    let limit = parameters.donations_income_limit * taxable_income;
    let aid = aid_donations.min(parameters.aid_donations_cap);
    let surplus = aid_donations - aid;
    let general = donations.min(limit);
    let kept_surplus = surplus.min(limit - general);
    Donations {
        general: Granted {
            kept: general,
            benefit: parameters.donations_rate * general,
            lost: Decimal::ZERO,
        },
        aid: Granted {
            kept: aid + kept_surplus,
            benefit: parameters.aid_donations_rate * aid + parameters.donations_rate * kept_surplus,
            lost: Decimal::ZERO,
        },
        carried: donations - general + surplus - kept_surplus,
    }
}

/// Nothing with actual work expenses: the dues are already in them.
pub fn union_dues_credit(
    dues: Decimal,
    income: &FilerIncome,
    parameters: &IncomeTaxParameters,
) -> Granted {
    if income.has_actual_expenses {
        return Granted::default();
    }
    let kept = dues.min(parameters.union_dues_salary_limit * income.salary);
    Granted {
        kept,
        benefit: parameters.union_dues_rate * kept,
        lost: dues - kept,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PerCap {
    pub amount: Decimal,
    pub is_estimated: bool,
}

/// From the tax notice, or a share of the salary after expenses, between two limits.
pub fn per_cap(
    income: &FilerIncome,
    from_notice: Option<Decimal>,
    parameters: &IncomeTaxParameters,
) -> PerCap {
    if let Some(amount) = from_notice {
        return PerCap {
            amount,
            is_estimated: false,
        };
    }
    let salary = (income.salary - income.work_expenses).max(Decimal::ZERO);
    PerCap {
        amount: (parameters.per_salary_rate * salary)
            .max(parameters.per_deduction_floor)
            .min(parameters.per_deduction_cap),
        is_estimated: true,
    }
}

/// Deductible part of each contribution, given with its limit. Shared, what one does not use
/// of the limit serves the other.
pub fn deductible_per(contributions: &[(Decimal, Decimal)], is_shared: bool) -> Vec<Decimal> {
    let mut deducted: Vec<_> = contributions
        .iter()
        .map(|(paid, cap)| *paid.min(cap))
        .collect();
    if is_shared {
        let caps: Decimal = contributions.iter().map(|(_, cap)| *cap).sum();
        let mut available = caps - deducted.iter().sum::<Decimal>();
        for (deducted, (paid, _)) in deducted.iter_mut().zip(contributions) {
            let more = (paid - *deducted).min(available);
            *deducted += more;
            available -= more;
        }
    }
    deducted
}

/// For one adult child who files alone.
pub fn deductible_support(support: Decimal, parameters: &IncomeTaxParameters) -> Decimal {
    support.min(parameters.adult_child_support_max)
}

/// After the overall limit: the excess comes off the reductions, then the credits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CappedBreaks {
    pub reductions: Decimal,
    pub credits: Decimal,
    pub lost: Decimal,
}

pub fn cap_tax_breaks(
    reductions: Decimal,
    credits: Decimal,
    parameters: &IncomeTaxParameters,
) -> CappedBreaks {
    let lost = (reductions + credits - parameters.tax_breaks_overall_cap).max(Decimal::ZERO);
    let from_reductions = reductions.min(lost);
    CappedBreaks {
        reductions: reductions - from_reductions,
        credits: credits - (lost - from_reductions),
        lost,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenefitKind {
    HomeHelp,
    Childcare,
    Donations,
    AidDonations,
    UnionDues,
    Per,
    AdultChildSupport,
    OtherDeductions,
    OtherReduction,
    OtherCredit,
}

/// A benefit that is used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BenefitLine {
    pub kind: BenefitKind,
    /// Place of the filer, for the PER and the union dues.
    pub filer: Option<usize>,
    pub typed: Decimal,
    pub kept: Decimal,
    /// None for a deduction: only the saving means something.
    pub benefit: Option<Decimal>,
    /// Above the limit of this benefit.
    pub lost: Decimal,
    /// Tax without it minus tax with it.
    pub saving: Decimal,
}

impl BenefitLine {
    fn granted(kind: BenefitKind, filer: Option<usize>, typed: Decimal, found: &Granted) -> Self {
        Self {
            kind,
            filer,
            typed,
            kept: found.kept,
            benefit: Some(found.benefit),
            lost: found.lost,
            saving: Decimal::ZERO,
        }
    }

    fn deduction(kind: BenefitKind, filer: Option<usize>, typed: Decimal, kept: Decimal) -> Self {
        Self {
            kind,
            filer,
            typed,
            kept,
            benefit: None,
            lost: typed - kept,
            saving: Decimal::ZERO,
        }
    }
}

/// The tax with each way to tax dividends and interest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CapitalChoice {
    pub flat: IncomeTax,
    pub brackets: IncomeTax,
}

impl CapitalChoice {
    /// Compares the amounts shown. The flat tax wins a tie: it applies by default.
    pub fn are_brackets_better(&self) -> bool {
        self.brackets.rounded_net_tax() < self.flat.rounded_net_tax()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaxWithBenefits {
    /// With the deductions, reductions and credits that count.
    pub household: Household,
    pub result: IncomeTax,
    pub lines: Vec<BenefitLine>,
    pub per_caps: Vec<PerCap>,
    pub carried_donations: Decimal,
    /// Above the overall limit.
    pub tax_breaks_lost: Decimal,
    /// None without dividends nor interest.
    pub capital: Option<CapitalChoice>,
}

/// With the best way to tax dividends and interest. All is computed twice: the choice changes
/// the taxable income, so the relief and the limit on donations too.
fn apply_benefits(
    household: &Household,
    benefits: &Benefits,
    parameters: &IncomeTaxParameters,
) -> TaxWithBenefits {
    if household.capital().is_zero() {
        return apply_option(household.clone(), benefits, parameters);
    }
    let with_option = |is_capital_under_brackets| {
        let household = Household {
            is_capital_under_brackets,
            ..household.clone()
        };
        apply_option(household, benefits, parameters)
    };
    let (flat, brackets) = (with_option(false), with_option(true));
    let choice = CapitalChoice {
        flat: flat.result.clone(),
        brackets: brackets.result.clone(),
    };
    let best = if choice.are_brackets_better() {
        brackets
    } else {
        flat
    };
    TaxWithBenefits {
        capital: Some(choice),
        ..best
    }
}

/// With the option of the household. The savings of the lines stay at 0.
fn apply_option(
    mut household: Household,
    benefits: &Benefits,
    parameters: &IncomeTaxParameters,
) -> TaxWithBenefits {
    use BenefitKind as Kind;

    let filers: Vec<_> = household
        .filers
        .iter()
        .map(|filer| filer_income(filer, parameters))
        .zip(
            benefits
                .filers
                .iter()
                .cloned()
                .chain(std::iter::repeat_with(FilerBenefits::default)),
        )
        .collect();

    // Deductions set the taxable income, on which the limit on donations depends.
    let per_caps: Vec<_> = filers
        .iter()
        .map(|(income, typed)| per_cap(income, typed.per_cap, parameters))
        .collect();
    let contributions: Vec<_> = filers
        .iter()
        .zip(&per_caps)
        .map(|((_, typed), cap)| (typed.per, cap.amount))
        .collect();
    let per = deductible_per(&contributions, benefits.per_shared_cap);
    let support = deductible_support(benefits.adult_child_support, parameters);
    household.per += per.iter().sum::<Decimal>();
    household.support_paid += support;
    household.other_deductions += benefits.other_deductions;
    let taxable_income = compute_tax(&household, parameters).taxable_income;

    let cap = home_help_cap(
        household.children,
        benefits.people_over_65,
        benefits.home_help_first_year,
        parameters,
    );
    let home_help = home_help_credit(
        benefits.home_help_expenses,
        benefits.home_help_subsidies,
        cap,
        parameters,
    );
    let childcare = childcare_credit(&benefits.childcare, parameters);
    let donations = donation_reduction(
        benefits.donations,
        benefits.aid_donations,
        taxable_income,
        parameters,
    );
    let union_dues: Vec<_> = filers
        .iter()
        .map(|(income, typed)| union_dues_credit(typed.union_dues, income, parameters))
        .collect();

    // Overall limit, only on the benefits that are subject to it.
    let split = |amount: Decimal, is_capped: bool| {
        if is_capped {
            (amount, Decimal::ZERO)
        } else {
            (Decimal::ZERO, amount)
        }
    };
    let (capped_reduction, free_reduction) =
        split(benefits.other_reduction, benefits.other_reduction_is_capped);
    let (capped_credit, free_credit) =
        split(benefits.other_credit, benefits.other_credit_is_capped);
    let capped = cap_tax_breaks(
        capped_reduction,
        home_help.benefit + childcare.benefit + capped_credit,
        parameters,
    );
    household.reductions +=
        capped.reductions + donations.general.benefit + donations.aid.benefit + free_reduction;
    household.credits += capped.credits
        + union_dues
            .iter()
            .map(|granted| granted.benefit)
            .sum::<Decimal>()
        + free_credit;

    let childcare_expenses = benefits.childcare.iter().map(|child| child.expenses).sum();
    let mut lines = vec![
        BenefitLine::granted(
            Kind::HomeHelp,
            None,
            benefits.home_help_expenses,
            &home_help,
        ),
        BenefitLine::granted(Kind::Childcare, None, childcare_expenses, &childcare),
        BenefitLine::granted(
            Kind::Donations,
            None,
            benefits.donations,
            &donations.general,
        ),
        BenefitLine::granted(
            Kind::AidDonations,
            None,
            benefits.aid_donations,
            &donations.aid,
        ),
    ];
    let typed = filers.iter().map(|(_, typed)| typed).enumerate();
    lines.extend(
        typed
            .clone()
            .zip(&union_dues)
            .map(|((index, typed), granted)| {
                BenefitLine::granted(Kind::UnionDues, Some(index), typed.union_dues, granted)
            }),
    );
    lines.extend(typed.zip(&per).map(|((index, typed), deducted)| {
        BenefitLine::deduction(Kind::Per, Some(index), typed.per, *deducted)
    }));
    lines.extend([
        BenefitLine::deduction(
            Kind::AdultChildSupport,
            None,
            benefits.adult_child_support,
            support,
        ),
        BenefitLine::deduction(
            Kind::OtherDeductions,
            None,
            benefits.other_deductions,
            benefits.other_deductions,
        ),
        BenefitLine::granted(
            Kind::OtherReduction,
            None,
            benefits.other_reduction,
            &Granted::whole(benefits.other_reduction),
        ),
        BenefitLine::granted(
            Kind::OtherCredit,
            None,
            benefits.other_credit,
            &Granted::whole(benefits.other_credit),
        ),
    ]);
    lines.retain(|line| !line.typed.is_zero());
    TaxWithBenefits {
        result: compute_tax(&household, parameters),
        household,
        lines,
        per_caps,
        carried_donations: donations.carried,
        tax_breaks_lost: capped.lost,
        capital: None,
    }
}

/// The same benefits, one of them never used.
pub fn without(benefits: &Benefits, kind: BenefitKind, filer: Option<usize>) -> Benefits {
    let mut benefits = benefits.clone();
    let of_filer = filer.and_then(|index| benefits.filers.get_mut(index));
    match kind {
        BenefitKind::HomeHelp => benefits.home_help_expenses = Decimal::ZERO,
        BenefitKind::Childcare => benefits.childcare.clear(),
        BenefitKind::Donations => benefits.donations = Decimal::ZERO,
        BenefitKind::AidDonations => benefits.aid_donations = Decimal::ZERO,
        BenefitKind::UnionDues => {
            if let Some(filer) = of_filer {
                filer.union_dues = Decimal::ZERO;
            }
        }
        BenefitKind::Per => {
            if let Some(filer) = of_filer {
                filer.per = Decimal::ZERO;
            }
        }
        BenefitKind::AdultChildSupport => benefits.adult_child_support = Decimal::ZERO,
        BenefitKind::OtherDeductions => benefits.other_deductions = Decimal::ZERO,
        BenefitKind::OtherReduction => benefits.other_reduction = Decimal::ZERO,
        BenefitKind::OtherCredit => benefits.other_credit = Decimal::ZERO,
    }
    benefits
}

/// The tax with the benefits, and what each one **really** saves: all is computed again without
/// it, because reliefs and limits make "amount times rate" wrong. So the savings do not add up
/// exactly.
pub fn compute_with_benefits(
    household: &Household,
    benefits: &Benefits,
    parameters: &IncomeTaxParameters,
) -> TaxWithBenefits {
    let mut found = apply_benefits(household, benefits, parameters);
    let net_tax = found.result.net_tax;
    for line in &mut found.lines {
        let others = without(benefits, line.kind, line.filer);
        line.saving = apply_benefits(household, &others, parameters)
            .result
            .net_tax
            - net_tax;
    }
    found
}

/// What the benefits give, without the saving of each one.
pub fn tax_with_benefits(
    household: &Household,
    benefits: &Benefits,
    parameters: &IncomeTaxParameters,
) -> IncomeTax {
    apply_benefits(household, benefits, parameters).result
}

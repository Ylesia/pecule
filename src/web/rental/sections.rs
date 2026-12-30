//! Folded sections of the results: projection, repayment, existing loans, sale.

use jiff::civil::Date;
use rust_decimal::{Decimal, dec};

use super::results::{is_shown, money_or_dash, yield_rate};
use crate::{
    domain::{
        money::to_cents,
        rental::{
            Regime, as_percentage,
            existing_loans::{CalendarYear, ComputedLoan, DatedPayment},
            projection::{Financing, RegimeYear},
            purchase::{LoanYear, PurchasePayment},
            sale::{AdjustedPrice, Basis, Sale, SaleInRegime},
        },
    },
    simulators::rental::Simulation,
    web::{
        page::Page,
        simulator::view::{FigureTable, RowRule, figure_rows},
    },
};

/// All the years of a regime.
pub struct ProjectionTab {
    pub code: &'static str,
    pub name: String,
    /// Only LMNP reel has a limit on its depreciation.
    pub is_depreciated: bool,
    /// Their columns are shown only when something is in them.
    pub has_depreciation_above_cap: bool,
    pub has_lost_depreciation: bool,
    pub years: Vec<YearLine>,
}

pub struct YearLine {
    pub year: i32,
    pub is_best: bool,
    pub is_sale: bool,
    pub is_banned: bool,
    /// The tax is lowered by this much on the other income.
    pub saving: String,
    pub figures: RegimeYear,
    pub property_value: Decimal,
}

impl ProjectionTab {
    pub fn all(page: &Page, simulation: &Simulation) -> Vec<Self> {
        Regime::ALL
            .into_iter()
            .map(|regime| Self::new(page, simulation, regime))
            .collect()
    }

    fn new(page: &Page, simulation: &Simulation, regime: Regime) -> Self {
        let projection = &simulation.projection;
        let sale_year = projection.sale.as_ref().map(|sale| sale.year);
        let banned = simulation.energy.as_ref();
        let banned = banned.map_or(&[][..], |notice| &notice.banned_years);
        let years: Vec<_> = projection
            .years
            .iter()
            .filter_map(|year| {
                let figures = year.regimes.get(&regime)?.clone();
                let saving = figures.tax_saving();
                Some(YearLine {
                    year: year.calendar_year,
                    is_best: year.best == Some(regime),
                    is_sale: sale_year == Some(year.calendar_year),
                    is_banned: banned.contains(&year.calendar_year),
                    saving: if saving.is_zero() {
                        String::new()
                    } else {
                        page.with("rental.projection.saving", "amount", page.money(-saving))
                    },
                    property_value: year.property_value,
                    figures,
                })
            })
            .collect();
        let is_depreciated = regime == Regime::LmnpReel;
        let has = |amount: fn(&RegimeYear) -> Decimal| {
            is_depreciated && years.iter().any(|line| is_shown(amount(&line.figures)))
        };
        Self {
            code: regime.code(),
            name: page.regime(regime),
            is_depreciated,
            has_depreciation_above_cap: has(|year| year.tax.depreciation_above_cap()),
            has_lost_depreciation: has(|year| year.tax.depreciation_lost),
            years,
        }
    }
}

/// Schedule of the loan of a purchase, for one way of letting.
pub struct RepaymentTab {
    pub code: &'static str,
    pub name: String,
    pub years: Vec<RepaymentYear>,
}

pub struct RepaymentYear {
    pub year: i32,
    pub sum: LoanYear,
    pub payments: Vec<PurchasePayment>,
}

impl RepaymentTab {
    pub fn new(page: &Page, financing: &Financing, first_year: i32) -> Self {
        let code = financing.letting.code();
        let years = financing.loan_years.iter().map(|sum| RepaymentYear {
            year: first_year + sum.year - 1,
            payments: {
                let payments = financing.payments.iter();
                payments.filter(|p| p.year == sum.year).cloned().collect()
            },
            sum: sum.clone(),
        });
        Self {
            code,
            name: page.t(&format!("rental.short_letting.{code}")),
            years: years.collect(),
        }
    }
}

impl Page {
    /// Its own label, or "Loan 2".
    pub fn loan_name(&self, loan: &ComputedLoan) -> String {
        if loan.loan.label.is_empty() {
            self.with("rental.loans.name", "number", loan.number.to_string())
        } else {
            loan.loan.label.clone()
        }
    }
}

pub struct ExistingLoansView {
    pub summary: String,
    pub years: Vec<CalendarYear>,
    pub loans: Vec<ExistingLoanView>,
}

pub struct ExistingLoanView {
    pub number: usize,
    pub name: String,
    pub monthly_payment: Decimal,
    pub last_payment_on: Option<Date>,
    /// Those with a payment.
    pub years: Vec<(CalendarYear, Vec<DatedPayment>)>,
}

impl ExistingLoansView {
    pub fn new(page: &Page, simulation: &Simulation, current_year: i32) -> Self {
        use crate::domain::rental::existing_loans::calendar_year_sums;

        let shown = simulation.loan_years(current_year);
        let loans: Vec<_> = simulation
            .projection
            .loans
            .iter()
            .map(|loan| ExistingLoanView {
                number: loan.number,
                name: page.loan_name(loan),
                monthly_payment: loan.applied_monthly_payment,
                last_payment_on: loan.payments.last().map(|payment| payment.date),
                years: calendar_year_sums(&loan.payments, shown.clone())
                    .into_values()
                    .filter(|sum| sum.payment_count > 0)
                    .map(|sum| {
                        let payments = loan.payments.iter();
                        let payments = payments.filter(|payment| payment.year() == sum.year);
                        (sum.clone(), payments.cloned().collect())
                    })
                    .collect(),
            })
            .collect();
        Self {
            summary: if loans.is_empty() {
                page.t("rental.loans.none")
            } else {
                page.count("rental.loans.count", loans.len())
            },
            years: simulation.loans_summary(current_year),
            loans,
        }
    }
}

pub struct SaleView {
    pub title: String,
    pub summary: String,
    pub was_main_home: bool,
    /// Year whose rates on property gains are not known.
    pub missing_year: Option<i32>,
    pub is_price_typed: bool,
    pub price: Decimal,
    pub costs: Decimal,
    pub proceeds: Decimal,
    pub purchase_date: Date,
    pub purchase_price: Decimal,
    pub purchase_costs: Decimal,
    /// "actual", or "flat rate 7,5 %".
    pub purchase_costs_basis: String,
    pub allowances: String,
    pub regimes: Vec<SaleLine>,
    pub best: String,
    pub table: FigureTable,
}

pub struct SaleLine {
    pub name: String,
    pub is_best: bool,
    pub is_allowed: bool,
    pub tax: String,
    pub net_gain: String,
    pub irr: String,
}

type SaleRule = RowRule<SaleInRegime>;
const SALE_ROWS: [SaleRule; 13] = [
    SaleRule {
        label: "rental.sale.row.works",
        class: "",
        show: |page, sale| {
            let works = page.money(sale.purchase_price.works);
            format!("{works} ({})", works_basis(page, &sale.purchase_price))
        },
    },
    SaleRule {
        label: "rental.sale.row.depreciation_added_back",
        class: "",
        show: |page, sale| money_or_dash(page, to_cents(sale.purchase_price.added_back)),
    },
    SaleRule {
        label: "rental.sale.row.adjusted_price",
        class: "",
        show: |page, sale| page.money(sale.purchase_price.total()),
    },
    SaleRule {
        label: "rental.sale.row.gross_gain",
        class: "",
        show: |page, sale| page.signed_money(sale.gross_gain),
    },
    SaleRule {
        label: "rental.sale.row.income_tax",
        class: "detail-line",
        show: |page, sale| page.money(sale.tax.income_tax),
    },
    SaleRule {
        label: "rental.sale.row.social_contributions",
        class: "detail-line",
        show: |page, sale| page.money(sale.tax.social_contributions),
    },
    SaleRule {
        label: "rental.sale.row.surtax",
        class: "detail-line",
        show: |page, sale| money_or_dash(page, to_cents(sale.tax.surtax)),
    },
    SaleRule {
        label: "rental.sale.row.total_tax",
        class: "fw-semibold",
        show: |page, sale| page.money(sale.total_tax),
    },
    SaleRule {
        label: "rental.sale.row.cash_flows",
        class: "",
        show: |page, sale| page.signed_money(sale.total_cash_flow),
    },
    SaleRule {
        label: "rental.sale.row.remaining_capital",
        class: "",
        show: |page, sale| page.money(sale.remaining_capital),
    },
    SaleRule {
        label: "rental.sale.row.net_gain",
        class: "fw-semibold",
        show: |page, sale| page.signed_money(sale.net_gain),
    },
    SaleRule {
        label: "rental.sale.row.invested",
        class: "",
        show: |page, sale| page.money(sale.invested),
    },
    SaleRule {
        label: "rental.sale.row.net_enrichment",
        class: "",
        show: |page, sale| page.signed_money(sale.net_enrichment),
    },
];

/// "actual" or "flat rate 7,5 %". The rate is found from the amount: it comes from the tax
/// parameters.
fn basis(page: &Page, basis: Basis, amount: Decimal, price: Decimal) -> String {
    if basis == Basis::Actual {
        return page.t("rental.sale.actual");
    }
    if price.is_zero() {
        return page.t("rental.sale.flat");
    }
    let rate = to_cents(amount / price * dec!(100));
    let decimals = u32::from(!rate.fract().is_zero());
    page.with(
        "rental.sale.flat_rate",
        "rate",
        page.percent(rate, decimals),
    )
}

fn costs_basis(page: &Page, price: &AdjustedPrice) -> String {
    basis(page, price.costs_basis, price.costs, price.price)
}

fn works_basis(page: &Page, price: &AdjustedPrice) -> String {
    basis(page, price.works_basis, price.works, price.price)
}

impl SaleView {
    pub fn new(page: &Page, sale: &Sale) -> Self {
        let regimes: Vec<&SaleInRegime> = sale.regimes.values().collect();
        // Costs, price and allowances are the same in every regime.
        let common = regimes.first();
        let best = sale.best.and_then(|best| sale.regimes.get(&best));
        let years_held = usize::try_from(sale.years_held).unwrap_or_default();
        let summary = if sale.is_missing_parameters {
            page.t("rental.sale.missing_parameters")
        } else if let Some(best) = best {
            page.lang.text_with(
                "rental.sale.summary",
                &[
                    ("gain", &page.signed_money(best.net_gain)),
                    ("regime", &page.regime(best.regime)),
                ],
            )
        } else {
            page.t("rental.no_regime_applies")
        };
        let year = sale.year.to_string();
        Self {
            title: page
                .lang
                .count_with("rental.sale.title", years_held, &[("year", &year)]),
            summary,
            was_main_home: sale.was_main_home,
            missing_year: sale.is_missing_parameters.then_some(sale.parameters_year),
            is_price_typed: sale.is_price_typed,
            price: sale.price,
            costs: sale.costs,
            proceeds: sale.proceeds,
            purchase_date: sale.purchase_date,
            purchase_price: sale.purchase_price,
            purchase_costs: common.map_or(Decimal::ZERO, |sale| sale.purchase_price.costs),
            purchase_costs_basis: common
                .map(|sale| costs_basis(page, &sale.purchase_price))
                .unwrap_or_default(),
            allowances: common
                .map(|sale| {
                    let rate = |allowance| page.percent(as_percentage(allowance), 2);
                    page.lang.text_with(
                        "rental.sale.allowances",
                        &[
                            ("income_tax", &rate(sale.tax.income_tax_allowance)),
                            ("social", &rate(sale.tax.social_allowance)),
                        ],
                    )
                })
                .unwrap_or_default(),
            best: best
                .map(|best| page.regime(best.regime))
                .unwrap_or_default(),
            table: FigureTable {
                name: page.t("rental.sale.details_by_regime"),
                columns: regimes
                    .iter()
                    .map(|sale| page.regime(sale.regime))
                    .collect(),
                rows: figure_rows(page, &SALE_ROWS.each_ref(), &regimes),
                best: regimes
                    .iter()
                    .position(|shown| Some(shown.regime) == sale.best),
            },
            regimes: regimes
                .iter()
                .map(|shown| SaleLine {
                    name: page.regime(shown.regime),
                    is_best: Some(shown.regime) == sale.best,
                    is_allowed: shown.is_allowed,
                    tax: page.money(shown.total_tax),
                    net_gain: page.signed_money(shown.net_gain),
                    irr: yield_rate(page, shown.irr.map(as_percentage)),
                })
                .collect(),
        }
    }
}

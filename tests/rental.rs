#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Rental calculations against the recorded values of `tests/golden`.

mod golden_support;

use std::collections::BTreeMap;

use golden_support::{Input, assert_all_checked, check, with};
use jiff::civil::Date;
use pecule::domain::{
    irr::{DAYS_IN_YEAR, net_present_value},
    legal_rules::holding_period_allowances,
    rental::{
        Regime, RentalError, as_percentage,
        checks::{self, EnergyClass},
        depreciation::{self, Component, Depreciation, DepreciationPlan},
        existing_loans::{self, ComputedLoan, DatedPayment, ExistingLoan},
        operation::{self, CostInputs},
        parameters::{self, ParametersByYear, RentalParameters},
        projection::{self, Assumptions, Projection, RegimeYear, project},
        purchase,
        sale::{self, SaleInRegime},
        taxes::{self, CarryOver, FoncierReelYear, LmnpCarry, LmnpReelYear, RentalTax},
    },
    tax_parameters::YearValues,
};
use rust_decimal::{Decimal, prelude::FromPrimitive};
use serde_json::{Value, json};

#[test]
fn every_recorded_function_is_checked() {
    assert_all_checked("rental", include_str!("rental.rs"));
}

type Amounts = BTreeMap<String, Decimal>;

/// The arguments of a case, all decimals.
fn amounts(input: &Input) -> Amounts {
    serde_json::from_value(input.0.clone()).unwrap()
}

#[test]
fn purchase_and_loan() {
    check("rental/as_percentage", |i| {
        Ok(as_percentage(i.get("fraction")))
    });
    check("rental/agency_fee", |i| {
        Ok(purchase::agency_fee(
            i.get("price"),
            i.get("value"),
            i.get("is_share_of_price"),
        ))
    });
    check("rental/notary_fee", |i| {
        Ok(purchase::notary_fee(i.get("price"), i.get("rate")))
    });
    check("rental/total_cost", |i| {
        Ok(purchase::total_cost(
            i.get("price"),
            i.get("agency_fee"),
            i.get("notary_fee"),
            i.get("works"),
            i.get("furniture"),
            i.get("bank_fees"),
        ))
    });
    check("rental/borrowed_capital", |i| {
        Ok(purchase::borrowed_capital(
            i.get("cost"),
            i.get("down_payment"),
        ))
    });
    check("rental/monthly_insurance", |i| {
        Ok(purchase::monthly_insurance(
            i.get("capital"),
            i.get("yearly_rate"),
        ))
    });
    let schedule =
        |i: &Input| purchase::repayment_schedule(i.get("capital"), i.get("rate"), i.get("months"));
    check("rental/repayment_schedule", |i| Ok(schedule(&i)));
    check("rental/yearly_sums", |i| {
        Ok(purchase::yearly_sums(&schedule(&i)))
    });
}

fn computed_loan(found: &ComputedLoan) -> Value {
    json!({
        "number": found.number,
        "computed_monthly_payment": found.computed_monthly_payment,
        "applied_monthly_payment": found.applied_monthly_payment,
        "gap": found.gap,
        "payment_count": found.payments.len(),
    })
}

#[test]
fn loans_already_running() {
    check("rental/computed_monthly_payment", |i| {
        Ok(existing_loans::computed_monthly_payment(&i.get("loan")))
    });
    check("rental/applied_monthly_payment", |i| {
        Ok(existing_loans::applied_monthly_payment(&i.get("loan")))
    });
    check("rental/monthly_payment_gap", |i| {
        Ok(existing_loans::monthly_payment_gap(&i.get("loan")))
    });
    check("rental/insurance_for_year", |i| {
        Ok(existing_loans::insurance_for_year(
            &i.get("loan"),
            i.get("year"),
            i.get("reference_year"),
        ))
    });
    check("rental/loan_schedule", |i| {
        Ok(existing_loans::loan_schedule(
            &i.get("loan"),
            i.get("reference_year"),
        ))
    });
    check("rental/calendar_year_sums", |i| {
        let payments = existing_loans::loan_schedule(&i.get("loan"), 2030);
        let found = existing_loans::calendar_year_sums(&payments, i.get::<Vec<i32>>("years"));
        Ok(found
            .into_iter()
            .map(|(year, sum)| {
                let more =
                    json!({"monthly_payments": sum.monthly_payments(), "total": sum.total()});
                (year, with(&sum, more))
            })
            .collect::<BTreeMap<_, _>>())
    });
    check("rental/loans_summary", |i| {
        let schedules: Vec<Vec<DatedPayment>> = i
            .get::<Vec<ExistingLoan>>("loans")
            .iter()
            .map(|loan| existing_loans::loan_schedule(loan, 2030))
            .collect();
        let schedules: Vec<_> = schedules.iter().map(Vec::as_slice).collect();
        Ok(existing_loans::loans_summary(
            &schedules,
            i.get::<Vec<i32>>("years"),
        ))
    });
    check("rental/compute_loans", |i| {
        let loans: Vec<ExistingLoan> = i.get("loans");
        let found = existing_loans::compute_loans(&loans, i.get("reference_year"));
        Ok(found.iter().map(computed_loan).collect::<Vec<_>>())
    });
}

#[test]
fn rents_and_costs() {
    check("rental/growth_factor", |i| {
        Ok(operation::growth_factor(i.get("rate"), i.get("year")))
    });
    check("rental/theoretical_rents", |i| {
        Ok(operation::theoretical_rents(i.get("monthly_rent")))
    });
    check("rental/collected_rents", |i| {
        Ok(operation::collected_rents(
            i.get("monthly_rent"),
            i.get("vacancy_months"),
        ))
    });
    check("rental/recovered_charges", |i| {
        Ok(operation::recovered_charges(
            i.get("recoverable_charges"),
            i.get("vacancy_months"),
        ))
    });
    check("rental/yearly_costs", |i| {
        let inputs: CostInputs = serde_json::from_value(i.0.clone()).unwrap();
        let costs = operation::yearly_costs(&inputs);
        Ok(with(&costs, json!({"total": costs.total()})))
    });
    check("rental/gross_yield", |i| {
        let a = amounts(&i);
        Ok(operation::gross_yield(
            a["theoretical_rents"],
            a["price"],
            a["agency_fee"],
        ))
    });
    check("rental/net_yield", |i| {
        let a = amounts(&i);
        Ok(operation::net_yield(
            a["collected"],
            a["costs"],
            a["total_cost"],
        ))
    });
    check("rental/after_tax_yield", |i| {
        let a = amounts(&i);
        Ok(operation::after_tax_yield(
            a["collected"],
            a["costs"],
            a["tax"],
            a["total_cost"],
        ))
    });
    check("rental/monthly_cash_flow_before_tax", |i| {
        let a = amounts(&i);
        Ok(operation::monthly_cash_flow_before_tax(
            a["collected"],
            a["costs"],
            a["monthly_payment"],
            a["monthly_insurance"],
        ))
    });
    check("rental/monthly_cash_flow_after_tax", |i| {
        let a = amounts(&i);
        Ok(operation::monthly_cash_flow_after_tax(
            a["before_tax"],
            a["yearly_tax"],
        ))
    });
    check("rental/savings_effort", |i| {
        Ok(operation::savings_effort(i.get("cash_flow")))
    });
}

fn tax_view(tax: &RentalTax) -> Value {
    with(tax, json!({"total": tax.total()}))
}

fn by_origin(mut carry_overs: Vec<CarryOver>) -> Vec<CarryOver> {
    carry_overs.sort_by_key(|carry_over| carry_over.origin);
    carry_overs
}

#[test]
fn regimes() {
    check("rental/micro_foncier_tax", |i| {
        let tax = taxes::micro_foncier_tax(i.get("revenue"), i.get("rate"), &i.get("parameters"));
        Ok(tax_view(&tax))
    });
    check("rental/micro_bic_tax", |i| {
        let tax = taxes::micro_bic_tax(i.get("revenue"), i.get("rate"), &i.get("parameters"));
        Ok(tax_view(&tax))
    });
    check("rental/valid_carry_overs", |i| {
        let (valid, lost) =
            taxes::valid_carry_overs(i.get("carry_overs"), i.get("year"), i.get("carry_years"));
        Ok(json!({"valid": valid, "lost": lost}))
    });
    check("rental/use_carry_overs", |i| {
        let (result, left) = taxes::use_carry_overs(i.get("result"), i.get("carry_overs"));
        Ok(json!({"result": result, "carry_overs": left}))
    });
    check("rental/foncier_reel_tax", |i| {
        let inputs: FoncierReelYear = serde_json::from_value(i.0.clone()).unwrap();
        let (tax, left) =
            taxes::foncier_reel_tax(&inputs, &i.get("parameters"), i.get("carry_overs"));
        Ok(json!({"tax": tax_view(&tax), "carry_overs": by_origin(left)}))
    });
    check("rental/lmnp_reel_tax", |i| {
        let inputs: LmnpReelYear = serde_json::from_value(i.0.clone()).unwrap();
        let carry: LmnpCarry = serde_json::from_value(i.0.clone()).unwrap();
        let (tax, left) = taxes::lmnp_reel_tax(&inputs, &i.get("parameters"), carry);
        let more = json!({
            "total": tax.total(),
            "depreciation_above_cap": tax.depreciation_above_cap(),
        });
        Ok(json!({
            "tax": with(&tax, more),
            "deficits": by_origin(left.deficits),
            "depreciation_stock": left.depreciation_stock,
        }))
    });
}

#[test]
fn depreciations() {
    check("rental/straight_line", |i| {
        Ok(depreciation::straight_line(
            i.get("base"),
            i.get("years"),
            i.get("year"),
        ))
    });
    check("rental/component_depreciation", |i| {
        Ok(depreciation::component_depreciation(
            i.get("base"),
            &i.get::<Vec<Component>>("components"),
            i.get("year"),
        ))
    });
    check("rental/yearly_depreciation", |i| {
        let plan = DepreciationPlan {
            building_base: depreciation::building_base(
                i.get("price"),
                i.get("agency_fee"),
                i.get("notary_fee"),
                i.get("land_share"),
            ),
            furniture: i.get("furniture"),
            works: i.get("works"),
            building_years: 33,
            furniture_years: 6,
            works_years: 11,
            components: i.get("components"),
        };
        let found = depreciation::yearly_depreciation(&plan, i.get("year"));
        Ok(with(&found, json!({"total": found.total()})))
    });
    check("rental/capped_depreciation", |i| {
        Ok(depreciation::capped_depreciation(
            &i.get("depreciation"),
            i.get("building_and_works_base"),
            i.get("furniture_base"),
            &i.get::<RentalParameters>("parameters").depreciation,
        ))
    });
}

fn projected(input: &Input) -> Result<Projection, RentalError> {
    project(
        &input.get("assumptions"),
        &input.get("parameters"),
        input.get("start_year"),
    )
}

fn regime_view(year: &RegimeYear) -> Value {
    with(
        year,
        json!({
            "is_allowed": year.is_allowed(),
            "loan_costs": year.loan_costs(),
            "gross_tax": year.gross_tax(),
            "tax_saving": year.tax_saving(),
            "tax": tax_view(&year.tax),
        }),
    )
}

/// Sum of each amount of a regime over all the years.
fn sums(found: &Projection, regime: Regime) -> Amounts {
    let mut sums = Amounts::new();
    for year in &found.years {
        let Value::Object(fields) = json!(year.regimes[&regime]) else {
            panic!("an object is expected");
        };
        for (name, value) in fields {
            if name == "regime" || name == "tax" {
                continue;
            }
            let amount: Option<Decimal> = serde_json::from_value(value).unwrap();
            *sums.entry(name).or_default() += amount.unwrap_or_default();
        }
    }
    sums
}

fn projection_view(found: &Projection) -> Value {
    let last = found.years.len();
    let kept: Vec<_> = found
        .years
        .iter()
        .zip(1..)
        .filter(|(_, number)| [1, 2, 5, last].contains(number))
        .map(|(year, _)| {
            let regimes: BTreeMap<_, _> = year
                .regimes
                .iter()
                .map(|(regime, year)| (*regime, regime_view(year)))
                .collect();
            with(year, json!({"regimes": regimes}))
        })
        .collect();
    json!({
        "years": kept,
        "sums": Regime::ALL
            .map(|regime| (regime, sums(found, regime)))
            .into_iter()
            .collect::<BTreeMap<_, _>>(),
        "count": last,
        "best_by_year": found.years.iter().map(|year| year.best).collect::<Vec<_>>(),
        "best_regimes": found.best_regimes(),
        "values": found.years.iter().map(|year| year.property_value).collect::<Vec<_>>(),
        "spans": projection::parameters_summary(&found.years),
        "alternative": found.alternative.as_ref().map(|other| other
            .years
            .iter()
            .map(|year| year.regimes[&Regime::LmnpReel].total_tax)
            .collect::<Vec<_>>()),
        "loans": found.loans.iter().map(computed_loan).collect::<Vec<_>>(),
        "loan_years": found.loan_years,
    })
}

#[test]
fn projections() {
    check("rental/project", |i| {
        projected(&i)
            .map(|found| projection_view(&found))
            .map_err(|error| error.to_string())
    });
    check("rental/horizon", |i| {
        Ok(projection::horizon(i.get("duration_months")))
    });
    check("rental/year_count", |i| {
        let assumptions: Assumptions = i.get("assumptions");
        Ok(projection::year_count(
            &assumptions.property,
            i.get("start_year"),
        ))
    });
}

#[test]
fn financings() {
    check("rental/financing", |i| {
        let found = projected(&i).unwrap().financing;
        Ok(found
            .into_iter()
            .map(|(letting, financing)| {
                let more = json!({
                    "payment_count": financing.payments.len(),
                    "loan_year_count": financing.loan_years.len(),
                    "borrowed": financing.capital,
                });
                let mut view = with(&financing, more);
                let fields = view.as_object_mut().unwrap();
                for name in ["payments", "loan_years", "capital"] {
                    fields.remove(name);
                }
                (letting, view)
            })
            .collect::<BTreeMap<_, _>>())
    });
}

#[test]
fn warnings() {
    check("rental/lmp_warning", |i| {
        let found = projected(&i).unwrap();
        Ok(checks::lmp_warning(&found.years, &i.get("parameters")).unwrap())
    });
    check("rental/rent_control_check", |i| {
        let found =
            checks::rent_control_check(i.get("rent"), i.get("floor_area"), i.get("reference_rent"));
        Ok(found.map(|control| {
            let more = json!({
                "excess": control.excess(),
                "is_compliant": control.is_compliant(),
            });
            with(&control, more)
        }))
    });
    check("rental/energy_class_calendar", |i| {
        let found = checks::energy_class_calendar(
            i.get::<Option<EnergyClass>>("class"),
            &i.get::<Vec<i32>>("years"),
            &i.get("parameters"),
        )
        .map_err(|error| error.to_string())?;
        Ok(found
            .iter()
            .map(|status| {
                let more = json!({
                    "is_banned": status.is_banned(),
                    "is_rent_frozen": status.is_rent_frozen(),
                });
                with(status, more)
            })
            .collect::<Vec<_>>())
    });
}

#[test]
fn tax_parameters() {
    check("rental/parameters_for_year", |i| {
        let years: ParametersByYear = i.get("parameters");
        parameters::parameters_for_year(&years, i.get("year"))
            .map(|found| found.year)
            .map_err(|error| error.to_string())
    });
    check("rental/load_years", |i| {
        let years: BTreeMap<i32, YearValues> = i.get("years");
        Ok(
            match parameters::load_years(&years, i.get("start"), i.get("end")) {
                Ok(found) => json!(found),
                Err(missing) => json!(missing),
            },
        )
    });
    // A year with values of the other modules only is not a rental year.
    let years: BTreeMap<i32, YearValues> = serde_json::from_value(json!({
        "2030": {"micro_bic_ceiling": "18300"},
        "2031": {"income_tax_threshold_11": "12000", "loan_debt_ratio_max": "30"},
    }))
    .unwrap();
    assert_eq!(parameters::available_years(&years), [2030]);
}

fn sale_view(found: &SaleInRegime) -> Value {
    with(
        found,
        json!({
            "purchase_price": with(
                &found.purchase_price,
                json!({"total": found.purchase_price.total()}),
            ),
            "tax": gain_tax_view(&found.tax),
        }),
    )
}

fn gain_tax_view(tax: &sale::PropertyGainTax) -> Value {
    with(
        tax,
        json!({
            "income_tax_base": tax.income_tax_base(),
            "social_base": tax.social_base(),
            "total": tax.total(),
        }),
    )
}

#[test]
fn holding_period() {
    check("rental/add_years", |i| {
        Ok(sale::add_years(i.get("date"), i.get("count")))
    });
    check("rental/holding_end", |i| {
        Ok(sale::holding_end(i.get("year")))
    });
    check("rental/full_years", |i| {
        Ok(sale::full_years(i.get("start"), i.get("end")))
    });
    check("rental/is_over_five_years", |i| {
        Ok(sale::is_over_five_years(
            i.get::<Date>("start"),
            i.get("end"),
        ))
    });
    check("rental/holding_period_allowances", |i| {
        Ok(holding_period_allowances(i.get("full_years")))
    });
}

#[test]
fn sales() {
    let rates = |i: &Input| {
        i.get::<RentalParameters>("parameters")
            .property_gain
            .unwrap()
    };
    check("rental/property_gain_surtax", |i| {
        Ok(sale::property_gain_surtax(i.get("net_gain")))
    });
    check("rental/adjusted_purchase_price", |i| {
        let found = sale::adjusted_purchase_price(
            i.get("price"),
            i.get("actual_costs"),
            i.get("actual_works"),
            i.get("is_over_five_years"),
            i.get("added_back"),
            &rates(&i),
        );
        Ok(with(&found, json!({"total": found.total()})))
    });
    check("rental/property_gain_tax", |i| {
        let tax = sale::property_gain_tax(i.get("gross_gain"), i.get("years_held"), &rates(&i));
        Ok(gain_tax_view(&tax))
    });
    check("rental/share_without_furniture", |i| {
        Ok(sale::share_without_furniture(
            &i.get::<Depreciation>("depreciation"),
            i.get("capped"),
            &i.get::<RentalParameters>("parameters").depreciation,
        ))
    });
    check("rental/split_furniture", |i| {
        let (to_add_back, stock) = sale::split_furniture(
            &i.get("tax"),
            i.get("stock_before"),
            i.get("stock_without_furniture"),
            i.get("year_share"),
        );
        Ok(json!({"to_add_back": to_add_back, "stock": stock}))
    });
    check("rental/property_gain_works", |i| {
        Ok(sale::property_gain_works(
            &i.get("assumptions"),
            i.get("regime"),
        ))
    });
    check("rental/sale", |i| {
        let found = projected(&i).unwrap().sale.unwrap();
        let regimes: BTreeMap<_, _> = found
            .regimes
            .iter()
            .map(|(regime, sale)| (*regime, sale_view(sale)))
            .collect();
        Ok(with(&found, json!({"regimes": regimes})))
    });
}

#[test]
fn rates_of_return() {
    check("rental/net_present_value", |i| {
        let flows: Vec<_> = i
            .get::<Vec<Decimal>>("flows")
            .into_iter()
            .zip(0..)
            .map(|(amount, year)| (year * DAYS_IN_YEAR, amount))
            .collect();
        // Binary floating point, only used for its sign: compared to a millionth.
        let found = Decimal::from_f64(net_present_value(&flows, i.get("rate"))).unwrap();
        Ok(found.round_dp(6))
    });
    check("rental/irr", |i| {
        Ok(sale::internal_rate_of_return(
            &i.get::<Vec<Decimal>>("flows"),
        ))
    });
}

/// A micro regime above its ceiling is never the best, even alone.
#[test]
fn no_allowed_regime_gives_no_best_one() {
    let text = std::fs::read_to_string("tests/golden/rental/project.json").unwrap();
    let golden: Value = serde_json::from_str(&text).unwrap();
    let mut refused = 0;
    for case in golden["cases"].as_array().unwrap() {
        let Ok(mut found) = projected(&Input(&case["input"])) else {
            continue;
        };
        for year in &mut found.years {
            year.regimes.retain(|_, result| !result.is_allowed());
            refused += year.regimes.len();
            assert_eq!(projection::best_regime(&year.regimes), None);
        }
        if let Some(sale) = &mut found.sale {
            sale.regimes.retain(|_, result| !result.is_allowed);
            assert_eq!(sale::best_regime_on_sale(&sale.regimes), None);
        }
    }
    assert!(refused > 100);
}

/// The loan and its years, the deficits and the depreciation always add up.
#[test]
fn a_purchase_loan_always_adds_up() {
    for months in [1, 7, 60, 181, 300, 420] {
        for thousandths in [0, 4, 31, 90] {
            let capital = Decimal::new(17_345_679 + i64::from(months), 2);
            let payments =
                purchase::repayment_schedule(capital, Decimal::new(thousandths, 3), months);
            assert_eq!(payments.last().unwrap().remaining_capital, Decimal::ZERO);
            let years = purchase::yearly_sums(&payments);
            let repaid: Decimal = years.iter().map(|year| year.principal).sum();
            assert_eq!(repaid.round_dp(12), capital);
            assert_eq!(years.iter().map(|y| y.payment_count).sum::<i32>(), months);
        }
    }
}

/// Every euro of deficit is used, still carried, or expired.
#[test]
fn no_deficit_disappears() {
    let carry_overs: Vec<_> = (1..9)
        .map(|origin| CarryOver {
            origin,
            amount: Decimal::from(origin * 137),
        })
        .collect();
    let total: Decimal = carry_overs.iter().map(|c| c.amount).sum();
    for year in 9..20 {
        for result in [0, 90, 1000, 9000] {
            let result = Decimal::from(result);
            let (valid, lost) = taxes::valid_carry_overs(carry_overs.clone(), year, 6);
            let (taxed, left) = taxes::use_carry_overs(result, valid);
            let left: Decimal = left.iter().map(|c| c.amount).sum();
            assert_eq!((result - taxed) + left + lost, total);
        }
    }
}

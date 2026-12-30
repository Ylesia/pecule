#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The values shipped with the application.

use pecule::{
    db,
    domain::{
        income_tax::parameters::{IncomeTaxParameters, default_year},
        loan::parameters::LoanParameters,
        rental::parameters::load_years,
        tax_parameters::{TaxParameter, ValueKind},
    },
};
use rust_decimal::{Decimal, dec};
use sqlx::PgPool;

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_new_installation_can_compute_everything(db: PgPool) {
    let years = db::tax_parameters::load(&db).await.unwrap();
    assert_eq!(years.keys().copied().collect::<Vec<_>>(), [2026, 2027]);
    for (year, values) in &years {
        for parameter in TaxParameter::ALL {
            let value = values[parameter];
            let is_plausible = match parameter.kind() {
                ValueKind::Rate => value <= Decimal::ONE_HUNDRED,
                ValueKind::Count => value.fract().is_zero(),
                ValueKind::Flag => value.is_zero() || value == Decimal::ONE,
                ValueKind::Amount => true,
            };
            assert!(is_plausible, "{year} {}: {value}", parameter.key());
        }
        IncomeTaxParameters::load(&years, *year).unwrap();
        let loan = LoanParameters::in_force(&years, *year);
        assert_eq!((loan.year, loan.debt_ratio_max), (*year, Some(dec!(0.35))));
    }
    let rental = load_years(&years, 2026, 2060).unwrap();
    assert!(rental.values().all(|year| year.property_gain.is_some()));
    assert_eq!(rental[&2026].rental_income_social_rate, dec!(0.172));

    // The brackets of 2027 are not published: the page opens on 2026.
    let years = db::tax_parameters::income_tax_years(&db).await.unwrap();
    assert_eq!(years, [(2027, true), (2026, false)]);
    assert_eq!(default_year(&years), Some(2026));
}

/// Database left by a later version, then started with this one.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_unknown_key_is_ignored(db: PgPool) {
    sqlx::query("INSERT INTO tax_parameters (year, key, value) VALUES (2026, 'later_rule', 1)")
        .execute(&db)
        .await
        .unwrap();
    let years = db::tax_parameters::load(&db).await.unwrap();
    assert_eq!(years[&2026].len(), TaxParameter::ALL.len());
}

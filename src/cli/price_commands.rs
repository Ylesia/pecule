//! Commands about the prices and the history. They write in English on the standard output.

use std::io::Write;

use anyhow::{Context, bail, ensure};
use jiff::civil::Date;
use rust_decimal::Decimal;

use super::command_state;
use crate::{
    db::wealth::assets,
    domain::wealth::kinds::{StartedBy, UpdateCategory},
    evening,
    i18n::Lang,
    prices::{
        Problem,
        backfill::{self, Backfill},
        update::{self, News, Outcome},
    },
    state::AppState,
};

const LANG: Lang = Lang::En;

fn say(text: impl std::fmt::Display) -> anyhow::Result<()> {
    writeln!(std::io::stdout(), "{text}")?;
    Ok(())
}

fn news(state: &AppState, news: &News) -> String {
    match news {
        News::Price {
            price,
            currency,
            priced_at,
        } => {
            let time = priced_at.to_zoned_datetime(state.config.time_zone.clone());
            let price = LANG.price_in(*price, currency);
            format!("{price} ({})", time.strftime("%Y-%m-%d %H:%M"))
        }
        News::Rate { rate, date } => format!("{} for 1 EUR ({date})", rate.normalize()),
    }
}

fn reason(problem: &Problem) -> String {
    problem.text(LANG)
}

pub async fn update(category: Option<UpdateCategory>, is_dry_run: bool) -> anyhow::Result<()> {
    let state = command_state().await?;
    if is_dry_run {
        say("Dry run: nothing is written.")?;
    }
    let all = category.map_or_else(|| UpdateCategory::ALL.to_vec(), |category| vec![category]);
    for category in all {
        let report = update::update(&state, category, StartedBy::Command, is_dry_run).await;
        let counts = report.counts();
        say(format_args!(
            "{}: {} updated, {} skipped, {} failed",
            category.code(),
            counts.updated,
            counts.skipped,
            counts.errors
        ))?;
        for line in &report.lines {
            let (mark, text) = match &line.outcome {
                Outcome::Updated(given) => ('+', news(&state, given)),
                Outcome::AlreadyKnown(given) => {
                    ('-', format!("nothing newer than {}", news(&state, given)))
                }
                Outcome::Skipped(problem) => ('-', reason(problem)),
                Outcome::Failed(problem) => ('!', reason(problem)),
            };
            say(format_args!("  {mark} {:<28} {text}", line.name))?;
        }
    }
    Ok(())
}

pub async fn daily_prices() -> anyhow::Result<()> {
    let state = command_state().await?;
    let today = state.today();
    let report = evening::record_daily_prices(&state.db, today).await?;
    say(format_args!("{today}: {} prices saved", report.saved.len()))?;
    for name in &report.without_price {
        say(format_args!("  - {name}: no known price"))?;
    }
    if !report.failed.is_empty() {
        bail!("not saved: {}", report.failed.join(", "));
    }
    Ok(())
}

pub async fn snapshot(date: Option<Date>) -> anyhow::Result<()> {
    let state = command_state().await?;
    let today = state.today();
    let date = date.unwrap_or(today);
    ensure!(date <= today, "the date is in the future");
    if date < today {
        say("This date is past: it gets the present prices and balances.")?;
    }
    let snapshots = evening::take_snapshots(&state.db, date).await?;
    let total: Decimal = snapshots.iter().map(|snapshot| snapshot.value_eur).sum();
    say(format_args!(
        "{date}: {} accounts, total {}",
        snapshots.len(),
        LANG.money(total)
    ))?;
    let incomplete = snapshots.iter().filter(|s| !s.is_complete).count();
    if incomplete > 0 {
        say(format_args!(
            "  {incomplete} incomplete: a price or an exchange rate is missing"
        ))?;
    }
    Ok(())
}

pub async fn backfill(asset: Option<i64>, days: i32, is_dry_run: bool) -> anyhow::Result<()> {
    let state = command_state().await?;
    let assets = match asset {
        Some(id) => {
            let asset = assets::find(&state.db, id).await?;
            vec![asset.with_context(|| format!("there is no asset number {id}"))?]
        }
        None => assets::held(&state.db).await?,
    };
    if is_dry_run {
        say("Dry run: nothing is written.")?;
    }
    let verb = if is_dry_run { "to add" } else { "added" };
    let mut total = 0;
    let mut failures = 0;
    for Backfill {
        asset_id,
        name,
        outcome,
    } in backfill::backfill(&state, assets, days, is_dry_run).await
    {
        let (mark, text) = match outcome {
            backfill::Outcome::Manual => ('-', "price typed by hand, no source to ask".to_owned()),
            backfill::Outcome::Skipped(problem) => ('-', reason(&problem)),
            backfill::Outcome::Failed(problem) => {
                failures += 1;
                ('!', reason(&problem))
            }
            backfill::Outcome::Filled {
                added,
                already_there,
                first,
                last,
                shortened_to,
            } => {
                total += added;
                let note = shortened_to
                    .map(|days| format!(" (the source gives {days} days at most)"))
                    .unwrap_or_default();
                let text =
                    format!("{added} days {verb}, {already_there} there, {first} to {last}{note}");
                ('+', text)
            }
        };
        say(format_args!("  {mark} {name} (number {asset_id}): {text}"))?;
    }
    say(format_args!(
        "Total: {total} days {verb}, {failures} failed"
    ))
}

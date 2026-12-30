//! Work done at fixed hours, in the time zone of the household: prices, history, mails, clean-up.
//!
//! Nothing is planned in the database: a restart counts the hours again.

use std::time::Duration;

use jiff::{SignedDuration, ToSpan, ZonedDateTime, civil::DateTime};
use tokio::task::JoinSet;

use crate::{
    db,
    domain::wealth::kinds::{StartedBy, UpdateCategory},
    evening,
    prices::{incidents, update},
    reminders,
    state::AppState,
};

/// A job that could not start in time is left out: the machine was asleep, for example.
const LATEST_START: SignedDuration = SignedDuration::from_mins(5);
/// Short, so that a change of the clock of the machine is noticed.
const LONGEST_SLEEP: SignedDuration = SignedDuration::from_secs(30);
/// The log of the agents says who asked what: nobody needs it longer.
const AGENT_CALLS_KEPT: SignedDuration = SignedDuration::from_hours(90 * 24);
const REMINDERS_HOUR: i8 = 8;
const CATCH_UP_PAUSE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Prices(UpdateCategory),
    Snapshots,
    DailyPrices,
    SilentSources,
    Reminders,
    PurgeLog,
}

impl Job {
    pub const ALL: [Self; 9] = [
        Self::Prices(UpdateCategory::Crypto),
        Self::Prices(UpdateCategory::Stocks),
        Self::Prices(UpdateCategory::Funds),
        Self::Prices(UpdateCategory::ExchangeRates),
        // Apart, so that one still happens when the other fails.
        Self::Snapshots,
        Self::DailyPrices,
        Self::SilentSources,
        Self::Reminders,
        Self::PurgeLog,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Prices(UpdateCategory::Crypto) => "prices-crypto",
            Self::Prices(UpdateCategory::Stocks) => "prices-stocks",
            Self::Prices(UpdateCategory::Funds) => "prices-funds",
            Self::Prices(UpdateCategory::ExchangeRates) => "exchange-rates",
            Self::Snapshots => "snapshot",
            Self::DailyPrices => "daily-prices",
            Self::SilentSources => "price-alerts",
            Self::Reminders => "reminders",
            Self::PurgeLog => "purge",
        }
    }

    /// Whether the job starts at this minute.
    fn is_due(self, time: DateTime) -> bool {
        let (hour, minute) = (time.hour(), time.minute());
        match self {
            Self::Prices(UpdateCategory::Crypto) => minute % 10 == 0,
            // Monday to Friday, while the exchanges of Europe or America are open.
            Self::Prices(UpdateCategory::Stocks) => {
                time.weekday().to_monday_one_offset() <= 5
                    && minute % 15 == 0
                    && ((9..22).contains(&hour) || (hour, minute) == (22, 0))
            }
            Self::Prices(UpdateCategory::Funds) => (hour, minute) == (18, 30),
            // Published around 16:00.
            Self::Prices(UpdateCategory::ExchangeRates) => (hour, minute) == (16, 30),
            Self::Snapshots | Self::DailyPrices => (hour, minute) == (23, 30),
            Self::SilentSources => minute == 5,
            Self::Reminders => (hour, minute) == (REMINDERS_HOUR, 0),
            Self::PurgeLog => (hour, minute) == (3, 0),
        }
    }

    /// Next start after `now`.
    pub fn next_after(self, now: &ZonedDateTime) -> ZonedDateTime {
        const MINUTES_IN_A_WEEK: i64 = 7 * 24 * 60;
        let this_minute = now.timestamp().as_second().div_euclid(60);
        (1..=MINUTES_IN_A_WEEK)
            .filter_map(|count| {
                let time = jiff::Timestamp::from_second((this_minute + count) * 60).ok()?;
                Some(time.to_zoned_datetime(now.time_zone().clone()))
            })
            .find(|time| self.is_due(time.datetime()))
            // Every job is due at least once a week.
            .unwrap_or_else(|| now.saturating_add(1.hour()))
    }

    /// Pause before a first run when the worker starts, if there is one.
    fn at_start(self, now: DateTime) -> Option<Duration> {
        match self {
            // The rates are needed at once in a new installation.
            Self::Prices(UpdateCategory::ExchangeRates) => Some(Duration::ZERO),
            // The hour may have passed while the machine was off. Not before it: no mail at night.
            Self::Reminders if now.hour() >= REMINDERS_HOUR => Some(CATCH_UP_PAUSE),
            _ => None,
        }
    }

    async fn run(self, state: &AppState) -> anyhow::Result<()> {
        match self {
            Self::Prices(category) => {
                update::update(state, category, StartedBy::Schedule, false).await;
            }
            Self::Snapshots => {
                let taken = evening::take_snapshots(&state.db, state.today()).await?;
                tracing::info!(accounts = taken.len(), "snapshots taken");
            }
            Self::DailyPrices => {
                let report = evening::record_daily_prices(&state.db, state.today()).await?;
                tracing::info!(
                    saved = report.saved.len(),
                    without_price = report.without_price.len(),
                    failed = report.failed.len(),
                    "daily prices recorded"
                );
            }
            Self::SilentSources => incidents::check(state).await?,
            Self::Reminders => {
                let report = reminders::send(state).await?;
                tracing::info!(sent = report.sent, failed = report.failed, "reminders");
            }
            Self::PurgeLog => {
                let deleted = update::purge_log(state).await?;
                tracing::info!(deleted, "old price updates deleted from the log");
                let limit = state.now().timestamp() - AGENT_CALLS_KEPT;
                let deleted = db::agent::delete_calls_before(&state.db, limit).await?;
                tracing::info!(deleted, "old calls of the agents deleted from the log");
            }
        }
        Ok(())
    }
}

/// Never ends by itself.
pub async fn run(state: AppState) {
    let mut jobs = JoinSet::new();
    for job in Job::ALL {
        tracing::info!(job = job.name(), next = %job.next_after(&state.now()), "job planned");
        jobs.spawn(repeat(job, state.clone()));
    }
    while let Some(ended) = jobs.join_next().await {
        tracing::error!(?ended, "a job is over");
    }
}

async fn repeat(job: Job, state: AppState) {
    if let Some(pause) = job.at_start(state.now().datetime()) {
        tokio::time::sleep(pause).await;
        attempt(job, &state).await;
    }
    loop {
        // A job that lasts longer than its period is not started twice.
        let next = job.next_after(&state.now());
        let late = wait_for(&state, &next).await;
        if late > LATEST_START {
            tracing::warn!(job = job.name(), "job left out: too late");
        } else {
            attempt(job, &state).await;
        }
    }
}

/// How late it is in the end.
async fn wait_for(state: &AppState, time: &ZonedDateTime) -> SignedDuration {
    loop {
        let left = time.duration_since(&state.now());
        match Duration::try_from(left.min(LONGEST_SLEEP)) {
            Ok(pause) if !pause.is_zero() => tokio::time::sleep(pause).await,
            _ => return -left,
        }
    }
}

/// A failure, even a crash, is written in the log and the next start is kept.
async fn attempt(job: Job, state: &AppState) {
    let state = state.clone();
    let result = tokio::spawn(async move { job.run(&state).await }).await;
    let error = match result {
        Ok(Ok(())) => return,
        Ok(Err(error)) => format!("{error:#}"),
        Err(crash) => crash.to_string(),
    };
    tracing::error!(job = job.name(), error, "job failed");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(job: Job, now: &str) -> String {
        let now: ZonedDateTime = format!("{now}[Europe/Paris]").parse().unwrap();
        job.next_after(&now).strftime("%a %d %H:%M").to_string()
    }

    #[test]
    fn crypto_prices_come_every_ten_minutes_day_and_night() {
        let crypto = Job::Prices(UpdateCategory::Crypto);
        assert_eq!(next(crypto, "2027-01-02T03:04:05"), "Sat 02 03:10");
        assert_eq!(next(crypto, "2027-01-02T23:50:00"), "Sun 03 00:00");
    }

    #[test]
    fn stock_prices_come_while_the_exchanges_are_open() {
        let stocks = Job::Prices(UpdateCategory::Stocks);
        assert_eq!(next(stocks, "2027-01-04T08:20:00"), "Mon 04 09:00");
        assert_eq!(next(stocks, "2027-01-04T21:50:00"), "Mon 04 22:00");
        assert_eq!(next(stocks, "2027-01-04T22:00:10"), "Tue 05 09:00");
        assert_eq!(next(stocks, "2027-01-08T22:00:00"), "Mon 11 09:00");
    }

    #[test]
    fn the_other_jobs_have_their_hour() {
        let now = "2027-01-04T12:00:00";
        let planned: Vec<_> = Job::ALL[2..]
            .iter()
            .map(|job| (job.name(), next(*job, now)))
            .collect();
        let expected = [
            ("prices-funds", "Mon 04 18:30"),
            ("exchange-rates", "Mon 04 16:30"),
            ("snapshot", "Mon 04 23:30"),
            ("daily-prices", "Mon 04 23:30"),
            ("price-alerts", "Mon 04 12:05"),
            ("reminders", "Tue 05 08:00"),
            ("purge", "Tue 05 03:00"),
        ];
        assert_eq!(
            planned,
            expected.map(|(name, time)| (name, time.to_owned()))
        );
    }

    #[test]
    fn missed_reminders_leave_soon_after_the_start_but_not_at_night() {
        let at = |hour| jiff::civil::date(2027, 1, 4).at(hour, 0, 0, 0);
        assert_eq!(Job::Reminders.at_start(at(7)), None);
        assert_eq!(Job::Reminders.at_start(at(8)), Some(CATCH_UP_PAUSE));
        assert_eq!(Job::Snapshots.at_start(at(12)), None);
    }

    #[test]
    fn the_evening_stays_the_evening_when_the_clocks_change() {
        // Summer time starts on 28 March 2027 at 02:00.
        assert_eq!(next(Job::Snapshots, "2027-03-27T23:30:00"), "Sun 28 23:30");
        assert_eq!(next(Job::PurgeLog, "2027-03-27T23:30:00"), "Sun 28 03:00");
    }
}

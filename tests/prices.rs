#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Price sources, updates, history and the refresh button, with recorded answers: the tests never
//! use the network. It is Wednesday 23 December 2026, noon in Paris.

mod common;

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use axum::http::StatusCode;
use common::{Site, config, plain};
use pecule::{
    db::{
        self,
        wealth::{assets, history::AccountSnapshot, updates::Counts},
    },
    domain::wealth::kinds::{StartedBy, UpdateCategory},
    evening,
    i18n::Lang,
    prices::{
        Http, HttpError, PriceSources, Problem, Reply,
        backfill::{self, backfill},
        incidents,
        update::{self, Line, News, Outcome, Report, update},
    },
    state::AppState,
    web,
};
use rust_decimal::{Decimal, dec};
use sqlx::PgPool;

const ECB: &str = include_str!("recorded/ecb_daily.xml");
const CRYPTO: &str = include_str!("recorded/coinmarketcap_latest.json");
const WRONG_KEY: &str = include_str!("recorded/coinmarketcap_wrong_key.json");
const SESSION: &str = include_str!("recorded/yahoo_session.json");
const DAYS: &str = include_str!("recorded/yahoo_days.json");
const UNKNOWN: &str = include_str!("recorded/yahoo_unknown.json");
const NOW: &str = "2026-12-23T12:00:00+01:00";
const KEY: &str = "invented-key";
const BOTH_ON: [(&str, &str); 2] = [
    ("COINMARKETCAP_API_KEY", KEY),
    ("PECULE_YAHOO_PRICES", "true"),
];

type Headers = Vec<(String, String)>;

/// Answers of the sources, by a part of the address. The last one is given again and again.
#[derive(Default)]
struct Recorded {
    answers: Mutex<Vec<(String, VecDeque<Option<Reply>>)>>,
    calls: Mutex<Vec<(String, Headers)>>,
}

impl Recorded {
    fn answer(&self, part: &str, replies: &[Option<(u16, &str)>]) {
        let replies = replies
            .iter()
            .map(|reply| {
                reply.map(|(status, body)| Reply {
                    status,
                    body: body.as_bytes().to_vec(),
                })
            })
            .collect();
        let mut answers = self.answers.lock().unwrap();
        answers.retain(|(known, _)| known != part);
        answers.push((part.to_owned(), replies));
    }

    fn calls(&self) -> Vec<String> {
        let calls = self.calls.lock().unwrap();
        calls.iter().map(|(url, _)| url.clone()).collect()
    }
}

impl Http for Recorded {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Reply, HttpError> {
        let headers = headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        self.calls.lock().unwrap().push((url.to_owned(), headers));
        let mut answers = self.answers.lock().unwrap();
        let (_, replies) = answers
            .iter_mut()
            .find(|(part, _)| url.contains(part.as_str()))
            .unwrap_or_else(|| panic!("no recorded answer for {url}"));
        let reply = if replies.len() > 1 {
            replies.pop_front().unwrap()
        } else {
            replies[0].clone()
        };
        reply.ok_or_else(|| HttpError("timeout".to_owned()))
    }
}

struct World {
    site: Site,
    state: AppState,
    sources: Arc<Recorded>,
}

impl World {
    async fn new(db: PgPool, settings: &[(&str, &str)]) -> Self {
        let sources = Arc::new(Recorded::default());
        sources.answer("coinmarketcap", &[Some((200, CRYPTO))]);
        sources.answer("yahoo", &[Some((200, SESSION))]);
        sources.answer("ecb.europa.eu", &[Some((200, ECB))]);
        let config = config(settings);
        let prices = PriceSources::new(&config, sources.clone());
        let mut state = AppState::new(config, db.clone());
        state.prices = prices;
        state.fixed_now = Some(NOW.parse().unwrap());
        let app = web::app(state.clone(), web::all_routes()).unwrap();
        let site = Site { app, db };
        site.create_household().await;
        let world = Self {
            site,
            state,
            sources,
        };
        world
            .run(
                "INSERT INTO accounts (name, kind, owner_id, tracking_mode, is_active)
                 SELECT v.name, 'cto', m.id, v.mode, v.is_active FROM members m,
                     (VALUES ('Open', 'holdings', true), ('Closed', 'holdings', false),
                             ('Savings', 'manual_balance', true)) AS v (name, mode, is_active)
                 WHERE m.name = 'Partner1'",
            )
            .await;
        world
    }

    async fn run(&self, sql: &str) {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.site.db)
            .await
            .unwrap();
    }

    /// Adds an asset held in "Open".
    async fn asset(&self, name: &str, kind: &str, source: &str, symbol: &str) -> i64 {
        self.asset_in("Open", name, kind, source, symbol).await
    }

    async fn asset_in(
        &self,
        account: &str,
        name: &str,
        kind: &str,
        source: &str,
        symbol: &str,
    ) -> i64 {
        let id = self
            .site
            .number(&format!(
                "INSERT INTO assets (name, kind, price_source, symbol, asset_class, region)
                 VALUES ('{name}', '{kind}', '{source}', '{symbol}', 'other', 'other') RETURNING id"
            ))
            .await;
        self.run(&format!(
            "INSERT INTO holdings (account_id, asset_id, quantity, average_cost)
             SELECT id, {id}, 2, 10 FROM accounts WHERE name = '{account}'"
        ))
        .await;
        id
    }

    async fn update(&self, category: UpdateCategory) -> Report {
        update(&self.state, category, StartedBy::Command, false).await
    }

    async fn price(&self, id: i64) -> Option<Decimal> {
        let asset = assets::find(&self.state.db, id).await.unwrap().unwrap();
        asset.last_price
    }

    async fn backfill(&self, id: i64, days: i32) -> backfill::Outcome {
        let asset = assets::find(&self.state.db, id).await.unwrap().unwrap();
        let mut all = backfill(&self.state, vec![asset], days, false).await;
        assert_eq!(all.len(), 1);
        all.remove(0).outcome
    }

    async fn incidents(&self) -> String {
        incidents::check(&self.state).await.unwrap();
        self.site
            .text(
                "SELECT COALESCE(string_agg(category || CASE WHEN recovered_at IS NULL
                     THEN ' open' ELSE ' closed' END, ', ' ORDER BY id), '')
                 FROM price_source_incidents",
            )
            .await
    }

    async fn logged_run(&self, category: &str, start: &str, updated: i32, errors: i32) {
        self.run(&format!(
            "INSERT INTO price_update_runs
                 (category, started_by, started_at, finished_at, updated_count, error_count)
             VALUES ('{category}', 'schedule', '{start}', '{start}', {updated}, {errors})"
        ))
        .await;
    }
}

fn outcomes(report: &Report) -> Vec<(&str, &Outcome)> {
    let of = |line: &'_ Line| line.name.clone();
    let mut lines: Vec<_> = report.lines.iter().collect();
    lines.sort_by_key(|line| of(line));
    lines
        .into_iter()
        .map(|line| (line.name.as_str(), &line.outcome))
        .collect()
}

fn failed(problem: Problem) -> Outcome {
    Outcome::Failed(problem)
}

// --- Crypto ---

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn crypto_prices_come_in_one_request(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    let bitcoin = world.asset("Bitcoin", "crypto", "coinmarketcap", "1").await;
    let ether = world
        .asset("Ether", "crypto", "coinmarketcap", "1027")
        .await;
    world.asset("Lost", "crypto", "coinmarketcap", "99").await;
    world.asset("Word", "crypto", "coinmarketcap", "BTC").await;
    world.asset("Nothing", "crypto", "coinmarketcap", "").await;
    world.asset("By hand", "crypto", "manual", "1").await;
    world
        .asset_in("Closed", "Old", "crypto", "coinmarketcap", "5")
        .await;
    world
        .asset_in("Savings", "Hidden", "crypto", "coinmarketcap", "6")
        .await;

    let report = world.update(UpdateCategory::Crypto).await;
    assert_eq!(
        world.sources.calls(),
        [
            "https://pro-api.coinmarketcap.com/v2/cryptocurrency/quotes/latest\
             ?id=1,1027,99&convert=EUR&skip_invalid=true"
        ]
    );
    let headers = world.sources.calls.lock().unwrap()[0].1.clone();
    assert!(headers.contains(&("X-CMC_PRO_API_KEY".to_owned(), KEY.to_owned())));
    let symbol = |text: &str| text.to_owned();
    assert_eq!(
        outcomes(&report),
        [
            (
                "Bitcoin",
                &Outcome::Updated(News::Price {
                    price: dec!(84123.456789),
                    currency: "EUR".to_owned(),
                    priced_at: "2026-12-17T13:02:00Z".parse().unwrap(),
                })
            ),
            (
                "Ether",
                &Outcome::Updated(News::Price {
                    price: dec!(3210.5),
                    currency: "EUR".to_owned(),
                    priced_at: "2026-12-17T13:01:00Z".parse().unwrap(),
                })
            ),
            (
                "Lost",
                &failed(Problem::UnknownSymbol {
                    symbol: symbol("99")
                })
            ),
            ("Nothing", &Outcome::Skipped(Problem::NoSymbol)),
            (
                "Word",
                &Outcome::Skipped(Problem::NotANumber {
                    symbol: symbol("BTC")
                })
            ),
        ]
    );
    assert_eq!(world.price(bitcoin).await, Some(dec!(84123.456789)));
    assert_eq!(world.price(ether).await, Some(dec!(3210.5)));

    // The log says the same, and can be read again.
    let lines = world
        .site
        .text("SELECT lines::text FROM price_update_runs WHERE finished_at IS NOT NULL")
        .await;
    let lines: Vec<Line> = serde_json::from_str(&lines).unwrap();
    assert_eq!(lines, report.lines);

    // Nothing newer: the price is not written twice.
    let again = world.update(UpdateCategory::Crypto).await;
    let counts = Counts {
        updated: 0,
        skipped: 4,
        errors: 1,
    };
    assert_eq!(again.counts(), counts);
    assert_eq!(world.site.number("SELECT count(*) FROM prices").await, 2);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_failure_keeps_the_old_price(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    let bitcoin = world.asset("Bitcoin", "crypto", "coinmarketcap", "1").await;
    world.update(UpdateCategory::Crypto).await;
    let missing_key = |status| {
        failed(Problem::Refused {
            status,
            message: "API key missing.".to_owned(),
        })
    };
    let no_price = r#"{"data":{"1":[{"quote":{"EUR":{"price":null}}}]}}"#;
    for (reply, expected) in [
        (None, failed(Problem::Unreachable)),
        (Some((401, WRONG_KEY)), missing_key(401)),
        (Some((200, WRONG_KEY)), missing_key(200)),
        (Some((200, "<html>")), failed(Problem::Unreadable)),
        (
            Some((200, no_price)),
            failed(Problem::NoPrice {
                symbol: "1".to_owned(),
            }),
        ),
        (
            Some((302, "")),
            failed(Problem::Refused {
                status: 302,
                message: String::new(),
            }),
        ),
    ] {
        world.sources.answer("coinmarketcap", &[reply]);
        let report = world.update(UpdateCategory::Crypto).await;
        assert_eq!(outcomes(&report), [("Bitcoin", &expected)]);
        assert_eq!(world.price(bitcoin).await, Some(dec!(84123.456789)));
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_newer_price_typed_by_hand_stays(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    let bitcoin = world.asset("Bitcoin", "crypto", "coinmarketcap", "1").await;
    let now = world.state.now().timestamp();
    assets::type_price(&world.state.db, bitcoin, dec!(5), now)
        .await
        .unwrap();
    let report = world.update(UpdateCategory::Crypto).await;
    assert!(matches!(report.lines[0].outcome, Outcome::AlreadyKnown(_)));
    assert_eq!(world.price(bitcoin).await, Some(dec!(5)));
    // It is kept in the history of the prices all the same.
    assert_eq!(world.site.number("SELECT count(*) FROM prices").await, 2);
}

// --- Stocks and funds ---

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn stocks_and_funds_are_asked_for_apart(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    let stock = world.asset("World", "etf", "yahoo", "WORLD.PA").await;
    world.asset("My fund", "fund", "yahoo", "0P/1 X").await;
    let report = world.update(UpdateCategory::Stocks).await;
    // The latest price that exists, without the noise of binary numbers.
    let price = News::Price {
        price: dec!(101.26),
        currency: "EUR".to_owned(),
        priced_at: "2026-12-23T08:15:00Z".parse().unwrap(),
    };
    assert_eq!(outcomes(&report), [("World", &Outcome::Updated(price))]);
    assert_eq!(world.price(stock).await, Some(dec!(101.26)));
    world.update(UpdateCategory::Funds).await;
    assert_eq!(
        world.sources.calls(),
        [
            "https://query1.finance.yahoo.com/v8/finance/chart/WORLD.PA?range=5d&interval=15m",
            "https://query1.finance.yahoo.com/v8/finance/chart/0P%2F1%20X?range=1mo&interval=1d",
        ]
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_answer_that_does_not_fit_is_left_out(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    let id = world.asset("London", "stock", "yahoo", "LON").await;
    let pence = SESSION.replace("\"EUR\"", "\"GBp\"");
    let empty = r#"{"chart":{"result":[{"meta":{"currency":"EUR"},"indicators":{"quote":[{}]}}]}}"#;
    let symbol = "LON".to_owned();
    for (reply, expected) in [
        (
            (200, pence.as_str()),
            Problem::OtherCurrency {
                given: "GBp".to_owned(),
                expected: "EUR".to_owned(),
            },
        ),
        (
            (404, UNKNOWN),
            Problem::UnknownSymbol {
                symbol: symbol.clone(),
            },
        ),
        ((200, empty), Problem::NoPrice { symbol }),
        (
            (429, "Too Many Requests"),
            Problem::Refused {
                status: 429,
                message: String::new(),
            },
        ),
        ((200, "Will be right back"), Problem::Unreadable),
    ] {
        world.sources.answer("yahoo", &[Some(reply)]);
        let report = world.update(UpdateCategory::Stocks).await;
        assert_eq!(outcomes(&report), [("London", &failed(expected))]);
    }
    assert_eq!(world.price(id).await, None);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_silent_source_is_not_asked_again_and_again(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    for number in 1..=9 {
        let name = format!("Stock {number}");
        world
            .asset(&name, "stock", "yahoo", &format!("S{number}"))
            .await;
    }
    world.sources.answer("yahoo", &[None]);
    let report = world.update(UpdateCategory::Stocks).await;
    assert_eq!(report.counts().errors, 9);
    assert_eq!(world.sources.calls().len(), 4);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn nothing_is_asked_without_a_key_or_a_switch(db: PgPool) {
    let world = World::new(db, &[]).await;
    let bitcoin = world.asset("Bitcoin", "crypto", "coinmarketcap", "1").await;
    let stock = world.asset("World", "etf", "yahoo", "WORLD.PA").await;
    let report = world.update(UpdateCategory::Crypto).await;
    let off = Outcome::Skipped(Problem::MissingKey);
    assert_eq!(outcomes(&report), [("Bitcoin", &off)]);
    let report = world.update(UpdateCategory::Stocks).await;
    let off = Outcome::Skipped(Problem::YahooOff);
    assert_eq!(outcomes(&report), [("World", &off)]);
    for (id, problem) in [(bitcoin, Problem::MissingKey), (stock, Problem::YahooOff)] {
        let outcome = world.backfill(id, 10).await;
        assert_eq!(outcome, backfill::Outcome::Skipped(problem));
    }
    assert!(world.sources.calls().is_empty());
}

// --- Exchange rates ---

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn exchange_rates_are_kept_once(db: PgPool) {
    let world = World::new(db, &[]).await;
    let dry = update(
        &world.state,
        UpdateCategory::ExchangeRates,
        StartedBy::Command,
        true,
    )
    .await;
    assert_eq!(dry.counts().updated, 4);
    assert_eq!(
        world
            .site
            .number("SELECT count(*) FROM exchange_rates")
            .await
            + world
                .site
                .number("SELECT count(*) FROM price_update_runs")
                .await,
        0
    );
    let report = world.update(UpdateCategory::ExchangeRates).await;
    assert_eq!(report.counts().updated, 4);
    let latest = assets::latest_rates(&world.state.db).await.unwrap();
    assert_eq!(latest.rates["USD"], dec!(1.0850));
    assert_eq!(latest.dates[0].1, "2026-12-17".parse().unwrap());
    let report = world.update(UpdateCategory::ExchangeRates).await;
    assert_eq!((report.counts().updated, report.counts().skipped), (0, 4));

    // A corrected rate replaces the first one.
    let corrected = ECB.replace("1.0850", "1.0900");
    world
        .sources
        .answer("ecb.europa.eu", &[Some((200, &corrected))]);
    let report = world.update(UpdateCategory::ExchangeRates).await;
    assert_eq!(report.counts().updated, 1);
    let latest = assets::latest_rates(&world.state.db).await.unwrap();
    assert_eq!(latest.rates["USD"], dec!(1.09));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn exchange_rates_that_cannot_be_read_change_nothing(db: PgPool) {
    let world = World::new(db, &[]).await;
    let refused = Problem::Refused {
        status: 503,
        message: String::new(),
    };
    for (reply, problem) in [
        (None, Problem::Unreachable),
        (Some((503, "")), refused),
        (Some((200, "<html></html>")), Problem::Unreadable),
        (
            Some((200, "<Cube currency='USD' rate='1.1'/>")),
            Problem::Unreadable,
        ),
    ] {
        world.sources.answer("ecb.europa.eu", &[reply]);
        let report = world.update(UpdateCategory::ExchangeRates).await;
        assert_eq!(outcomes(&report), [("", &failed(problem))]);
    }
    let count = world.site.number("SELECT count(*) FROM exchange_rates");
    assert_eq!(count.await, 0);
}

// --- Past prices ---

/// Two points of the past, as CoinMarketCap gives them.
const PAST: &str = r#"{"status":{"error_code":"0"},"data":{"1":{"quotes":[
    {"timestamp":"2026-12-21T00:00:00.000Z","quote":{"EUR":{"price":80000.123456789}}},
    {"timestamp":"2026-12-22T00:00:00.000Z","quote":{"EUR":{"price":81000}}}]}}}"#;

fn refusal(code: u16, message: &str) -> String {
    format!(r#"{{"status":{{"error_code":{code},"error_message":"{message}"}}}}"#)
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn past_stock_prices_fill_the_missing_days_only(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    world.sources.answer("yahoo", &[Some((200, DAYS))]);
    let id = world.asset("World", "etf", "yahoo", "WORLD.PA").await;
    world
        .run(&format!(
            "INSERT INTO daily_prices (asset_id, date, price, currency, quantity, source)
             VALUES ({id}, '2026-12-22', 77, 'EUR', 3, 'manual')"
        ))
        .await;
    let filled = |added, already_there| backfill::Outcome::Filled {
        added,
        already_there,
        first: "2026-12-18".parse().unwrap(),
        last: "2026-12-22".parse().unwrap(),
        shortened_to: None,
    };
    // Neither the day without a price nor today.
    assert_eq!(world.backfill(id, 365).await, filled(1, 1));
    assert_eq!(world.backfill(id, 365).await, filled(0, 2));
    assert_eq!(
        world
            .site
            .text(
                "SELECT string_agg(concat_ws(' ', date, price::float8, quantity::int), ', '
                     ORDER BY date) FROM daily_prices"
            )
            .await,
        "2026-12-18 100, 2026-12-22 77 3"
    );
    assert_eq!(world.price(id).await, None);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_midnight_price_belongs_to_the_evening_before(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    world.sources.answer("coinmarketcap", &[Some((200, PAST))]);
    let id = world.asset("Bitcoin", "crypto", "coinmarketcap", "1").await;
    let filled = backfill::Outcome::Filled {
        added: 2,
        already_there: 0,
        first: "2026-12-20".parse().unwrap(),
        last: "2026-12-21".parse().unwrap(),
        shortened_to: None,
    };
    assert_eq!(world.backfill(id, 10).await, filled);
    assert_eq!(
        world.sources.calls(),
        [
            "https://pro-api.coinmarketcap.com/v3/cryptocurrency/quotes/historical\
             ?id=1&time_start=2026-12-13T12:00:00Z&time_end=2026-12-23T00:30:00Z\
             &interval=daily&count=11&convert=EUR"
        ]
    );
    let price = "SELECT price::text FROM daily_prices WHERE date = '2026-12-20'";
    assert_eq!(world.site.text(price).await, "80000.123457");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_past_too_long_for_the_offer_is_shortened_once(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    for (name, symbol) in [("Bitcoin", "1"), ("Same", "1")] {
        world.asset(name, "crypto", "coinmarketcap", symbol).await;
    }
    world
        .asset("Ether", "crypto", "coinmarketcap", "1027")
        .await;
    let too_long = refusal(1006, "Your plan is limited to 12 months of historical data");
    let too_long = Some((403, too_long.as_str()));
    // The second asset without its number around the prices: the source does both.
    let direct = PAST
        .replace(r#"{"1":{"quotes""#, r#"{"quotes""#)
        .replace("}}}]}}}", "}}}]}}");
    let good = [Some((200, PAST)), Some((200, direct.as_str()))];
    world
        .sources
        .answer("coinmarketcap", &[too_long, good[0], good[1]]);
    let assets = assets::held(&world.state.db).await.unwrap();
    let all = backfill(&world.state, assets, 365, false).await;
    let starts: Vec<_> = world
        .sources
        .calls()
        .iter()
        .map(|url| url.split("time_start=").nth(1).unwrap()[..10].to_owned())
        .collect();
    // Bitcoin twice, then Ether with the short length at once.
    assert_eq!(starts, ["2025-12-23", "2025-12-28", "2025-12-28"]);
    for backfill in &all[..2] {
        assert!(matches!(
            backfill.outcome,
            backfill::Outcome::Filled {
                added: 2,
                shortened_to: Some(360),
                ..
            }
        ));
    }

    // A second refusal is final, and a short past is not tried again.
    world.sources.answer("coinmarketcap", &[too_long]);
    for (days, calls) in [(365, 2), (90, 1)] {
        world.sources.calls.lock().unwrap().clear();
        let id = world
            .site
            .number("SELECT id FROM assets WHERE name = 'Ether'");
        let outcome = world.backfill(id.await, days).await;
        assert!(matches!(outcome, backfill::Outcome::Failed(_)));
        assert_eq!(world.sources.calls().len(), calls);
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_refusal_of_the_key_stops_the_requests_and_another_does_not(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    world.asset("Bitcoin", "crypto", "coinmarketcap", "1").await;
    world
        .asset("Ether", "crypto", "coinmarketcap", "1027")
        .await;
    let no_access = "Your plan does not support this endpoint, limited to others";
    for (status, code, message, calls) in [
        (401, 1001, "This API Key is invalid.", 1),
        (403, 1006, no_access, 1),
        (429, 1008, "Rate limit: limited to 50 requests", 1),
        (500, 500, "Oops", 2),
        (400, 400, "Invalid value for id", 2),
    ] {
        world.sources.calls.lock().unwrap().clear();
        let body = refusal(code, message);
        world
            .sources
            .answer("coinmarketcap", &[Some((status, &body))]);
        let assets = assets::held(&world.state.db).await.unwrap();
        for backfill in backfill(&world.state, assets, 365, false).await {
            let refused = backfill::Outcome::Failed(Problem::Refused {
                status,
                message: message.to_owned(),
            });
            assert_eq!(backfill.outcome, refused);
        }
        assert_eq!(world.sources.calls().len(), calls, "{message}");
    }
}

// --- Every evening ---

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_evening_record_can_be_done_again(db: PgPool) {
    let world = World::new(db, &[]).await;
    let id = world.asset("World", "etf", "manual", "").await;
    world.asset("Without price", "etf", "manual", "").await;
    let dollars = world.asset("Dollars", "stock", "manual", "").await;
    world
        .run(&format!(
            "UPDATE assets SET currency = 'USD' WHERE id = {dollars}"
        ))
        .await;
    world
        .run(&format!(
            "INSERT INTO holdings (account_id, asset_id, quantity, average_cost)
             SELECT id, {id}, 5, 10 FROM accounts WHERE name IN ('Savings', 'Closed')"
        ))
        .await;
    let db = &world.state.db;
    let now = world.state.now().timestamp();
    let today = world.state.today();
    let record = async |price| {
        for id in [id, dollars] {
            assets::type_price(db, id, price, now).await.unwrap();
        }
        let report = evening::record_daily_prices(db, today).await.unwrap();
        assert_eq!(report.saved, ["Dollars", "World"]);
        assert_eq!(report.without_price, ["Without price"]);
        world
            .site
            .text(
                "SELECT string_agg(concat_ws(' ', a.name, d.quantity::float8, d.value_eur), ', '
                     ORDER BY a.name) FROM daily_prices d JOIN assets a ON a.id = d.asset_id",
            )
            .await
    };
    // The closed account does not count. Without a rate, the value in euros is unknown.
    assert_eq!(record(dec!(12)).await, "Dollars 2, World 7 84.00");
    world.update(UpdateCategory::ExchangeRates).await;
    assert_eq!(record(dec!(13)).await, "Dollars 2 23.96, World 7 91.00");

    let snapshots = evening::take_snapshots(db, today).await.unwrap();
    let values =
        |snapshot: &AccountSnapshot| (snapshot.value_eur, snapshot.gain_eur, snapshot.is_complete);
    // 2 x 13 euros, 2 x 13 dollars, and an asset without a price.
    let mut found: Vec<_> = snapshots.iter().map(values).collect();
    found.sort();
    assert_eq!(found[1].0, dec!(49.96));
    assert!(!found[1].2);
    assert_eq!(found[0], (dec!(0), None, true));
    evening::take_snapshots(db, today).await.unwrap();
    let count = world.site.number("SELECT count(*) FROM snapshots").await;
    assert_eq!(count, 2);
}

// --- Silent sources ---

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_source_silent_for_a_day_opens_one_incident(db: PgPool) {
    let world = World::new(db, &[]).await;
    assert_eq!(world.incidents().await, "");
    // Never a success: counted from the first try. An update that never ended is only a try.
    world
        .logged_run("crypto", "2026-12-22T10:00:00Z", 0, 2)
        .await;
    world
        .run(
            "INSERT INTO price_update_runs (category, started_by, started_at)
             VALUES ('funds', 'schedule', '2026-12-22T12:00:00Z')",
        )
        .await;
    // One wrong identifier among others, and an update without news: both are successes.
    world
        .logged_run("stocks", "2026-12-23T08:00:00Z", 1, 1)
        .await;
    world
        .logged_run("exchange_rates", "2026-12-23T08:00:00Z", 0, 0)
        .await;
    assert_eq!(world.incidents().await, "crypto open");
    assert_eq!(world.incidents().await, "crypto open");
    world
        .logged_run("crypto", "2026-12-23T10:50:00Z", 1, 0)
        .await;
    assert_eq!(world.incidents().await, "crypto closed");
    assert_eq!(world.incidents().await, "crypto closed");
}

// --- Button ---

async fn message(browser: &mut common::Browser) -> String {
    let page = browser.get("/wealth").await;
    let page = plain(&page.body);
    let start = page
        .find("Prices refreshed")
        .or(page.find("The prices have"));
    page[start.unwrap()..].chars().take(330).collect()
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_button_updates_every_price_once_a_minute(db: PgPool) {
    let world = World::new(db, &BOTH_ON).await;
    let bitcoin = world.asset("Bitcoin", "crypto", "coinmarketcap", "1").await;
    world.asset("World", "etf", "yahoo", "WORLD.PA").await;
    for symbol in ["96", "97", "98", "99"] {
        let name = format!("Lost {symbol}");
        world.asset(&name, "crypto", "coinmarketcap", symbol).await;
    }
    let mut browser = world.site.logged_in(2).await;
    let page = browser.get("/wealth").await.body;
    assert!(page.contains("id=\"refresh-prices\""));
    assert!(page.contains("Prices are updated automatically (crypto every 10 min"));

    let answer = browser.post_from("/wealth", "/wealth/refresh", &[]).await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER);
    assert_eq!(answer.location(), "/wealth");
    let text = message(&mut browser).await;
    let expected = "Prices refreshed: 2 updated, 4 failed. \
         Lost 96: identifier unknown at the source: 96; \
         Lost 97: identifier unknown at the source: 97; \
         Lost 98: identifier unknown at the source: 98; \u{2026}";
    assert!(text.starts_with(expected), "{text}");
    assert_eq!(world.price(bitcoin).await, Some(dec!(84123.456789)));
    // Not the central bank.
    assert_eq!(world.sources.calls().len(), 2);

    // For the whole household.
    let mut other = world.site.logged_in(1).await;
    let answer = other.htmx("/wealth", "/wealth/refresh", &[]).await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT);
    assert_eq!(answer.headers["hx-refresh"], "true");
    let text = message(&mut other).await;
    assert!(text.starts_with("The prices have just been refreshed: try again in 60 s."));
    assert_eq!(world.sources.calls().len(), 2);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_page_says_what_is_automatic(db: PgPool) {
    for (settings, sentence) in [
        (&BOTH_ON[..1], "Crypto prices are updated automatically"),
        (
            &BOTH_ON[1..],
            "Prices are updated automatically (stocks every",
        ),
        (&[], "Assets with a price typed by hand"),
    ] {
        let site = Site::with(db.clone(), settings, web::all_routes());
        if db::settings::load(&db).await.unwrap().setup_done {
            // The household exists since the first turn.
        } else {
            site.create_household().await;
        }
        let page = site.logged_in(1).await.get("/wealth").await.body;
        assert!(page.contains(sentence), "{sentence}");
        assert_eq!(page.contains("refresh-prices"), !settings.is_empty());
    }
}

#[test]
fn the_wait_and_the_reasons_are_written_in_both_languages() {
    let refused = |status, message: &str| Problem::Refused {
        status,
        message: message.to_owned(),
    };
    for (problem, english, french) in [
        (
            refused(429, "Slow down"),
            "refused by the source (HTTP 429, Slow down)",
            "refus de la source (HTTP 429, Slow down)",
        ),
        (
            refused(200, "Slow down"),
            "refused by the source (Slow down)",
            "refus de la source (Slow down)",
        ),
        (
            Problem::NoPrice {
                symbol: "X".to_owned(),
            },
            "no price for X",
            "pas de cours pour X",
        ),
    ] {
        assert_eq!(problem.text(Lang::En), english);
        assert_eq!(problem.text(Lang::Fr), french);
    }
    let long = refused(500, &"x".repeat(5000)).text(Lang::En);
    assert!(long.chars().count() < 300);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_wait_is_rounded_up_and_the_log_is_purged(db: PgPool) {
    let mut world = World::new(db, &[]).await;
    assert_eq!(update::button_wait(&world.state).await.unwrap(), 0);
    world
        .run(
            "INSERT INTO price_update_runs (category, started_by, started_at) VALUES
                 ('crypto', 'button', '2026-12-23T11:00:00Z'),
                 ('crypto', 'schedule', '2026-12-23T11:00:30Z'),
                 ('crypto', 'schedule', '2026-11-23T10:59:59Z')",
        )
        .await;
    for (now, wait) in [
        ("2026-12-23T11:00:00.5Z", 60),
        ("2026-12-23T11:00:59Z", 1),
        ("2026-12-23T11:01:00Z", 0),
        ("2026-12-23T12:00:00Z", 0),
    ] {
        world.state.fixed_now = Some(now.parse().unwrap());
        assert_eq!(update::button_wait(&world.state).await.unwrap(), wait);
    }
    assert_eq!(update::purge_log(&world.state).await.unwrap(), 1);
}

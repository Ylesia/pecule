#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Alerts and reminders, received by a mail server that exists only here.

mod common;

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use common::{ALL_ON, Site, config};
use pecule::{
    db,
    i18n::Lang,
    prices::incidents,
    reminders::{self, Report},
    state::AppState,
};
use sqlx::PgPool;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

/// Keeps what it receives, or refuses everything.
#[derive(Clone, Default)]
struct Inbox {
    mails: Arc<Mutex<Vec<String>>>,
    is_down: Arc<AtomicBool>,
}

impl Inbox {
    async fn listen(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        let inbox = self.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(inbox.clone().receive(stream));
            }
        });
        port
    }

    async fn receive(self, stream: TcpStream) {
        let mut stream = BufReader::new(stream);
        stream.write_all(b"220 test\r\n").await.unwrap();
        let mut line = String::new();
        loop {
            line.clear();
            if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let is_down = self.is_down.load(Ordering::Relaxed);
            let reply = match line.split_whitespace().next().unwrap_or_default() {
                "EHLO" => "250 test\r\n",
                "MAIL" if is_down => "451 try later\r\n",
                "DATA" => {
                    stream.write_all(b"354 go\r\n").await.unwrap();
                    let mut mail = String::new();
                    while !mail.ends_with("\r\n.\r\n") {
                        stream.read_line(&mut mail).await.unwrap();
                    }
                    self.mails.lock().unwrap().push(decoded(&mail));
                    "250 kept\r\n"
                }
                "QUIT" => "221 bye\r\n",
                _ => "250 ok\r\n",
            };
            if stream.write_all(reply.as_bytes()).await.is_err() {
                return;
            }
        }
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.mails.lock().unwrap())
    }
}

/// Undoes the "quoted-printable" writing of the body, enough to read it.
fn decoded(mail: &str) -> String {
    let mail = mail.replace("=\r\n", "");
    let mut bytes = Vec::new();
    let mut rest = mail.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .and_then(|code| std::str::from_utf8(code).ok());
        let code = code.and_then(|code| u8::from_str_radix(code, 16).ok());
        match code.filter(|_| *first == b'=') {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).replace("\r\n", "\n")
}

/// Site whose mails arrive in the inbox.
async fn world(db: PgPool) -> (Site, AppState, Inbox) {
    let site = Site::ready(db).await;
    let inbox = Inbox::default();
    let port = inbox.listen().await;
    let config = config(&[
        ("SMTP_HOST", "127.0.0.1"),
        ("SMTP_PORT", &port),
        ("SMTP_TLS", "none"),
        ("MAIL_ALERTS_TO", "a@example.com, b@example.com"),
        ("PECULE_URL", "https://pecule.example.com/"),
    ]);
    let state = AppState::new(config, site.db.clone());
    (site, state, inbox)
}

fn at(state: &mut AppState, time: &str) {
    state.fixed_now = Some(time.parse().unwrap());
}

async fn run(site: &Site, sql: &str) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&site.db)
        .await
        .unwrap();
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn one_mail_when_a_source_stops_and_one_when_it_is_back(db: PgPool) {
    let (site, mut state, inbox) = world(db).await;
    run(
        &site,
        "INSERT INTO price_update_runs (category, started_by, started_at, finished_at, updated_count, error_count, lines) VALUES
             ('crypto', 'schedule', '2026-12-21T08:00:00Z', '2026-12-21T08:00:05Z', 1, 0, '[]'),
             ('crypto', 'schedule', '2026-12-22T09:00:00Z', '2026-12-22T09:00:05Z', 0, 2,
              '[{\"name\": \"Secret coin\", \"result\": \"failed\", \"detail\": {\"code\": \"unreachable\"}},
                {\"name\": \"Other coin\", \"result\": \"failed\", \"detail\": {\"code\": \"unreachable\"}}]')",
    )
    .await;
    at(&mut state, "2026-12-22T07:00:00Z");
    incidents::check(&state).await.unwrap();
    assert!(inbox.take().is_empty());

    // The mail server is down at first: the alert leaves an hour later, once.
    inbox.is_down.store(true, Ordering::Relaxed);
    at(&mut state, "2026-12-22T09:05:00Z");
    incidents::check(&state).await.unwrap();
    assert!(inbox.take().is_empty());
    inbox.is_down.store(false, Ordering::Relaxed);
    incidents::check(&state).await.unwrap();
    incidents::check(&state).await.unwrap();
    let mails = inbox.take();
    assert_eq!(mails.len(), 1, "{mails:?}");
    let mail = &mails[0];
    for text in [
        "no new prices from \"Crypto\"",
        "To: a@example.com, b@example.com",
        "Last success: 21 Dec 2026 09:00",
        "Last failure: 22 Dec 2026 10:00\n  - the source does not answer\n\n",
    ] {
        assert!(mail.contains(text), "{text}: {mail}");
    }
    assert!(!mail.contains("coin"), "{mail}");

    // In French, once it works again.
    db::settings::save(&site.db, Lang::Fr, ALL_ON)
        .await
        .unwrap();
    run(
        &site,
        "INSERT INTO price_update_runs (category, started_by, started_at, finished_at, updated_count)
         VALUES ('crypto', 'schedule', '2026-12-22T10:00:00Z', '2026-12-22T10:00:05Z', 3)",
    )
    .await;
    at(&mut state, "2026-12-22T10:05:00Z");
    incidents::check(&state).await.unwrap();
    incidents::check(&state).await.unwrap();
    let mails = inbox.take();
    assert_eq!(mails.len(), 1, "{mails:?}");
    assert!(
        mails[0].contains("fonctionne \u{e0} nouveau"),
        "{}",
        mails[0]
    );
    assert!(
        mails[0].contains("Muette depuis : 21/12/2026 09:00"),
        "{}",
        mails[0]
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_silence_nobody_heard_of_has_no_happy_end(db: PgPool) {
    let (site, mut state, inbox) = world(db).await;
    run(
        &site,
        "INSERT INTO price_source_incidents (category, opened_at) VALUES ('crypto', '2026-12-20T08:00:00Z');
         INSERT INTO price_update_runs (category, started_by, started_at, finished_at, updated_count)
         VALUES ('crypto', 'schedule', '2026-12-22T10:00:00Z', '2026-12-22T10:00:05Z', 3)",
    )
    .await;
    at(&mut state, "2026-12-22T10:05:00Z");
    incidents::check(&state).await.unwrap();
    assert!(inbox.take().is_empty());
    let done = "SELECT count(*) FROM price_source_incidents WHERE recovery_sent";
    assert_eq!(site.number(done).await, 1);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_reminder_leaves_once_and_waits_for_the_mail_server(db: PgPool) {
    let (site, mut state, inbox) = world(db).await;
    let id = site
        .subscription("Music\n  Plus", "2026-01", 20, "yearly", "99.90")
        .await;
    site.subscription("Never", "2026-01", 20, "monthly", "5")
        .await;
    run(
        &site,
        &format!("UPDATE subscriptions SET reminder_days = 15 WHERE id = {id}"),
    )
    .await;
    let sent = |sent, failed| Report { sent, failed };

    at(&mut state, "2027-01-04T08:00:00+01:00");
    assert_eq!(reminders::send(&state).await.unwrap(), sent(0, 0));
    at(&mut state, "2027-01-05T08:00:00+01:00");
    inbox.is_down.store(true, Ordering::Relaxed);
    assert_eq!(reminders::send(&state).await.unwrap(), sent(0, 1));
    inbox.is_down.store(false, Ordering::Relaxed);
    assert_eq!(reminders::due_today(&state).await.unwrap().len(), 1);
    assert_eq!(reminders::send(&state).await.unwrap(), sent(1, 0));
    assert_eq!(reminders::send(&state).await.unwrap(), sent(0, 0));
    let mails = inbox.take();
    assert_eq!(mails.len(), 1);
    for text in [
        "Music Plus: payment on 20 Jan 2027",
        "Amount: \u{20ac}99.90 per year",
        "Next payment: 20 Jan 2027",
        "For: Partner1",
        &format!("https://pecule.example.com/budget/subscriptions/{id}\n"),
    ] {
        assert!(mails[0].contains(text), "{text}: {}", mails[0]);
    }

    // A deadline before the payment comes first, and has its own mail.
    run(
        &site,
        "UPDATE subscriptions SET decision_deadline = '2027-01-18' WHERE reminder_days > 0",
    )
    .await;
    assert_eq!(reminders::send(&state).await.unwrap(), sent(1, 0));
    assert!(inbox.take()[0].contains("Decide before: 18 Jan 2027"));

    // Without a mail server, nothing is marked as sent.
    run(&site, "UPDATE subscriptions SET last_reminder_on = NULL").await;
    let mut silent = AppState::new(config(&[]), site.db.clone());
    silent.fixed_now = state.fixed_now;
    assert_eq!(reminders::send(&silent).await.unwrap(), sent(0, 0));
    assert_eq!(reminders::send(&state).await.unwrap(), sent(1, 0));
}

mod mail_commands;
mod price_commands;

use std::{
    io::{IsTerminal, Write},
    net::SocketAddr,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, bail, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use jiff::civil::Date;
use lettre::message::Mailbox;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tower_sessions::ExpiredDeletion;
use tracing_subscriber::EnvFilter;

use crate::{
    agent::{self, server::AgentState},
    auth,
    config::{self, AgentConfig, Config},
    db::{
        self,
        budget::entries::{SyncReport, sync_month},
    },
    domain::wealth::kinds::UpdateCategory,
    export,
    format::read_month,
    state::AppState,
    web, worker,
};

#[derive(Parser)]
#[command(name = "pecule", version, about = "Self-hosted household finances")]
pub struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Update the database, then start the web server
    Serve,
    /// Update the database only
    Migrate,
    /// Create an administrator account and show its password once
    CreateAdmin { username: String },
    /// Give an account a new password, shown once, and log it out everywhere
    ResetPassword { username: String },
    /// Store the expected entries of a month, as its recurring entries say. The web server does it
    /// for the current month, every hour
    GenerateEntries {
        /// For example 2027-01. The current month without it
        #[arg(long, value_parser = parse_month)]
        month: Option<Date>,
    },
    /// Add an invented wealth, to try the application. Refused when there is already an account
    SeedDemo,
    /// Update the database, then do the work planned at fixed hours: prices, history, clean-up
    Worker,
    /// Ask the price sources for new prices and exchange rates now
    UpdatePrices {
        /// Everything without it
        #[arg(long, value_enum)]
        source: Option<Source>,
        /// Ask the sources, but write nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Store today's price of each asset held. The worker does it every evening
    DailyPrices,
    /// Store the value of each active account. The worker does it every evening
    Snapshot {
        /// For example 2026-12-31. Today without it. A past date gets the present values
        #[arg(long)]
        date: Option<Date>,
    },
    /// Fill the days without a price with the past prices of the sources
    BackfillPrices {
        /// Number of one asset, held or not. The assets held without it
        #[arg(long)]
        asset: Option<i64>,
        /// How many days back
        #[arg(long, default_value_t = 365, value_parser = clap::value_parser!(i32).range(1..=3650))]
        days: i32,
        /// Ask the sources, but write nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Forget the wrong passwords typed for an account, so that it can log in again at once
    UnlockLogin { username: String },
    /// Switch off the two-factor login of an account whose phone and recovery codes are lost
    ResetTwoFactor { username: String },
    /// Write all the data of the household in a ZIP archive
    Export {
        /// Folder that receives the archive. It must exist
        folder: PathBuf,
    },
    /// Send a mail, to check the settings of the mail server
    TestEmail {
        /// Address that receives it, instead of MAIL_ALERTS_TO. Can be repeated
        #[arg(long)]
        to: Vec<Mailbox>,
    },
    /// Send the subscription reminders of the day. The worker does it every morning
    SendReminders {
        /// Show the mails, but send nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Start the server that AI agents talk to. Optional: see docs/agent.md
    Mcp,
    /// Ask the running server whether it works (used by the container check)
    Healthcheck,
}

#[derive(Clone, Copy, ValueEnum)]
enum Source {
    Crypto,
    Stocks,
    Funds,
    ExchangeRates,
}

impl From<Source> for UpdateCategory {
    fn from(source: Source) -> Self {
        match source {
            Source::Crypto => Self::Crypto,
            Source::Stocks => Self::Stocks,
            Source::Funds => Self::Funds,
            Source::ExchangeRates => Self::ExchangeRates,
        }
    }
}

pub async fn run(cli: Cli) -> anyhow::Result<()> {
    let level = std::env::var("PECULE_LOG").unwrap_or_else(|_| "info".to_owned());
    // PostgreSQL says at each start that its tables already exist. At the finest level, the HTTP
    // client writes whole requests, with the key of the price source: "trace" leaves them out.
    let filter = format!("{level},sqlx::postgres::notice=warn,ureq=info,ureq_proto=info,rmcp=warn");
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_new(filter).context("PECULE_LOG is not valid")?)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .init();
    match cli.command {
        Command::Serve => serve().await,
        Command::Migrate => apply_agent_role(&migrated_db().await?).await,
        Command::CreateAdmin { username } => create_admin(username.trim()).await,
        Command::ResetPassword { username } => reset_password(username.trim()).await,
        Command::GenerateEntries { month } => generate_entries(month).await,
        Command::SeedDemo => seed_demo().await,
        Command::Worker => work().await,
        Command::UpdatePrices { source, dry_run } => {
            price_commands::update(source.map(Into::into), dry_run).await
        }
        Command::DailyPrices => price_commands::daily_prices().await,
        Command::Snapshot { date } => price_commands::snapshot(date).await,
        Command::BackfillPrices {
            asset,
            days,
            dry_run,
        } => price_commands::backfill(asset, days, dry_run).await,
        Command::UnlockLogin { username } => unlock_login(username.trim()).await,
        Command::ResetTwoFactor { username } => reset_two_factor(username.trim()).await,
        Command::Export { folder } => export(&folder).await,
        Command::TestEmail { to } => mail_commands::test(to).await,
        Command::SendReminders { dry_run } => mail_commands::send_reminders(dry_run).await,
        Command::Mcp => mcp().await,
        Command::Healthcheck => healthcheck().await,
    }
}

fn parse_month(text: &str) -> Result<Date, String> {
    read_month(text).ok_or_else(|| "expected a month such as 2027-01".to_owned())
}

async fn migrated_db() -> anyhow::Result<sqlx::PgPool> {
    let db = db::connect(&config::database_url()?)
        .await
        .context("cannot connect to the database")?;
    db::MIGRATIONS
        .run(&db)
        .await
        .context("cannot update the database")?;
    Ok(db)
}

/// The rights of the agents follow the version of the application, when their access is on.
async fn apply_agent_role(db: &sqlx::PgPool) -> anyhow::Result<()> {
    if let Some(password) = config::agent_db_password() {
        agent::role::apply(db, password.expose(), agent::role::ROLE)
            .await
            .context("cannot prepare the database role of the agents")?;
    }
    Ok(())
}

/// Its database role cannot update the database: the web server does it first.
async fn mcp() -> anyhow::Result<()> {
    let config = AgentConfig::from_env()?;
    let listen = config.listen;
    let db = sqlx::postgres::PgPoolOptions::new()
        .max_connections(agent::server::MAX_CONNECTIONS)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&config::database_url()?)
        .await
        .context("cannot connect to the database with the role of the agents")?;
    agent::role::check_rights(&db).await?;
    let app = agent::server::app(AgentState::new(config, db));
    listen_until_stopped(listen, app).await
}

async fn listen_until_stopped(listen: SocketAddr, app: axum::Router) -> anyhow::Result<()> {
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("cannot listen on {listen}"))?;
    tracing::info!(%listen, "ready");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(stop_signal())
    .await?;
    Ok(())
}

async fn serve() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let listen = config.listen;
    let state = AppState::new(config, migrated_db().await?);
    apply_agent_role(&state.db).await?;
    let settings = db::settings::load(&state.db).await?;
    if settings.setup_done {
        // For a household created before the budget existed.
        let mut tx = state.db.begin().await?;
        db::budget::categories::add_starters(&mut tx, settings.lang).await?;
        tx.commit().await?;
    } else {
        tracing::warn!(
            "first setup: open the site and enter this setup code: {}",
            web::setup_code(&state.config)
        );
    }
    tokio::spawn(hourly(state.clone()));
    let app = web::app(state, web::all_routes())?;
    listen_until_stopped(listen, app).await
}

/// What the server does by itself, at its start then every hour. A failure stops nothing else.
async fn hourly(state: AppState) {
    let mut every_hour = tokio::time::interval(Duration::from_secs(3600));
    loop {
        every_hour.tick().await;
        if let Err(error) = clean_up(&state).await {
            tracing::error!(error = format!("{error:#}"), "clean-up failed");
        }
        let month = state.today().first_of_month();
        if let Err(error) = store_expected_entries(&state.db, month).await {
            tracing::error!(error = format!("{error:#}"), "expected entries not stored");
        }
    }
}

/// Deletes the expired sessions and the old logins.
async fn clean_up(state: &AppState) -> anyhow::Result<()> {
    web::session_store(state)?.delete_expired().await?;
    db::login_attempts::delete_old(&state.db).await?;
    db::admin::logins::delete_old(&state.db).await?;
    Ok(())
}

async fn store_expected_entries(db: &sqlx::PgPool, month: Date) -> sqlx::Result<SyncReport> {
    let mut tx = db.begin().await?;
    let report = sync_month(&mut tx, month).await?;
    tx.commit().await?;
    Ok(report)
}

async fn work() -> anyhow::Result<()> {
    let state = command_state().await?;
    tokio::select! {
        () = worker::run(state) => {}
        () = stop_signal() => {}
    }
    Ok(())
}

async fn command_state() -> anyhow::Result<AppState> {
    Ok(AppState::new(Config::from_env()?, migrated_db().await?))
}

async fn generate_entries(month: Option<Date>) -> anyhow::Result<()> {
    let state = command_state().await?;
    let month = month.unwrap_or_else(|| state.today().first_of_month());
    let report = store_expected_entries(&state.db, month).await?;
    writeln!(
        std::io::stdout(),
        "{}: {} created, {} updated, {} deleted",
        month.strftime("%Y-%m"),
        report.created,
        report.updated,
        report.deleted
    )?;
    Ok(())
}

async fn seed_demo() -> anyhow::Result<()> {
    let db = migrated_db().await?;
    ensure!(
        db::settings::load(&db).await?.setup_done,
        "do the first setup in the browser before adding data"
    );
    ensure!(
        db::wealth::demo::add(&db).await?,
        "there is already an account or an asset: nothing was added"
    );
    writeln!(std::io::stdout(), "Invented accounts added.")?;
    Ok(())
}

async fn stop_signal() {
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "cannot listen for the stop signal");
                std::future::pending::<()>().await;
            }
        }
    };
    tokio::select! {
        () = terminate => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    tracing::info!("stopping");
}

async fn create_admin(username: &str) -> anyhow::Result<()> {
    ensure!(
        auth::is_valid_username(username),
        "a user name has letters, digits and @ . + - _ only"
    );
    let db = migrated_db().await?;
    ensure!(
        db::settings::load(&db).await?.setup_done,
        "do the first setup in the browser before adding accounts"
    );
    let password = auth::generate_password();
    let hash = auth::PasswordHashing::default()
        .hash(password.clone())
        .await?;
    if !db::users::create_admin(&db, username, &hash).await? {
        bail!("this user name already exists");
    }
    show_password(username, &password)
}

async fn reset_password(username: &str) -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let db = migrated_db().await?;
    let password = auth::generate_password();
    let hash = auth::PasswordHashing::default()
        .hash(password.clone())
        .await?;
    if !db::users::set_password(&db, username, &hash).await? {
        bail!("there is no account with this user name");
    }
    let account = web::account_key(&config.secret_key, username);
    db::login_attempts::forgive_account(&db, &account).await?;
    show_password(username, &password)
}

async fn unlock_login(username: &str) -> anyhow::Result<()> {
    let state = command_state().await?;
    let account = web::account_key(&state.config.secret_key, username);
    db::login_attempts::forgive_account(&state.db, &account).await?;
    writeln!(
        std::io::stdout(),
        "{username} can try again. An address that tried many accounts stays locked for 15 minutes."
    )?;
    Ok(())
}

async fn reset_two_factor(username: &str) -> anyhow::Result<()> {
    if !db::two_factor::remove_of(&migrated_db().await?, username).await? {
        bail!("there is no account with this user name, or its two-factor login is off");
    }
    writeln!(
        std::io::stdout(),
        "{username} can log in with the password alone, and switch it on again."
    )?;
    Ok(())
}

async fn export(folder: &Path) -> anyhow::Result<()> {
    let state = command_state().await?;
    ensure!(
        folder.is_dir(),
        "the folder {} does not exist",
        folder.display()
    );
    let lang = db::settings::load(&state.db).await?.lang;
    let archive = export::build(&state.db, lang, &state.now()).await?;
    let path = folder.join(export::file_name(state.today()));
    write_private(&path, &archive).with_context(|| format!("cannot write {}", path.display()))?;
    writeln!(
        std::io::stdout(),
        "{} written. It holds all the financial data of the household: keep it in a safe place.",
        path.display()
    )?;
    Ok(())
}

/// Only its owner can read the file.
fn write_private(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(content)
}

/// On the standard output, apart from the logs.
fn show_password(username: &str, password: &str) -> anyhow::Result<()> {
    writeln!(
        std::io::stdout(),
        "User name: {username}\nPassword:  {password}\nIt is shown only once."
    )?;
    Ok(())
}

async fn healthcheck() -> anyhow::Result<()> {
    let port = std::env::var("PECULE_LISTEN")
        .ok()
        .and_then(|listen| listen.parse::<SocketAddr>().ok())
        .map_or(8000, |listen| listen.port());
    let answer = tokio::time::timeout(Duration::from_secs(5), async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
        stream
            .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await?;
        anyhow::Ok(answer)
    })
    .await
    .context("no answer")??;
    ensure!(answer.starts_with("HTTP/1.1 200"), "the server is not well");
    Ok(())
}

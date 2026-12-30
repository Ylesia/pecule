use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use jiff::{Timestamp, ZonedDateTime, civil::Date};
use sqlx::PgPool;

use crate::{
    auth::PasswordHashing,
    config::Config,
    i18n::Lang,
    prices::{Internet, PriceSources},
};

/// Shared by every request.
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    pub passwords: PasswordHashing,
    pub prices: PriceSources,
    /// Last language read from the settings, for the error page shown when the database is down.
    last_lang_is_french: Arc<AtomicBool>,
    /// Set by the tests only: the time does not change under them.
    pub fixed_now: Option<Timestamp>,
}

impl AppState {
    pub fn new(config: Config, db: PgPool) -> Self {
        Self {
            prices: PriceSources::new(&config, Arc::new(Internet::default())),
            config: Arc::new(config),
            db,
            passwords: PasswordHashing::default(),
            last_lang_is_french: Arc::default(),
            fixed_now: None,
        }
    }

    /// In the time zone of the household.
    pub fn now(&self) -> ZonedDateTime {
        self.fixed_now
            .unwrap_or_else(Timestamp::now)
            .to_zoned_datetime(self.config.time_zone.clone())
    }

    pub fn today(&self) -> Date {
        self.now().date()
    }

    pub fn remember_lang(&self, lang: Lang) {
        self.last_lang_is_french
            .store(lang == Lang::Fr, Ordering::Relaxed);
    }

    pub fn last_lang(&self) -> Lang {
        if self.last_lang_is_french.load(Ordering::Relaxed) {
            Lang::Fr
        } else {
            Lang::En
        }
    }
}

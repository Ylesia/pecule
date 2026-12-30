-- Wealth: assets, accounts, what they hold, what was put in, prices, exchange rates, history.
-- Currencies are codes of three letters.

CREATE TABLE assets (
    id                BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name              TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 120),
    -- Empty when there is none, as for crypto.
    isin              TEXT NOT NULL DEFAULT '' CHECK (isin ~ '^([A-Z]{2}[A-Z0-9]{9}[0-9])?$'),
    -- What the price source calls it.
    symbol            TEXT NOT NULL DEFAULT '' CHECK (char_length(symbol) <= 30),
    kind              TEXT NOT NULL CHECK (kind IN ('stock', 'etf', 'fund', 'bond', 'crypto', 'other')),
    -- Of the price and of the average cost.
    currency          TEXT NOT NULL DEFAULT 'EUR' CHECK (currency ~ '^[A-Z]{3}$'),
    price_source      TEXT NOT NULL DEFAULT 'manual'
                      CHECK (price_source IN ('manual', 'coinmarketcap', 'yahoo')),
    asset_class       TEXT NOT NULL CHECK (asset_class IN ('stocks', 'bonds', 'money_market',
                      'real_estate', 'commodities', 'crypto', 'mixed', 'other')),
    region            TEXT NOT NULL CHECK (region IN ('france', 'europe', 'north_america', 'world',
                      'emerging', 'asia_pacific', 'other')),
    sector            TEXT NOT NULL DEFAULT '' CHECK (char_length(sector) <= 60),
    -- The price shown. It can come from elsewhere than price_source: one typed by hand.
    last_price        NUMERIC(20, 6) CHECK (last_price >= 0),
    last_price_at     TIMESTAMPTZ,
    last_price_source TEXT CHECK (last_price_source IN ('manual', 'coinmarketcap', 'yahoo'))
);
CREATE UNIQUE INDEX assets_isin_idx ON assets (isin) WHERE isin <> '';

CREATE TABLE accounts (
    id            BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name          TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    kind          TEXT NOT NULL CHECK (kind IN ('pea', 'pea_pme', 'cto', 'life_insurance', 'per', 'pee',
                  'percol', 'crypto', 'savings_book', 'current_account', 'real_estate', 'other')),
    institution   TEXT NOT NULL DEFAULT '' CHECK (char_length(institution) <= 80),
    owner_id      BIGINT NOT NULL REFERENCES members (id),
    -- Of the balances and of the contributions. Holdings follow their asset.
    currency      TEXT NOT NULL DEFAULT 'EUR' CHECK (currency ~ '^[A-Z]{3}$'),
    -- What it holds, valued with the prices, or a value typed by hand from time to time.
    tracking_mode TEXT NOT NULL DEFAULT 'holdings'
                  CHECK (tracking_mode IN ('holdings', 'manual_balance')),
    -- A closed account leaves the pages and the totals; its history stays.
    is_active     BOOLEAN NOT NULL DEFAULT TRUE,
    sort_order    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX accounts_owner_idx ON accounts (owner_id);

CREATE TABLE holdings (
    id           BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    account_id   BIGINT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    asset_id     BIGINT NOT NULL REFERENCES assets (id),
    quantity     NUMERIC(20, 8) NOT NULL CHECK (quantity > 0),
    -- Zero for shares received for free.
    average_cost NUMERIC(20, 6) NOT NULL CHECK (average_cost >= 0),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT holdings_one_per_asset UNIQUE (account_id, asset_id)
);
CREATE INDEX holdings_asset_idx ON holdings (asset_id);

CREATE TABLE manual_balances (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    account_id BIGINT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    date       DATE NOT NULL,
    -- Can be negative: an overdrawn current account.
    value      NUMERIC(14, 2) NOT NULL,
    note       TEXT NOT NULL DEFAULT '' CHECK (char_length(note) <= 200),
    created_by BIGINT REFERENCES users (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT manual_balances_one_per_day UNIQUE (account_id, date)
);

-- Money put in an account, or taken back. It never changes a quantity, a cost or a total.
CREATE TABLE contributions (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    -- An account that has some is made inactive, never deleted.
    account_id BIGINT NOT NULL REFERENCES accounts (id),
    date       DATE NOT NULL,
    amount     NUMERIC(14, 2) NOT NULL,
    -- 'opening_amount': known balance at a date, counted as put in that day.
    kind       TEXT NOT NULL DEFAULT 'contribution'
               CHECK (kind IN ('contribution', 'withdrawal', 'opening_amount')),
    label      TEXT NOT NULL DEFAULT '' CHECK (char_length(label) <= 200),
    created_by BIGINT REFERENCES users (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT contributions_sign_follows_kind
        CHECK (CASE kind WHEN 'withdrawal' THEN amount < 0 ELSE amount > 0 END)
);
CREATE INDEX contributions_account_idx ON contributions (account_id, date);
CREATE UNIQUE INDEX contributions_one_opening_amount ON contributions (account_id)
    WHERE kind = 'opening_amount';

-- Every price received or typed, with the time given by its source.
CREATE TABLE prices (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    asset_id   BIGINT NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    priced_at  TIMESTAMPTZ NOT NULL,
    price      NUMERIC(20, 6) NOT NULL CHECK (price >= 0),
    source     TEXT NOT NULL CHECK (source IN ('manual', 'coinmarketcap', 'yahoo')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT prices_once_per_time_and_source UNIQUE (asset_id, priced_at, source)
);

-- One point per day and per asset held, for the curves.
CREATE TABLE daily_prices (
    asset_id  BIGINT NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    date      DATE NOT NULL,
    price     NUMERIC(20, 6) NOT NULL CHECK (price >= 0),
    -- Of the asset on that day.
    currency  TEXT NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    -- Unknown for the days fetched afterwards.
    quantity  NUMERIC(20, 8),
    -- Unknown without a quantity or without an exchange rate.
    value_eur NUMERIC(14, 2),
    source    TEXT NOT NULL CHECK (source IN ('manual', 'coinmarketcap', 'yahoo')),
    priced_at TIMESTAMPTZ,
    PRIMARY KEY (asset_id, date)
);

-- Units of a currency for one euro.
CREATE TABLE exchange_rates (
    currency TEXT NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    date     DATE NOT NULL,
    rate     NUMERIC(14, 6) NOT NULL CHECK (rate > 0),
    -- European Central Bank, or typed in the administration.
    source   TEXT NOT NULL DEFAULT 'ecb' CHECK (source IN ('ecb', 'manual')),
    PRIMARY KEY (currency, date)
);

-- Value of each account, written every evening.
CREATE TABLE snapshots (
    -- Deleting an account would rewrite the past totals: it is made inactive.
    account_id          BIGINT NOT NULL REFERENCES accounts (id),
    date                DATE NOT NULL,
    value_eur           NUMERIC(14, 2) NOT NULL,
    -- Empty when the cost is unknown.
    unrealised_gain_eur NUMERIC(14, 2),
    -- False when a price or an exchange rate was missing.
    is_complete         BOOLEAN NOT NULL DEFAULT TRUE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, date)
);
CREATE INDEX snapshots_date_idx ON snapshots (date);

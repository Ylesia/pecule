-- Accounts, members, settings, sessions and login throttling.

CREATE TABLE users (
    id              BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    username        TEXT NOT NULL CHECK (char_length(username) BETWEEN 1 AND 150),
    password_hash   TEXT NOT NULL,
    is_admin        BOOLEAN NOT NULL DEFAULT FALSE,
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    -- Raised when the password changes: every open session of the account stops working.
    session_version INTEGER NOT NULL DEFAULT 1,
    last_login_at   TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_username_key ON users (lower(username));

CREATE TABLE members (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind       TEXT NOT NULL CHECK (kind IN ('partner', 'shared')),
    -- Empty for the shared member: its name comes from the language files.
    name       TEXT CHECK (char_length(name) BETWEEN 1 AND 50),
    user_id    BIGINT UNIQUE REFERENCES users (id) ON DELETE SET NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    CHECK (kind = 'shared' OR name IS NOT NULL),
    CHECK (kind = 'partner' OR user_id IS NULL)
);
CREATE UNIQUE INDEX members_name_key ON members (lower(name));
CREATE UNIQUE INDEX members_one_shared ON members (kind) WHERE kind = 'shared';

-- One row, always present.
CREATE TABLE settings (
    id                 BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    language           TEXT NOT NULL DEFAULT 'en' CHECK (language IN ('en', 'fr')),
    rental_enabled     BOOLEAN NOT NULL DEFAULT TRUE,
    income_tax_enabled BOOLEAN NOT NULL DEFAULT TRUE,
    loan_enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    setup_done         BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO settings DEFAULT VALUES;

-- Layout expected by tower-sessions-sqlx-store.
CREATE TABLE sessions (
    id          TEXT PRIMARY KEY NOT NULL,
    data        BYTEA NOT NULL,
    expiry_date TIMESTAMPTZ NOT NULL
);
CREATE INDEX sessions_expiry_date_idx ON sessions (expiry_date);

-- The typed user name is kept as a keyed hash: people sometimes type a password in that field.
CREATE TABLE login_attempts (
    id           BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    account_key  TEXT NOT NULL,
    address      TEXT NOT NULL,
    attempted_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX login_attempts_account_idx ON login_attempts (account_key, attempted_at);
CREATE INDEX login_attempts_address_idx ON login_attempts (address, attempted_at);
CREATE INDEX login_attempts_attempted_at_idx ON login_attempts (attempted_at);

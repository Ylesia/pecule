-- Administration: icons, log of the changes, log of the logins, mails already sent.

-- Icons sent by an administrator, drawn again by the program before being stored. In the
-- database, so that a backup holds them.
CREATE TABLE logos (
    -- SHA-256 of the content: the same picture is stored once.
    hash       TEXT PRIMARY KEY CHECK (hash ~ '^[0-9a-f]{64}$'),
    -- A PNG of 256 pixels at most.
    content    BYTEA NOT NULL CHECK (octet_length(content) BETWEEN 1 AND 400000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE accounts
    ADD COLUMN icon_choice TEXT NOT NULL DEFAULT 'auto' CHECK (icon_choice IN ('auto', 'pictogram', 'logo')),
    ADD COLUMN pictogram   TEXT CHECK (pictogram IN ('stock', 'etf', 'crypto', 'fund', 'bond', 'savings_book',
                           'euro_fund', 'real_estate', 'employee_savings', 'other')),
    ADD COLUMN logo_hash   TEXT REFERENCES logos (hash);
ALTER TABLE assets
    ADD COLUMN icon_choice TEXT NOT NULL DEFAULT 'auto' CHECK (icon_choice IN ('auto', 'pictogram', 'logo')),
    ADD COLUMN pictogram   TEXT CHECK (pictogram IN ('stock', 'etf', 'crypto', 'fund', 'bond', 'savings_book',
                           'euro_fund', 'real_estate', 'employee_savings', 'other')),
    ADD COLUMN logo_hash   TEXT REFERENCES logos (hash);
ALTER TABLE subscriptions
    ADD COLUMN icon_choice TEXT NOT NULL DEFAULT 'auto' CHECK (icon_choice IN ('auto', 'pictogram', 'logo')),
    ADD COLUMN pictogram   TEXT CHECK (pictogram IN ('stock', 'etf', 'crypto', 'fund', 'bond', 'savings_book',
                           'euro_fund', 'real_estate', 'employee_savings', 'other')),
    ADD COLUMN logo_hash   TEXT REFERENCES logos (hash);

-- Drawing of each kind of account and asset, when nothing else is chosen.
CREATE TABLE default_icons (
    kind      TEXT PRIMARY KEY,
    pictogram TEXT NOT NULL CHECK (pictogram IN ('stock', 'etf', 'crypto', 'fund', 'bond', 'savings_book',
              'euro_fund', 'real_estate', 'employee_savings', 'other'))
);
INSERT INTO default_icons (kind, pictogram) VALUES
    ('asset.stock', 'stock'),
    ('asset.etf', 'etf'),
    ('asset.fund', 'fund'),
    ('asset.bond', 'bond'),
    ('asset.crypto', 'crypto'),
    ('asset.other', 'other'),
    ('account.pea', 'fund'),
    ('account.pea_pme', 'fund'),
    ('account.cto', 'fund'),
    ('account.life_insurance', 'euro_fund'),
    ('account.per', 'employee_savings'),
    ('account.pee', 'employee_savings'),
    ('account.percol', 'employee_savings'),
    ('account.crypto', 'crypto'),
    ('account.savings_book', 'savings_book'),
    ('account.current_account', 'savings_book'),
    ('account.real_estate', 'real_estate'),
    ('account.other', 'other');

-- What was done in the administration pages. Never a value, only the names of the fields.
CREATE TABLE admin_changes (
    id          BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    changed_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id     BIGINT REFERENCES users (id) ON DELETE SET NULL,
    action      TEXT NOT NULL CHECK (action IN ('created', 'changed', 'deleted', 'restored', 'reset',
                'copied', 'unlocked', 'exported')),
    -- Page of the administration.
    subject     TEXT NOT NULL,
    -- Name of the row at that moment: it can be renamed or deleted afterwards.
    object_name TEXT NOT NULL DEFAULT '',
    fields      TEXT[] NOT NULL DEFAULT '{}',
    -- Rows deleted or copied together.
    row_count   INTEGER
);
CREATE INDEX admin_changes_changed_at_idx ON admin_changes (changed_at DESC);

-- Logins, right or wrong. The name typed is not kept when no account has it: people sometimes
-- type a password in that field.
CREATE TABLE login_log (
    id           BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    attempted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id      BIGINT REFERENCES users (id) ON DELETE CASCADE,
    address      TEXT NOT NULL,
    outcome      TEXT NOT NULL CHECK (outcome IN ('accepted', 'wrong', 'blocked'))
);
CREATE INDEX login_log_attempted_at_idx ON login_log (attempted_at DESC);

-- One mail when a source of prices stays silent, one when it works again.
ALTER TABLE price_source_incidents
    ADD COLUMN alert_sent    BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN recovery_sent BOOLEAN NOT NULL DEFAULT FALSE;
-- Those already over: nobody was waiting for a mail about them.
UPDATE price_source_incidents SET alert_sent = TRUE, recovery_sent = TRUE WHERE recovered_at IS NOT NULL;

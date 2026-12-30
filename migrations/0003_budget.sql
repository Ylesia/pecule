-- Budget: categories, recurring entries, subscriptions, entries. A month is its first day.

CREATE TABLE category_groups (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE CHECK (char_length(name) BETWEEN 1 AND 60),
    color      TEXT NOT NULL CHECK (color ~ '^#[0-9a-fA-F]{6}$'),
    -- Main part of the year page where the group shows.
    section    TEXT NOT NULL DEFAULT 'everyday'
               CHECK (section IN ('income', 'real_estate', 'taxes', 'savings', 'everyday')),
    sort_order INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE categories (
    id             BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name           TEXT NOT NULL UNIQUE CHECK (char_length(name) BETWEEN 1 AND 80),
    direction      TEXT NOT NULL CHECK (direction IN ('credit', 'debit')),
    kind           TEXT NOT NULL CHECK (kind IN ('income', 'expense', 'tax', 'savings', 'financing')),
    is_fixed_cost  BOOLEAN NOT NULL DEFAULT FALSE,
    -- Paid elsewhere than on the current account: left out of its balance.
    is_off_account BOOLEAN NOT NULL DEFAULT FALSE,
    group_id       BIGINT NOT NULL REFERENCES category_groups (id),
    sort_order     INTEGER NOT NULL DEFAULT 0,
    -- An archived category is no longer proposed; its entries stay.
    is_active      BOOLEAN NOT NULL DEFAULT TRUE
);
CREATE INDEX categories_group_idx ON categories (group_id);

CREATE TABLE recurring_entries (
    id          BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    category_id BIGINT NOT NULL REFERENCES categories (id),
    amount      NUMERIC(14, 2) NOT NULL CHECK (amount <> 0),
    member_id   BIGINT NOT NULL REFERENCES members (id),
    note        TEXT NOT NULL DEFAULT '' CHECK (char_length(note) <= 200),
    frequency   TEXT NOT NULL CHECK (frequency IN ('monthly', 'quarterly', 'half_yearly', 'yearly')),
    start_month DATE NOT NULL CHECK (EXTRACT(DAY FROM start_month) = 1),
    -- Included.
    end_month   DATE CHECK (EXTRACT(DAY FROM end_month) = 1),
    is_active   BOOLEAN NOT NULL DEFAULT TRUE,
    CHECK (end_month >= start_month)
);
CREATE INDEX recurring_entries_category_idx ON recurring_entries (category_id);

-- What a subscription adds to its recurring entry, which alone holds the amount and the dates.
CREATE TABLE subscriptions (
    id                 BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    recurring_entry_id BIGINT NOT NULL UNIQUE REFERENCES recurring_entries (id) ON DELETE CASCADE,
    name               TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    -- In a shorter month: its last day.
    day_of_month       SMALLINT NOT NULL CHECK (day_of_month BETWEEN 1 AND 31),
    decision_deadline  DATE,
    reminder_days      SMALLINT NOT NULL DEFAULT 0 CHECK (reminder_days IN (0, 3, 7, 15, 30)),
    -- Date the last mail was about: never two mails for the same one.
    last_reminder_on   DATE,
    note               TEXT NOT NULL DEFAULT '' CHECK (char_length(note) <= 200)
);

CREATE TABLE budget_entries (
    id                 BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    month              DATE NOT NULL CHECK (EXTRACT(DAY FROM month) = 1),
    status             TEXT NOT NULL CHECK (status IN ('expected', 'actual', 'skipped')),
    -- Where the entry first came from. Never changes.
    source             TEXT NOT NULL CHECK (source IN ('manual', 'recurring', 'import')),
    -- Deleting a recurring entry never deletes an entry: it only loses its link.
    recurring_entry_id BIGINT REFERENCES recurring_entries (id) ON DELETE SET NULL,
    category_id        BIGINT NOT NULL REFERENCES categories (id),
    amount             NUMERIC(14, 2) NOT NULL CHECK (amount <> 0),
    member_id          BIGINT NOT NULL REFERENCES members (id),
    note               TEXT NOT NULL DEFAULT '' CHECK (char_length(note) <= 200),
    created_by         BIGINT REFERENCES users (id) ON DELETE SET NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- The database itself refuses a duplicate, even when two pages act together.
    CONSTRAINT budget_entries_one_per_recurring_month UNIQUE (recurring_entry_id, month)
);
CREATE INDEX budget_entries_month_idx ON budget_entries (month);
CREATE INDEX budget_entries_category_idx ON budget_entries (category_id);

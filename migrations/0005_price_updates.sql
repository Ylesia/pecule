-- Automatic prices: what each update did, and the sources that stay silent.

CREATE TABLE price_update_runs (
    id            BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    category      TEXT NOT NULL CHECK (category IN ('crypto', 'stocks', 'funds', 'exchange_rates')),
    started_by    TEXT NOT NULL CHECK (started_by IN ('schedule', 'button', 'command')),
    started_at    TIMESTAMPTZ NOT NULL,
    -- Empty while it runs, or when the program stopped before the end.
    finished_at   TIMESTAMPTZ,
    updated_count INTEGER NOT NULL DEFAULT 0,
    skipped_count INTEGER NOT NULL DEFAULT 0,
    error_count   INTEGER NOT NULL DEFAULT 0,
    -- One element per asset or currency: its name, and a code that the pages turn into a sentence.
    lines         JSONB NOT NULL DEFAULT '[]'
);
CREATE INDEX price_update_runs_started_idx ON price_update_runs (started_at);

CREATE TABLE price_source_incidents (
    id              BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    category        TEXT NOT NULL CHECK (category IN ('crypto', 'stocks', 'funds', 'exchange_rates')),
    opened_at       TIMESTAMPTZ NOT NULL,
    last_success_at TIMESTAMPTZ,
    recovered_at    TIMESTAMPTZ
);
CREATE UNIQUE INDEX price_source_incidents_one_open ON price_source_incidents (category)
    WHERE recovered_at IS NULL;

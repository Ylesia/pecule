-- Second factor of the login, optional, one per account.

CREATE TABLE two_factor (
    user_id      BIGINT PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    -- Half of the secret: the other half is the secret key of the server, never in the database.
    salt         BYTEA NOT NULL CHECK (octet_length(salt) = 16),
    started_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Empty until a first code proves that the phone knows the secret.
    confirmed_at TIMESTAMPTZ,
    -- Period of the last code accepted: a code works once.
    last_step    BIGINT NOT NULL DEFAULT 0
);

CREATE TABLE recovery_codes (
    id        BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id   BIGINT NOT NULL REFERENCES two_factor (user_id) ON DELETE CASCADE,
    code_hash BYTEA NOT NULL CHECK (octet_length(code_hash) = 32),
    used_at   TIMESTAMPTZ,
    UNIQUE (user_id, code_hash)
);

-- A wrong code is counted apart from a wrong password, with a lower limit for one account.
ALTER TABLE login_attempts ADD COLUMN is_code BOOLEAN NOT NULL DEFAULT FALSE;

ALTER TABLE login_log DROP CONSTRAINT login_log_outcome_check;
ALTER TABLE login_log ADD CONSTRAINT login_log_outcome_check
    CHECK (outcome IN ('accepted', 'wrong', 'wrong_code', 'blocked'));

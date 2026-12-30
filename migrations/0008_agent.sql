-- Access for AI agents: their tokens, the log of their calls, and the changes they propose.
-- The agent server has its own PostgreSQL role, which cannot write anywhere else.

-- One token per agent, so that one can be cut off alone.
CREATE TABLE agent_tokens (
    id             BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name           TEXT NOT NULL UNIQUE CHECK (char_length(name) BETWEEN 1 AND 60),
    -- SHA-256 of the token: the token itself is never stored.
    hash           TEXT NOT NULL UNIQUE CHECK (hash ~ '^[0-9a-f]{64}$'),
    -- Its first characters, to recognise it. They open nothing.
    prefix         TEXT NOT NULL CHECK (char_length(prefix) = 12),
    is_active      BOOLEAN NOT NULL DEFAULT TRUE,
    -- Last day when it works. NULL: no end.
    expires_on     DATE,
    can_read_admin BOOLEAN NOT NULL DEFAULT TRUE,
    can_propose    BOOLEAN NOT NULL DEFAULT TRUE,
    created_by     BIGINT REFERENCES users (id) ON DELETE SET NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX agent_tokens_prefix_idx ON agent_tokens (prefix);

-- Who asked what, and when. Never the answer.
CREATE TABLE agent_calls (
    id          BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    token_id    BIGINT REFERENCES agent_tokens (id) ON DELETE SET NULL,
    -- Copied: the call keeps its author when the token is deleted.
    agent_name  TEXT NOT NULL CHECK (char_length(agent_name) <= 60),
    tool        TEXT NOT NULL CHECK (char_length(tool) <= 60),
    parameters  TEXT NOT NULL CHECK (char_length(parameters) <= 2000),
    called_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    succeeded   BOOLEAN NOT NULL
);
CREATE INDEX agent_calls_called_at_idx ON agent_calls (called_at DESC);
CREATE INDEX agent_calls_token_idx ON agent_calls (token_id, called_at DESC);

-- An addition or a change. Nothing happens until an administrator approves it, and every check
-- is then done again. The limits are here too: the role of the agents writes in this table.
CREATE TABLE agent_proposals (
    id            BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    token_id      BIGINT REFERENCES agent_tokens (id) ON DELETE SET NULL,
    agent_name    TEXT NOT NULL CHECK (char_length(agent_name) <= 60),
    form          TEXT NOT NULL CHECK (char_length(form) <= 30),
    -- What to change, as in the address of its page. NULL for an addition.
    object_key    TEXT CHECK (char_length(object_key) <= 100),
    -- One text per field: "45.9", "2026-12", "true", or the number of a choice.
    proposed      JSONB NOT NULL
                  CHECK (jsonb_typeof(proposed) = 'object' AND char_length(proposed::text) <= 20000),
    -- The same fields when the agent looked at them.
    before        JSONB NOT NULL DEFAULT '{}'
                  CHECK (jsonb_typeof(before) = 'object' AND char_length(before::text) <= 40000),
    reason        TEXT NOT NULL DEFAULT '' CHECK (char_length(reason) <= 500),
    -- The action in words: it can still be read when the object is gone.
    summary       TEXT NOT NULL CHECK (char_length(summary) <= 300),
    status        TEXT NOT NULL DEFAULT 'waiting' CHECK (status IN ('waiting', 'approved')),
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    processed_by  BIGINT REFERENCES users (id) ON DELETE SET NULL,
    processed_at  TIMESTAMPTZ,
    -- What was added or changed.
    result_key    TEXT,
    CHECK ((status = 'approved') = (processed_at IS NOT NULL))
);
CREATE INDEX agent_proposals_waiting_idx ON agent_proposals (token_id) WHERE status = 'waiting';

ALTER TABLE admin_changes DROP CONSTRAINT admin_changes_action_check;
ALTER TABLE admin_changes ADD CONSTRAINT admin_changes_action_check
    CHECK (action IN ('created', 'changed', 'deleted', 'restored', 'reset', 'copied', 'unlocked',
           'exported', 'approved'));

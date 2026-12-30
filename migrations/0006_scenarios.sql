-- Simulations saved in the rental, income tax and loan modules. Only what was typed is kept:
-- the results are calculated again each time, with the tax parameters of the day.

CREATE TABLE scenarios (
    id             BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    module         TEXT NOT NULL CHECK (module IN ('rental', 'income_tax', 'loan')),
    name           TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    notes          TEXT NOT NULL DEFAULT '',
    -- One text per field of the form: "3.6" gives back exactly 3.6, a JSON number may not.
    inputs         JSONB NOT NULL CHECK (jsonb_typeof(inputs) = 'object'),
    -- Format of the inputs. It grows when a field changes its name or its meaning.
    inputs_version SMALLINT NOT NULL DEFAULT 1 CHECK (inputs_version >= 1),
    created_by     BIGINT REFERENCES users (id) ON DELETE SET NULL,
    updated_by     BIGINT REFERENCES users (id) ON DELETE SET NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- Lists show the last changed first.
CREATE INDEX scenarios_module_idx ON scenarios (module, updated_at DESC);

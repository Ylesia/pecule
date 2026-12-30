-- The lists of the administration start with the latest day of every asset together. Without
-- these, PostgreSQL sorts the whole history to show one page of it.
CREATE INDEX daily_prices_date_idx ON daily_prices (date);
CREATE INDEX prices_priced_at_idx ON prices (priced_at);

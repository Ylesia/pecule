-- Ten years of invented data for two people, to measure the pages. Run it on a throwaway
-- database that already has the accounts of `pecule seed-demo`:
--   docker compose exec -T db psql -U pecule <throwaway database> < tools/dev/large-data.sql
BEGIN;
SELECT setseed(0.5);

INSERT INTO assets (name, kind, currency, asset_class, region, last_price, last_price_at, last_price_source)
SELECT 'Asset ' || i, 'stock', CASE WHEN i % 5 = 0 THEN 'USD' ELSE 'EUR' END, 'stocks', 'world',
       50 + i, now(), 'manual'
FROM generate_series(1, 54) i;
INSERT INTO accounts (name, kind, institution, owner_id, tracking_mode)
SELECT 'Account ' || i, 'cto', 'Example Bank', (SELECT id FROM members ORDER BY id LIMIT 1 OFFSET i % 3),
       CASE WHEN i % 4 = 0 THEN 'manual_balance' ELSE 'holdings' END
FROM generate_series(1, 13) i;
INSERT INTO holdings (account_id, asset_id, quantity, average_cost)
SELECT a.id, s.id, 1 + (a.id * s.id) % 40, 45
FROM accounts a JOIN assets s ON (a.id + s.id) % 6 = 0
WHERE a.tracking_mode = 'holdings' AND a.name LIKE 'Account %'
ON CONFLICT DO NOTHING;
INSERT INTO manual_balances (account_id, date, value)
SELECT a.id, m::date, 1000 + 10 * extract(epoch FROM m) / 2600000
FROM accounts a, generate_series(now() - interval '10 years', now(), interval '1 month') m
WHERE a.tracking_mode = 'manual_balance' ON CONFLICT DO NOTHING;
INSERT INTO contributions (account_id, date, amount, kind)
SELECT a.id, m::date, 100, 'contribution'
FROM accounts a, generate_series(now() - interval '10 years', now(), interval '1 month') m;
INSERT INTO daily_prices (asset_id, date, price, currency, quantity, value_eur, source)
SELECT s.id, d::date, 50 + 20 * random(), s.currency, 10, 600, 'manual'
FROM assets s, generate_series(now() - interval '10 years', now() - interval '1 day', interval '1 day') d
ON CONFLICT DO NOTHING;
INSERT INTO snapshots (account_id, date, value_eur, unrealised_gain_eur)
SELECT a.id, d::date, 1000 + 500 * random(), 100
FROM accounts a, generate_series(now() - interval '10 years', now() - interval '1 day', interval '1 day') d
ON CONFLICT DO NOTHING;
INSERT INTO prices (asset_id, priced_at, price, source)
SELECT s.id, t, 60, 'yahoo'
FROM assets s, generate_series(now() - interval '60 days', now(), interval '20 minutes') t
WHERE s.id % 2 = 0;
INSERT INTO exchange_rates (currency, date, rate)
SELECT 'USD', d::date, 1.1 FROM generate_series(now() - interval '10 years', now(), interval '1 day') d
ON CONFLICT DO NOTHING;

-- 45 recurring entries, 30 of them subscriptions, and 60 entries a month.
INSERT INTO recurring_entries (category_id, amount, member_id, note, frequency, start_month)
SELECT (SELECT id FROM categories WHERE direction = 'debit' ORDER BY id LIMIT 1 OFFSET i % 20),
       5 + i, (SELECT id FROM members ORDER BY id LIMIT 1 OFFSET i % 3), 'Recurring ' || i,
       (ARRAY['monthly', 'quarterly', 'yearly'])[1 + i % 3], '2017-01-01'
FROM generate_series(1, 45) i;
INSERT INTO subscriptions (recurring_entry_id, name, day_of_month)
SELECT id, 'Subscription ' || id, 1 + id % 28 FROM recurring_entries WHERE note LIKE 'Recurring%'
ORDER BY id LIMIT 30;
INSERT INTO budget_entries (month, status, source, category_id, amount, member_id, note)
SELECT date_trunc('month', m)::date, 'actual', 'manual',
       (SELECT id FROM categories ORDER BY id LIMIT 1 OFFSET (i * 7) % 28),
       round((10 + 90 * random())::numeric, 2),
       (SELECT id FROM members ORDER BY id LIMIT 1 OFFSET i % 3), 'Entry ' || i
FROM generate_series(now() - interval '10 years', now(), interval '1 month') m,
     generate_series(1, 60) i;

INSERT INTO scenarios (module, name, notes, inputs, inputs_version, created_by, updated_by)
SELECT s.module, s.name || ' ' || i, s.notes, s.inputs, s.inputs_version, s.created_by, s.updated_by
FROM scenarios s, generate_series(1, 40) i;
INSERT INTO admin_changes (user_id, action, subject, object_name)
SELECT (SELECT min(id) FROM users), 'changed', 'assets', 'Asset' FROM generate_series(1, 20000);
INSERT INTO agent_calls (agent_name, tool, parameters, called_at, duration_ms, succeeded)
SELECT 'Assistant', 'wealth', '{}', now() - i * interval '1 minute', 5, TRUE
FROM generate_series(1, 50000) i;
COMMIT;
ANALYZE;

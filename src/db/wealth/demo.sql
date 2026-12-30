-- Invented wealth, to try the application. The symbols are real, so that the automatic prices can
-- be tried too; quantities and amounts are made up. Dates count back from today.

-- Compiling these queries takes longer than running them.
SET LOCAL jit = off;

INSERT INTO assets (name, isin, symbol, kind, currency, price_source, asset_class, region, last_price, last_price_at, last_price_source)
VALUES ('World ETF',    '', 'CW8.PA', 'etf',    'EUR', 'yahoo',         'stocks', 'world',         612.40, now() - interval '3 hours',  'manual'),
       ('Air Liquide',  '', 'AI.PA',  'stock',  'EUR', 'yahoo',         'stocks', 'france',        171.26, now() - interval '3 hours',  'manual'),
       ('Apple',        '', 'AAPL',   'stock',  'USD', 'yahoo',         'stocks', 'north_america', 231.10, now() - interval '3 hours',  'manual'),
       ('Bitcoin',      '', '1',      'crypto', 'EUR', 'coinmarketcap', 'crypto', 'world',       84123.46, now() - interval '5 minutes', 'manual'),
       ('Ethereum',     '', '1027',   'crypto', 'EUR', 'coinmarketcap', 'crypto', 'world',        2914.80, now() - interval '5 minutes', 'manual'),
       ('Company fund', '', '',       'fund',   'EUR', 'manual',        'mixed',  'europe',         34.52, now() - interval '9 days',   'manual');

INSERT INTO accounts (name, kind, institution, owner_id, currency, tracking_mode, sort_order)
SELECT v.name, v.kind, v.institution, m.id, 'EUR', v.mode, v.place
FROM (VALUES ('PEA',                'pea',             'Example Bank',   1, 'holdings',       1),
             ('Crypto wallet',      'crypto',          '',               1, 'holdings',       2),
             ('Securities account', 'cto',             'Example Broker', 2, 'holdings',       1),
             ('Savings book',       'savings_book',    'Example Bank',   2, 'manual_balance', 2),
             ('Company savings',    'pee',             '',               2, 'holdings',       3),
             ('Life insurance',     'life_insurance',  'Example Mutual', 3, 'manual_balance', 1),
             ('Joint account',      'current_account', 'Example Bank',   3, 'manual_balance', 2)
     ) AS v (name, kind, institution, member, mode, place)
JOIN (SELECT id, row_number() OVER (ORDER BY sort_order, id) AS rank FROM members) m ON m.rank = v.member;

INSERT INTO holdings (account_id, asset_id, quantity, average_cost)
SELECT a.id, s.id, v.quantity, v.cost
FROM (VALUES ('PEA',                'World ETF',      24,        498.35),
             ('PEA',                'Air Liquide',    30,        158.90),
             ('Crypto wallet',      'Bitcoin',        0.085,     61250.00),
             ('Crypto wallet',      'Ethereum',       1.4,       3105.50),
             ('Securities account', 'Apple',          12,        187.42),
             ('Company savings',    'Company fund',   142.3571,  29.87)
     ) AS v (account, asset, quantity, cost)
JOIN accounts a ON a.name = v.account
JOIN assets s ON s.name = v.asset;

INSERT INTO manual_balances (account_id, date, value, note)
SELECT a.id, current_date - v.days, v.value, v.note
FROM (VALUES ('Life insurance', 380, 18200.00, ''),
             ('Life insurance', 200, 19750.40, 'Half-year statement'),
             ('Life insurance', 12,  21384.95, ''),
             ('Savings book',   380, 9000.00,  ''),
             ('Savings book',   45,  11250.00, ''),
             ('Joint account',  380, 1840.12,  ''),
             ('Joint account',  2,   2316.48,  '')
     ) AS v (account, days, value, note)
JOIN accounts a ON a.name = v.account;

INSERT INTO contributions (account_id, date, amount, kind, label)
SELECT a.id, current_date - v.days, v.amount, v.kind, v.label
FROM (VALUES ('PEA',            700, 12000.00, 'opening_amount', ''),
             ('PEA',            300, 3500.00,  'contribution',   'Bonus'),
             ('PEA',            90,  1200.00,  'contribution',   ''),
             ('Life insurance', 730, 16000.00, 'opening_amount', ''),
             ('Life insurance', 250, 1500.00,  'contribution',   ''),
             ('Life insurance', 60,  1500.00,  'contribution',   ''),
             ('Crypto wallet',  500, 9000.00,  'contribution',   ''),
             ('Crypto wallet',  120, -800.00,  'withdrawal',     'New bicycle')
     ) AS v (account, days, amount, kind, label)
JOIN accounts a ON a.name = v.account;

INSERT INTO exchange_rates (currency, date, rate)
SELECT 'USD', day::date, round((1.09 + 0.03 * sin((current_date - day::date) / 40.0))::numeric, 4)
FROM generate_series(current_date - 400, current_date, interval '1 day') AS day
WHERE extract(isodow FROM day) < 6
ON CONFLICT DO NOTHING;

-- A price for each evening: a slow rise with waves, which ends near the price of today.
INSERT INTO daily_prices (asset_id, date, price, currency, quantity, value_eur, source)
SELECT p.asset_id, p.date, p.price, p.currency, p.quantity,
       round(p.quantity * p.price / COALESCE(r.rate, 1), 2), 'manual'
FROM (
    SELECT s.id AS asset_id, current_date - d AS date, s.currency, h.quantity,
           round((s.last_price * (1 - 0.0004 * d
                  + (CASE s.kind WHEN 'crypto' THEN 0.12 ELSE 0.03 END) * sin((d + 7 * s.id % 11) / 23.0)
                  - (CASE s.kind WHEN 'crypto' THEN 0.12 ELSE 0.03 END) * sin((7 * s.id % 11) / 23.0)))::numeric, 2) AS price
    FROM assets s
    JOIN holdings h ON h.asset_id = s.id
    CROSS JOIN generate_series(1, 380) AS d
) p
LEFT JOIN LATERAL (
    SELECT rate FROM exchange_rates e
    WHERE e.currency = p.currency AND e.date <= p.date ORDER BY e.date DESC LIMIT 1
) r ON TRUE;

INSERT INTO snapshots (account_id, date, value_eur, unrealised_gain_eur)
SELECT h.account_id, p.date, sum(p.value_eur),
       sum(p.value_eur - round(h.quantity * h.average_cost * p.value_eur / (h.quantity * p.price), 2))
FROM daily_prices p
JOIN holdings h ON h.asset_id = p.asset_id
GROUP BY h.account_id, p.date;

INSERT INTO snapshots (account_id, date, value_eur, unrealised_gain_eur)
SELECT a.id, day.date, b.value,
       b.value - (SELECT sum(c.amount) FROM contributions c WHERE c.account_id = a.id AND c.date <= b.date)
FROM accounts a
CROSS JOIN (SELECT current_date - d AS date FROM generate_series(1, 380) AS d) day
JOIN LATERAL (
    SELECT value, date FROM manual_balances
    WHERE account_id = a.id AND date <= day.date ORDER BY date DESC LIMIT 1
) b ON TRUE;

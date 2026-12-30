# Pécule

Self-hosted household finances for two people: monthly budget, wealth and investments. Three optional modules follow French rules: rental property, income tax and loans. An administrator can switch each one off.

The interface is in English or in French; the administrator chooses.

![Budget of a month](docs/screenshots/budget.png)

| Wealth, light theme | Rental calculator | On a phone |
|---|---|---|
| ![Wealth](docs/screenshots/wealth.png) | ![Rental calculator](docs/screenshots/rental.png) | ![Wealth on a phone](docs/screenshots/phone.png) |

All the figures of these pictures are invented.

New here? [First steps](docs/tutorial.md): from the installation to a first budget, in about ten minutes.

**The simulations are indicative.** Rental property, income tax and loans follow French law as this program knows it, with simplifications. They are not tax, legal or investment advice, and they can be wrong or out of date. Only the tax office, your bank or a professional can confirm a figure before you decide. The authors accept no liability: see [LICENSE](LICENSE).

## Try it (dev)

You need Docker with Compose, and git. The first start compiles the program and takes several minutes. Download this repository with `git clone`, then, in its folder:

```
docker compose up --build -d
docker compose logs web | grep "setup code"
```

Open <http://localhost:8000> and enter the setup code. Dev uses a public example key and an example database password: put only invented data in it.

After the setup, the administration pages create categories, recurring entries, accounts and assets. To try the wealth pages at once, add invented accounts. Nothing is added when there is already one:

```
docker compose exec web /usr/local/bin/pecule seed-demo
```

To stop, and to delete the dev database:

```
docker compose down
docker compose down --volumes
```

To open it from another machine of your network, create a `.env` file with `PECULE_BIND=0.0.0.0` and `PECULE_ALLOWED_HOSTS=` followed by the name or address you type in the browser.

## Install it (prod)

```
cp .env.example .env
chmod 600 .env
```

Fill in `.env`: create the two secrets with `openssl rand -hex 32`, and set the host name. Then:

```
docker compose -f compose.prod.yaml up -d --build
docker compose -f compose.prod.yaml logs web | grep "setup code"
```

Open the site and enter the setup code. Whoever can read the logs can use this code, so do the setup right after the installation. The page closes for good afterwards.

### Behind a proxy

Prod answers on `127.0.0.1:8000` only and expects a proxy with HTTPS in front of it. The proxy must:

- keep the `Host` header of the visitor;
- add the address of the visitor to `X-Forwarded-For`.

Then set `PECULE_TRUSTED_PROXIES` to the address of the proxy **as the container sees it**. For a proxy on the same machine, it is the gateway of the Docker network:

```
docker network inspect pecule_default -f '{{(index .IPAM.Config 0).Gateway}}'
```

Without it, the login limits count every visitor as one address.

### Open it to the internet

Pécule can stay reachable only at home or through a VPN: this is the safest choice. If you open it to the internet:

- serve it over HTTPS only, and keep `PECULE_SECURE_COOKIES=true`. Browsers are then told to use nothing but HTTPS for this name for one year (HSTS): check that your certificate is renewed by itself;
- set `PECULE_TRUSTED_PROXIES`, or the login limits count every visitor as one address;
- ask each user to switch on two-factor login: "Login security" in the menu;
- do not publish the port of the AI agents;
- update it often.

What Pécule protects and what it does not is in [docs/security/threat-model.md](docs/security/threat-model.md), and the proofs in [docs/security/checks.md](docs/security/checks.md).

### Automatic prices

Everything works with prices typed by hand. To get them automatically, set in `.env`, then start again with `up -d`:

- `COINMARKETCAP_API_KEY`: key of a free CoinMarketCap account, for crypto. The symbol of the asset is its number there (1 is Bitcoin).
- `PECULE_YAHOO_PRICES=true`: stocks, ETFs and funds from Yahoo Finance. The symbol is the one of Yahoo (`CW8.PA`). This is not an official service: it can stop at any time, and it is up to you to check that its terms allow your use. It is off by default.

Exchange rates come from the European Central Bank once a day, without a key. The sources receive the symbols of your assets, never a name, a quantity or an amount.

The `worker` container does this work, at fixed hours in the time zone `TZ`:

| When | What |
|---|---|
| every 10 minutes | crypto prices |
| Monday to Friday, every 15 minutes from 9:00 to 22:00 | stock and ETF prices |
| 18:30 | fund prices |
| 16:30, and at its start | exchange rates |
| every hour | email when a price source has been silent for a day, and when it works again |
| 8:00, and at a later start | subscription reminders |
| 23:30 | value of each account and price of each asset, for the curves |
| 3:00 | deletes the log of the price updates older than 30 days |

`docker compose -f compose.prod.yaml logs worker` shows each of them. The same work can be done by hand:

```
docker compose -f compose.prod.yaml exec worker /usr/local/bin/pecule update-prices --dry-run
docker compose -f compose.prod.yaml exec worker /usr/local/bin/pecule update-prices
docker compose -f compose.prod.yaml exec worker /usr/local/bin/pecule snapshot
docker compose -f compose.prod.yaml exec worker /usr/local/bin/pecule daily-prices
```

The curves start on the day of the installation. To add the past prices of the assets you hold, one year back:

```
docker compose -f compose.prod.yaml exec worker /usr/local/bin/pecule backfill-prices --days 365
```

### Emails

Two kinds of email are sent when a mail server is set: a price source that stops working, and the reminders asked for in a subscription. Set in `.env`, then start again with `up -d`:

- `SMTP_HOST`, and `SMTP_USER` with `SMTP_PASSWORD` when the server asks for them;
- `SMTP_TLS`: `starttls` (the default), `tls`, or `none` for a server on the same machine;
- `MAIL_FROM` and `MAIL_ALERTS_TO`: the sender, and who receives the emails, separated by commas;
- `PECULE_URL`: address of the site, for the links.

To check it:

```
docker compose -f compose.prod.yaml exec worker /usr/local/bin/pecule test-email
docker compose -f compose.prod.yaml exec worker /usr/local/bin/pecule send-reminders --dry-run
```

A reminder holds the name and the amount of the subscription. An alert about prices holds no amount and no name of an asset.

### AI agents

An AI agent can read the figures and propose changes, which an administrator approves or not. This access is off by default and has its own container, database account and tokens: see [docs/agent.md](docs/agent.md).

### Accounts

```
docker compose -f compose.prod.yaml exec web /usr/local/bin/pecule reset-password <user name>
docker compose -f compose.prod.yaml exec web /usr/local/bin/pecule create-admin <user name>
docker compose -f compose.prod.yaml exec web /usr/local/bin/pecule unlock-login <user name>
docker compose -f compose.prod.yaml exec web /usr/local/bin/pecule reset-two-factor <user name>
```

The new password is shown once. `unlock-login` forgets the wrong passwords typed for an account, which otherwise stays locked for 15 minutes. `reset-two-factor` is for somebody who lost their phone and their recovery codes: the password is then enough. The administration pages do the same.

### Take the data away

An administrator can download all the data from "Export the data": one JSON file for another program, and tables for a spreadsheet. It holds no password. It is not a backup: see the next section. From the command line:

```
docker compose -f compose.prod.yaml run --rm -v "$PWD:/export" --user "$(id -u):$(id -g)" web export /export
```

### Back up

Everything is in the database, uploaded logos included. This command copies it to one file while the site runs:

```
docker compose -f compose.prod.yaml exec -T db pg_dump -U pecule -Fc pecule > pecule-$(date +%F).dump
```

Run it every day from a scheduled task, keep the files on another machine, and protect them: they hold all your financial data. Keep a copy of `.env` too, in another place than the files: with another `PECULE_SECRET_KEY`, everybody must log in again, and the codes of the phones stop working (the recovery codes still do).

### Restore

On a new machine, first install Pécule as above, and skip the setup page. **These commands replace all the data of the installation with the data of the file:**

```
docker compose -f compose.prod.yaml stop web worker
docker compose -f compose.prod.yaml exec db dropdb -U pecule --force pecule
docker compose -f compose.prod.yaml exec db createdb -U pecule pecule
docker compose -f compose.prod.yaml exec -T db pg_restore -U pecule -d pecule --no-acl < pecule-2026-12-31.dump
docker compose -f compose.prod.yaml up -d
```

If the access of the AI agents is on, stop `mcp` as well in the first command. A file made by an older version is fine: the program updates the database when it starts. A file made by a newer version is refused at the start.

Try a restore once, on another machine, before you need it.

### Update

Back up first, then get the new version and start it. The program updates the database by itself.

```
git pull
docker compose -f compose.prod.yaml up -d --build
```

To go back to the version before, take its files again with `git checkout`, then restore the backup: an older program refuses a database that a newer one has updated.

## French law

What the three French modules know comes from two places:

- the values set each year (thresholds, rates, limits) are in "Tax parameters" in the administration. "Copy to next year" prepares a year and marks it as an estimate until you check it;
- the rules that seldom change (income tax rates, allowances for the holding period of a property, limits of the home-help credit) are in `src/domain/legal_rules.rs` and change with a new version of Pécule.

## Work on the code

Nothing to install but Docker: `scripts/cargo` runs cargo in a container.

```
docker compose up -d db
scripts/cargo test
scripts/cargo fmt --all
scripts/cargo clippy --all-targets -- -D warnings
scripts/cargo deny check
```

After a change of an SQL query or of a migration:

```
scripts/cargo sqlx migrate run
scripts/cargo sqlx prepare -- --lib
```

Before you send a change, read [CONTRIBUTING.md](CONTRIBUTING.md). To report a vulnerability, read [SECURITY.md](SECURITY.md): never in a public issue.

## Licence

[GNU Affero General Public License, version 3 only](LICENSE). You can use, change and share Pécule. If you let other people use a changed version, even only through the network, you must offer them its source code. The bundled work of other people is listed in [NOTICE](NOTICE).

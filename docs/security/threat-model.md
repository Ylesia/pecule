# Threat model

What Pécule protects, from whom, and how. Read it before you open an installation to the internet, and before you change the login, the forms, the agents or the outgoing requests.

## What is worth protecting

| Asset | Where it is | What a leak or a change would cost |
|---|---|---|
| Household finances: entries, accounts, balances, simulations | Database, its backups, the export file | Private life; targeted fraud. A silent change: wrong decisions |
| Passwords | Database, as Argon2id hashes | Access to everything, and to other sites that share the password |
| Second factor: recovery codes, start of the TOTP secret | Database. The TOTP secret also needs `PECULE_SECRET_KEY`, which is not in the database | Login with a stolen password |
| Sessions | Database, and a cookie in the browser | Same access as the user, until the logout |
| Agent tokens | Database, as SHA-256 hashes; in clear at the agent | Reading of the figures; false proposals |
| `.env`: secret key, database password, mail password, price source key | The server | Forged form tokens, access to the database from the inside, mails in your name |

## Who could attack

| Attacker | What they can do | What stops them |
|---|---|---|
| **Someone on the internet**, when the site is exposed | Guess passwords, try addresses, send forged forms or huge requests, make a logged-in user open a trap page | Login limits, optional second factor, every address closed unless it is listed as public, CSRF token and origin check, limits on sizes and durations, no content of other sites |
| **Someone on the same network** | The same; read or change what travels in clear | HTTPS at the proxy, `Secure` cookies, HSTS, list of accepted host names, database not published |
| **A hostile or tricked AI agent** | Read all it is allowed to, propose false changes, hide instructions or code in a text | A database role that can only read, and add proposals. An administrator approves each change after seeing it, escaped. A token per agent, which can be cut. No tool of a disabled module |
| **A hostile price source**, or someone in its place | Send huge, slow or false answers, or redirect elsewhere | Fixed hosts over HTTPS, no redirect followed, limits of time and size, currency check, numbers read as decimals within limits |
| **A malicious dependency** | Run code in the program | Few dependencies, exact versions in `Cargo.lock`, `cargo deny` for known problems, licences and origin; a container without root, shell, writable disk or privileges |
| **The other user of the household** | See and change all the finances: this is wanted | An ordinary user cannot open the administration, nor read a password or a second factor. Changes made in the administration are logged |

## Where the lines are

1. **Browser to web server.** Everything received is hostile: checked by the server, never only in the page. One function (`src/web/gate.rs`) decides who may open what, in this order: first setup, module switched off, login, administrator, forged form.
2. **Agent to agent server.** Another container, another port, another database role. Off by default.
3. **Programs to the database.** Queries have parameters, checked when the program is compiled. The database has no port on the machine.
4. **Worker to the outside.** Only the price sources and the mail server that you set. The sources receive symbols, never a name, a quantity or an amount.

## Risks accepted

- **The administrator of the server sees everything.** The figures are not encrypted in the database: put the disk of the server and the backups on encrypted storage.
- **Whoever reads the logs at the first start can create the household.** Do the setup right after the installation. The page closes for good afterwards.
- **A stranger can slow down the login of an account**: 50 failures in 15 minutes, from any address, block its login for a while. Without this limit, guessing from many addresses would be free. Open sessions keep working, and `unlock-login` opens the account again.
- **The second factor is optional**, because many installations are only reachable at home or through a VPN. Turn it on for each user if the site is on the internet.
- **An online AI model sees what the agent reads.** The administration says so where a token is created.
- **Yahoo Finance is not an official service.** A false price would show a false value; it cannot change a quantity, a balance or an entry.
- **Without HTTPS** (`PECULE_SECURE_COOKIES=false`), passwords and sessions travel in clear. Only for a closed network.

## Not covered

Someone who controls the server, the browser or the phone of a user; attacks that flood the network, which the proxy must stop.

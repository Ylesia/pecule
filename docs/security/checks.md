# Security checks

What proves each protection. The tests run with `scripts/cargo test`; the commands need the installation of the README. Run them again after a change of the login, the forms, the agents, the outgoing requests or the container.

| Protection | Proof |
|---|---|
| Passwords hashed with Argon2id: 19 MiB, 2 passes, 1 lane | `auth::a_password_is_checked_against_its_hash` |
| Well-known, too short and digits-only passwords refused | `auth::weak_passwords_are_refused` |
| Same answer, and the same time, for an unknown user name | `login::a_wrong_name_and_a_wrong_password_give_the_same_answer`; time: see below |
| Login limited per account, per address and for both | `login::five_failures_block_this_account_from_this_address`, `guessing_many_names_or_from_many_addresses_is_blocked_too`, `attempts_sent_together_all_count` |
| Visitor address read only from the listed proxies | `web::login::a_forwarded_address_counts_only_from_a_listed_proxy` |
| New session at login; ended at logout, password change and closing of the account | `login::a_session_known_before_the_login_is_not_reused`, `login_then_logout`, `a_new_password_or_a_closed_account_ends_its_sessions` |
| Cookies `HttpOnly`, `SameSite=Lax`, and `Secure` in prod | `login::login_then_logout`, `in_prod_cookies_travel_over_https_only` |
| Second factor: standard codes, once each, limited tries, no way around | all of `two_factor`, and the tests of `src/two_factor.rs` |
| Form token and origin checked on every state change | `security::a_change_needs_a_valid_token` (every route) |
| Opening a page never changes data | `hostile::opening_a_page_changes_nothing` (every route, every table) |
| Strict Content-Security-Policy, no code nor style in a page, other headers | `security::every_answer_has_the_security_headers`, `pages_hold_no_code_nor_style_that_the_policy_would_block` |
| Every page closed without login; administration closed to other users | `access::every_route_needs_a_login_unless_it_is_public`, `the_admin_page_is_for_administrators` (every route) |
| A disabled module answers nothing, to pages and agents | `access::a_module_switched_off_answers_404_to_everybody` (every route, eight combinations), `agent_tools::a_module_switched_off_does_not_exist` |
| Odd values never break the server | `hostile::no_address_breaks_the_server`, `no_form_breaks_the_server` (every route, every field of every form) |
| Too large requests refused | `security::errors_have_a_page_and_no_technical_detail` |
| What is typed is escaped, in pages and in CSV files | `security::what_the_user_types_is_escaped`, `export::a_text_is_never_a_formula_and_a_number_stays_a_number` |
| Uploads read by content, limited, drawn again; no SVG | tests of `src/picture.rs`, `admin_pages::a_logo_is_drawn_again_shown_and_removed` |
| Outgoing requests: encrypted, no redirection, limits of time and size | `prices::http::a_redirection_is_not_followed`, `an_answer_without_end_is_cut`, `nothing_leaves_without_encryption`. The hosts are constants: `grep -rn 'const .*https://' src/prices` |
| Agents: PostgreSQL itself refuses what they must not do | `agent_access::postgresql_refuses_what_an_agent_must_not_do`, `every_table_is_classified_once` |
| Agent tokens hashed, compared in constant time, never in a log | `agent::tokens::two_tokens_are_never_the_same_and_are_not_stored_in_clear`, `agent_access::every_call_is_in_the_log_without_its_answer_nor_a_token` |
| What an agent wrote is escaped and checked again | `agent_proposals::what_an_agent_wrote_is_never_trusted` |
| No start in prod with a missing or example secret | tests of `src/config.rs`; `docker run --rm -e PECULE_SECRET_KEY=dev-only-example pecule serve` |
| Crates: exact versions, known vulnerabilities, licences, origin | `Cargo.lock`; `scripts/cargo deny check`; every Monday in the CI |
| CI: actions pinned by commit, read-only rights, no secret | `.github/workflows/ci.yml` |

## Time of a refused login

The two medians must be close:

```
for name in partner1 nobody; do
  for i in 1 2 3 4; do
    curl -s -c jar -o page.html http://localhost:8000/login
    token=$(grep -o 'csrf_token" value="[^"]*' page.html | cut -d'"' -f3)
    curl -s -b jar -o /dev/null -w "$name %{time_total}\n" -d csrf_token="$token" -d username=$name -d password=wrong http://localhost:8000/login
  done
done
```

## Container

```
docker inspect pecule-web-1 --format 'user={{.Config.User}} read_only={{.HostConfig.ReadonlyRootfs}} drop={{.HostConfig.CapDrop}} opt={{.HostConfig.SecurityOpt}} privileged={{.HostConfig.Privileged}}'
docker port pecule-db-1
docker exec pecule-web-1 /bin/sh
```

Expected: `user=nonroot read_only=true drop=[ALL] opt=[no-new-privileges:true] privileged=false`, then no port, then an error, because the image has no shell.

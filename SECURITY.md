# Security

## Report a vulnerability

**Do not open a public issue.** On the page of this repository, open the "Security" tab, then "Report a vulnerability": only the maintainers can read the report.

Say which version you use, what you did, what happened, and what somebody could do with it. Use invented data: never send a real backup, export, log or screenshot of your finances.

This project is maintained in spare time. Expect a first answer within two weeks. Please give us the time to publish a correction before you publish the details; you will be named in it if you wish.

## Versions

Only the latest version receives corrections. To know when there is one, choose "Watch", then "Security alerts", on the page of the repository.

## What counts

What Pécule protects, from whom, and the risks it accepts are in [docs/security/threat-model.md](docs/security/threat-model.md). The most useful reports:

- something can be read or changed without login, or by a user who is not an administrator;
- an agent can do more than read, and propose changes;
- a module that is switched off still answers;
- text typed by somebody, sent by an agent or received from a price source is run as code;
- a secret, a password or an amount appears in a log or an error page.

A wrong figure in a simulation is not a vulnerability: open an ordinary issue, with invented figures.

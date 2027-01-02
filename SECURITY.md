# Security

**Found a hole? Please don't open a public issue.** Report it privately: on the repository's page open **Security**, then
**Report a vulnerability**. Only the maintainers see it, and the answer comes in the same place.

Only the **newest release** gets security fixes. Update first and check that the problem is still there.

Please say:

- the version (`/stats` shows it), how RMLX is installed and the operating system
- who can do it: a stranger, a user, a sudo user
- the steps, and what they give the attacker
- the settings that matter for it

Leave out bot tokens, session strings, passwords and other people's data, also in logs and screenshots.

What RMLX defends against, and what it doesn't, is in [docs/architecture.md](docs/architecture.md), section 21. A short
look at §21.13 (what remains) shows whether the problem is already known.

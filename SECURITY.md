# Security Policy — Aurari Dock

## Supported Versions

Only the [latest release](https://github.com/MatheusFFranco/AurariDock/releases/latest) of Aurari Dock receives security updates.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report it privately via [GitHub Security Advisories](https://github.com/MatheusFFranco/AurariDock/security/advisories/new). Please include:

- A clear description of the vulnerability and potential impact;
- Steps to reproduce, plus your Aurari Dock and Windows 11 versions;
- Installation method (Setup installer or Portable ZIP).

## Security Design

- **Signed updates:** Auto-updates are only accepted when `update.json` carries a valid **ECDSA P-256 + SHA-256** signature matching `res/update-key.txt`, and are installed only with user confirmation.
- **DPAPI secret storage:** Google Calendar OAuth tokens, Gmail App Passwords, calendar links, and password-manager clipboard items are encrypted with Windows DPAPI for the current user account.
- **Local-first:** See [PRIVACY.md](PRIVACY.md) for the complete list of optional network requests.

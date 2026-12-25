# Security Policy

## Security Model & Design Principles

LiteDesk is designed around **default-safe, explicit-consent remote access**:

1. **Zero Silent Access by Default**
   - Every incoming connection requires explicit approval on the host unless the host owner intentionally marks a specific device as trusted with unattended access.
   - Temporary invite links (`litedesk://invite?...`) are short-lived, single-use by default, and **never embed long-term host passwords**.
   - Opening a deep link or scanning an invite QR code always opens a confirmation dialog first and never starts a session automatically.

2. **Least-Privilege Permissions**
   - Default "Allow Control" grants only screen viewing, mouse, and keyboard input.
   - Sensitive capabilities — **clipboard sync, desktop audio, scoped file transfer, and admin/UAC controls** — are off by default, must be explicitly checked per session, and are strictly enforced on the host side (not just hidden in the UI).
   - Trusted devices persist their allowed role and permission boundary; viewers and non-admin devices cannot escalate privileges on reconnect or in unattended mode.

3. **Short-Lived Memory-Only Session Recovery**
   - Resume tokens are high-entropy random secrets issued over encrypted WebRTC DataChannels, kept in memory only, and stored as SHA-256 hashes on the signaling server.
   - Any stop, kick, rejection, trust removal, or permission downgrade invalidates the resume token immediately.

4. **Transport & Credential Protection**
   - Signaling supports self-signed TLS certificates pinned via SHA-256 fingerprint (no public domain required) alongside standard CA-verified `wss://`.
   - Media, input, clipboard, and file transfer streams use WebRTC DTLS-SRTP encryption.
   - Host passwords are stored as Argon2id hashes with brute-force rate limiting.

5. **Deployment Hygiene**
   - Never commit `litedesk-server.toml`, `litedesk-host.toml`, `credentials.json`, TLS private keys (`*.key`/`*.pem`), or Android release keystores (`*.jks`/`*.keystore`).
   - Pass Android release signing credentials via environment variables (`LITEDESK_KEYSTORE_PATH`, `LITEDESK_STORE_PASSWORD`, `LITEDESK_KEY_ALIAS`, `LITEDESK_KEY_PASSWORD`) or local untracked Gradle properties.

## Reporting a Vulnerability

If you discover a security vulnerability in LiteDesk, please **do not** open a public issue with exploit details. Instead:

- Use GitHub's private **Security Advisories** feature on this repository ("Report a vulnerability"), describing the affected component, reproduction steps, and potential impact.
- We will acknowledge receipt promptly and work on a verified fix before public disclosure.

# Authentication

Signing in happens in the system browser on Google's own page. The program
never sees or asks for the password.

1. *Accounts > Add account* opens `https://accounts.google.com/EmbeddedSetup`.
2. After signing in there, the page sets a cookie named `oauth_token`. Copy its
   value from the browser's developer tools and paste it into the program.
3. The token, valid once, is exchanged for a long-lived credential.

A credential in the `androidId=...&Token=...` form used by gotohp and gpmc is
also accepted. Credentials bound to a device key are refused with an
explanation, because this program cannot renew them.

Google answers a wrong, used or expired value with "BadAuthentication"; the
program then asks for a new one. On 2026-12-28 both Google addresses used here
were checked with a made-up value and answered that way. A complete sign-in
with a live account has not been recorded yet.

## Storage

The credential is kept only in Windows Credential Manager (macOS Keychain and
Linux Secret Service are implemented, not tested). It is never written to the
database, logs or exports. Short-lived access tokens stay in memory.

## Risks

The credential gives broad access to the account. Use a dedicated account for
first tests. Removing an account deletes the local credential; to revoke it at
Google, remove the device in the account's security page.

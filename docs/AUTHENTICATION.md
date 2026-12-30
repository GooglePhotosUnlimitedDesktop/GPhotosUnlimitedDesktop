# Authentication

Signing in happens in a browser on Google's own page. The program never sees or
asks for the password.

## With a browser of this computer

*Accounts > Add account > Sign in with Google* does the following:

1. It looks for Chrome, Edge, Brave, Vivaldi or Chromium and opens
   `https://accounts.google.com/EmbeddedSetup` in a separate window. That window
   has a new, empty profile in the program's data folder. The profile, cookies
   and passwords of your normal browser are not opened or read.
2. You sign in there and select "I agree". The program types and clicks nothing.
3. Once a second it asks that window, over the browser's debugging interface on
   `127.0.0.1`, for its cookies, and uses only `oauth_token` of Google's domain.
4. It closes the window, deletes the profile and exchanges the token. What a
   power failure leaves behind is deleted at the next start.

Each account is signed in once; after that the saved credential is used.

While the window is open, another program running as the same user could use the
same interface to read the session in it. The port is random and closes with the
window, 15 minutes at most.

This was tested with a made-up browser and, on Windows with Edge, up to Google's
sign-in page. A complete sign-in this way was not tested yet. Google may refuse
browsers that are controlled by a program; the way by hand is there for that.

## By hand

1. *Do it by hand > Open sign-in page* opens `https://accounts.google.com/EmbeddedSetup`.
2. After signing in there, the page sets a cookie named `oauth_token`. Copy its
   value from the browser's developer tools and paste it into the program.
3. The token, valid once, is exchanged for a long-lived credential.

A credential in the `androidId=...&Token=...` form used by gotohp and gpmc is
also accepted. Credentials bound to a device key are refused with an
explanation, because this program cannot renew them.

Google answers a wrong, used or expired value with "BadAuthentication"; the
program then asks for a new one. On 2026-12-28 both Google addresses used here
were checked with a made-up value and answered that way. A complete sign-in
with a live account worked on the same day.

## Storage

The credential is kept only in Windows Credential Manager (macOS Keychain and
Linux Secret Service are implemented, not tested). It is never written to the
database, logs or exports. Short-lived access tokens stay in memory.

## Risks

The credential gives broad access to the account. Use a dedicated account for
first tests. Removing an account deletes the local credential; to revoke it at
Google, remove the device in the account's security page.

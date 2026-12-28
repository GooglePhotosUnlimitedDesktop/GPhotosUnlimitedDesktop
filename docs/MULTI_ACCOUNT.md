# Multiple accounts

There is no limit on the number of accounts. Each has its own name, credential,
settings, queue, history, library index, backup rules, limits, recovery
validation and suspensions.

- A transfer is bound to its account when created and cannot move to another.
  Switching the account in the window changes what is shown, not what runs.
- Every database query for account data requires the account.
- Selections in the window belong to one account and are cleared on a switch.
- Before a trash request, the account of the job and of the client that would
  send it are compared again.
- An expired session, a suspension or a pause affects only its account.
- Limits are global, with an optional replacement per account.
- *Replicate* copies items missing in another account, matched by content. It
  never deletes anything. The copy uses the target account's storage mode.
- Removing an account deletes its local data and credential. The library on the
  server is not touched.

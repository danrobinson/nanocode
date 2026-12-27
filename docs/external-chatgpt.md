# Host-managed ChatGPT tokens

A host that owns OAuth refresh can publish a read-only snapshot in an isolated
Nanocode home. The file follows subscription routing precedence. Keep API-key
workloads in a separate home.

The host sets `auth_mode` to `chatgptAuthTokens` in `auth.json` and supplies
`tokens.id_token`, `tokens.access_token` and `tokens.account_id`. The host
omits `tokens.refresh_token` or sets it to the empty string. Nanocode rejects
a nonempty refresh token in this mode.

The host renews the access token and atomically replaces the file. On expiry or
a 401, Nanocode rereads the same file. A replacement must carry a different
access token for the same account in the same mode. Otherwise the request fails.

Recovery never exchanges tokens or writes credentials. Explicit login and logout
can still change the file. Opaque access tokens rely on a 401 for expiry detection.

Ordinary ChatGPT logins still require a refresh token. A missing or empty field
alone does not select host-managed credentials.

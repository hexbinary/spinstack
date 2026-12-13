# Logging in: the client id and the User-Agent

Peloton has no public API and no way to register an app, so spinstack logs
in the way Peloton's own web app does. That takes two values that spinstack
does not ship (ADR-0001 §9): the web app's **OAuth client id**, and a
**User-Agent**. You find both once, in about two minutes, and the CLI
remembers them.

## Finding them

In a desktop browser (Chrome, Edge, Firefox, or Safari with the Develop
menu turned on):

1. Open a **private window**, so you start logged out, and go to
   <https://members.onepeloton.com>.
2. Open the developer tools: `⌥⌘I` on a Mac, `Ctrl+Shift+I` on Linux.
   Select the **Network** tab and tick **Preserve log**.
3. Click **Log in**. You do not need to finish logging in.
4. In the Network tab's filter box, type `authorize`. Click the request to
   `auth.onepeloton.com/authorize`. Its URL ends in query parameters (the
   **Payload** tab in Chrome lists them); copy the value of **`client_id`**.
   It is a string of about 32 letters and digits.
5. Select the **Console** tab, type `navigator.userAgent` and press Enter.
   Copy the text it prints, without the quotes. That is your User-Agent.

## Using them

The first login, with the two values as environment variables (or as
`--client-id` and `--user-agent`):

```sh
export SPINSTACK_CLIENT_ID='<the client_id>'
export SPINSTACK_USER_AGENT='<the User-Agent>'
spinstack auth login --username you@example.com
```

The CLI keeps both in its `config.json` (owner-only), so later logins and
every other command need neither. In the library, pass them to
`AuthConfig::new(client_id, user_agent)`.

## Good to know

- **Neither is a secret.** The client id is in every visitor's browser; the
  User-Agent is what your browser sends everywhere. They are kept out of
  spinstack because they belong to Peloton's web app, and spinstack should
  not present itself as that app unless you choose to.
- **Your browser updating is fine.** The User-Agent you copied keeps
  working; there is no need to refresh it.
- **If logging in stops working** with an authentication error while your
  password is right, Peloton may have changed its client id. Repeat the
  steps above and log in again with the new value.
- **`--auth0-client`** exists in case Peloton starts requiring an
  `Auth0-Client` header. It is not needed today.
- **Please leave them out of issues and pull requests.** They are not
  secret, but the project keeps them out of the repository on purpose.

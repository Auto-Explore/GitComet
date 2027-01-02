# Proxy settings

GitComet can choose how Git reaches `http://` and `https://` remotes: through
your system's settings, directly, or through a proxy you name. You can choose
once for everything and override it for single repositories.

GitComet passes the choice to each Git command it starts, through that
command's environment. It never changes `.git/config`, your global Git
configuration or your system's proxy settings, and the proxy URL never
appears on a command line.

## Global setting

Open **Global Settings → Remotes → Proxy**, or run **Proxy Settings** from the
command palette.

| Mode | What Git does |
| --- | --- |
| **Follow system** (default) | Uses `http.proxy` from your Git configuration, or else the `HTTPS_PROXY`, `HTTP_PROXY` and `ALL_PROXY` environment variables, as Git normally does. |
| **Direct** | Connects without a proxy, even when your environment or Git configuration names one. |
| **Custom** | Uses the proxy you enter, except for the hosts in the bypass list. |

A custom proxy URL looks like `http://127.0.0.1:8080`, `https://proxy.corp:3128`
or `socks5h://127.0.0.1:1080`. The `http`, `https`, `socks5` and `socks5h`
schemes are accepted. Use `socks5h` to let the proxy resolve host names. Put
an IPv6 address in brackets: `http://[::1]:8080`.

The bypass list takes host names, `.example.com` suffixes, IP addresses and
CIDR ranges such as `10.0.0.0/8`, separated by commas or spaces.

**Save** applies the setting to Git commands started from then on.
**Test connection** checks that GitComet can reach the proxy.

## One repository

Open **Repository Settings → Proxy**, or run **Repository Proxy Settings** from
the command palette. **Inherit** follows the global setting, which the page
shows, for example "Inherited: Direct". **Direct** and **Custom** override it for
this repository. All linked worktrees of the repository share the choice.

**Test connection** runs `git ls-remote --heads` against the repository's
`origin` remote, or its first HTTP or HTTPS remote. It reports how long that
took, for example "Reached origin through the proxy (182 ms)" or "Reached
origin, which is on the bypass list (12 ms)". When Git fails on the way
through a custom proxy, GitComet checks the proxy itself, and says so if it is
the cause: "Cannot connect to the proxy at 127.0.0.1:7890". The test never
asks for credentials. Git gets 10 seconds, and the check of the proxy 3 more.

## Passwords

GitComet does not store proxy passwords. Its settings are saved as plain JSON,
so it refuses a URL such as `http://me:secret@proxy:8080`. Enter
`http://me@proxy:8080` instead. Git then asks your credential helper for the
proxy password, the same way it asks for a remote's password.

If a password reaches Git through your own environment or configuration,
GitComet masks it in error messages.

## What the setting does not cover

- SSH remotes, such as `git@github.com:owner/repo.git`, ignore these settings.
  Set up a proxy for SSH in your SSH configuration, for example with
  `ProxyCommand` or `ProxyJump`.
- A `remote.<name>.proxy` value in a repository's configuration still applies
  to that remote, and an `http.<url>.proxy` value to that URL, because Git
  prefers both to `http.proxy`.
- Git LFS follows the setting. Other tools that your hooks start see the same
  environment variables.

## How it works

For each Git command, GitComet uses the repository's own rule if it has one,
and otherwise the global one:

- **Follow system** changes nothing.
- **Direct** removes the proxy variables, sets `NO_PROXY=*`, and adds an empty
  `http.proxy` through `GIT_CONFIG_COUNT`. The empty value overrides a proxy in
  your Git configuration.
- **Custom** sets `http_proxy`, `https_proxy` and `all_proxy`, in both cases,
  to the URL. It sets `NO_PROXY` from the bypass list, and adds `http.proxy`
  through `GIT_CONFIG_COUNT`, after any values already there.

The routing is in [`git_network.rs`](../crates/gitcomet-core/src/git_network.rs).

# 0008. Plugins log in with the browser of the user

Status: accepted. rclone logs in to Google Drive, OneDrive and Dropbox itself, see
[ADR 0009](0009-cloud-drives-through-rclone.md). It uses `browse` and `keep`, but not the part in
`ferro-net`

## Context

Google, Microsoft and Dropbox do not let programs ask for a password. The user logs in on
a page of the service, in the browser, and allows the program to use the files. The
browser then goes to an address with a code in it, for which the program gets two secrets
("tokens"): one for the requests, which is good for about an hour, and one with which it
can get the next pair. Some services accept that second one only once.

RFC 8252 describes how programs on a computer do this. The page has to open in the usual
browser and not in a window of the program, which could read the password. The address at
the end is one of the computer itself, where the program waits for it.

## Decision

The program and the plugin share the work:

| Program | Plugin |
|---|---|
| Opens the browser, and shows that it waits, with a way to give up and to open the page again | Knows the page of the service, and waits for the browser at `127.0.0.1` |
| Keeps secrets in the keyring, if the user wants that, and hands them over with the next request | Gets the secrets from the service, and says when there are new ones |

So the program still knows nothing about services. For this the plugin gets two functions
in the table that it already has for asking the user:

- `browse` opens a page and calls the plugin back until that has what it needs. The user
  can give up at any time
- `keep` hands over secrets. It works as long as the session exists, because a service may
  replace them at any time. They are written to the keyring at once, even if connecting
  fails after that, since the old ones may be worthless

What the plugins have in common is in `ferro-net`:

- The code is bound to this login with a secret of its own (PKCE, RFC 7636), so that
  another program that sees it cannot use it
- Requests without the random number of this login are refused and do not end it. Any page
  in the browser could send them
- It only waits at the address of the computer itself, on a port that is free, as long as
  the login takes. Services that insist on a certain port get that one

## Consequences

- The secrets are as good as a password for the files. They are never written to a file,
  also not next to the program if it keeps its settings there
- Without a keyring the user has to log in after every start of the program
- The browser has to run on the same computer
- Whoever offers the program has to register it with every service. Until that is done,
  users can type in the number of a registration of their own

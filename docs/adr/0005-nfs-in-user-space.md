# 0005. NFS is spoken by the plugin itself, with nfs-rs

Status: accepted

## Context

An NFS export is usually mounted by the system, which needs an administrator. We
want to open one like any other server, without rights and also on Windows, whose
own NFS client is missing from most editions.

Many servers accept requests only from source ports below 1024. This is the default
of the server in the Linux kernel (`secure`). On Linux only root may use such ports.

Two libraries were tried with two servers, nfs-ganesha 4.3 and the one of Linux 6.1
in a virtual machine, by an ordinary user, by root, and in Wine:

| | nfs3_client 0.10 | nfs-rs 0.13 |
|---|---|---|
| Versions of NFS | 3 | 3, 4.0, 4.1, 4.2 |
| Several requests at once on a connection | no | yes |
| Connects again by itself | no | yes |
| Lists the exports of a server | yes | yes |
| Several groups of a user | yes | no, one group only |
| Writing and reading 256 MiB, ganesha on the same computer | 860 and 1480 MiB/s | 790 and 1730 MiB/s |

What happens with an export that insists on low ports:

| Who | Result |
|---|---|
| Ordinary user on Linux | Cannot open a low port. From a high one, the Linux server answers "access denied" (version 3) or "permission denied" (version 4). Ganesha hides the export |
| Root on Linux | Works |
| Program for Windows, in Wine | Works, since Windows does not reserve these ports |

## Decision

The plugin uses nfs-rs. It covers servers that only speak NFS 4, which also needs no
other port than 2049, and it does more of the work that is easy to get wrong.

- Version 4.1 is tried first, then version 3. The user can also choose one
- A low source port is tried first, then a high one
- If the server refuses a request from a high port, the message says that the
  administrator can allow such ports with the option `insecure` for the export
- The user and group numbers are part of the connection form. By default they are
  those of the current user, and on Windows those of nobody

The program does not get the right to use low ports when it is installed
(`cap_net_bind_service`). All plugins would have it too, and it would not work in a
package that needs no installation.

## Consequences

- On Linux, exports with the default setting of the Linux server need a change on
  the server, or have to be mounted by the system. A mounted export is an ordinary
  folder for the program
- NFS trusts the user number that a client claims. There is neither a password nor
  encryption, since Kerberos is not supported
- Files that are only accessible through a second group of the user need that group
  in the form, unless the server looks up the groups itself

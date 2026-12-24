# 0007. The plugins for cloud storage speak HTTP themselves

Status: accepted for S3. For Google Drive, OneDrive and Dropbox it was replaced by
[ADR 0009](0009-cloud-drives-through-rclone.md)

## Context

Google Drive, OneDrive, Dropbox, and everything that is compatible with Amazon S3 have
interfaces of their own, all over HTTP. Apache OpenDAL offers one interface for all of
them. Version 0.60 was tried with two servers for S3 (Versity S3 Gateway 1.12 and
SeaweedFS 4.59). For the other three services, which need accounts, its source code was
read.

What a file manager needs, and what is there:

| | S3 | Google Drive | OneDrive | Dropbox |
|---|---|---|---|---|
| Rename | no, only copy and delete | yes | yes | yes |
| Upload in parts | yes | yes, of 4 MiB | the whole file has to be in memory first | the whole file in memory, and not more than 150 MB, which is all that Dropbox takes at once |
| Go on with an upload after it broke off | no | no | no | no |
| Set the time of a file | no | no | no | no |
| Free space | S3 has none | no | no | no |
| Several files with the same name | impossible | only the newest can be reached | impossible | impossible |
| Documents made in the browser, which are no files | S3 has none | cannot be read | OneDrive has none | cannot be read |
| Show what can be opened: buckets, shared drives | no | no, their number has to be known | no | no |
| Wait if there were too many requests | yes | yes | yes | yes |

What is the same for all of them:

- Certificates that the user trusts and proxy servers are possible, because the HTTP
  client can be replaced
- The program built for Windows 7 needs nothing that Windows 7 does not have, and works
  in Wine
- The upload of 256 MiB to a server on the same computer took 0.4 s, in parts that were
  sent at the same time
- What the library does with folders differs from what our file systems promise: a folder
  that does not exist looks empty, one that has something in it can be deleted, and
  creating one that is there is no error

## Decision

The plugins use the services directly, with the HTTP client that the WebDAV plugin
already has. The client, reading and logging in are in `ferro-net`, so that all of these
plugins share them. Each plugin tries again on its own, since the services tell in
different ways that they are busy, and S3 needs a new signature for every try.

What OpenDAL would take off our hands is small: it is the signature of S3, and lists in
XML or JSON. What is missing is most of what makes such a service useful as a drive, and
could only be added next to it, with requests of our own.

S3 comes first, since it needs no registration. It is a plugin of its own, and so will be
each of the others.

## Consequences

- We have to follow changes of the interfaces ourselves. All of them are versioned
- Every service can offer what is special about it, such as shared drives and the export
  of documents
- The tests need servers that behave like the services. For S3 there are several, for the
  others there will be recorded answers

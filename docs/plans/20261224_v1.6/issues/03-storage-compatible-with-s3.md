# 03. Storage that is compatible with S3

The first kind of cloud storage, since it needs no registration with anybody. Written
without a library for the reasons in
[ADR 0007](../../../adr/0007-cloud-storage-over-http.md).

- A plugin of its own. Without an address it is Amazon. Without a bucket all buckets are
  listed, and can be made and removed. Without an access key only what is public can be read
- Bucket names stand in the path of the address, for Amazon before the name of the server.
  An advanced option changes that, since some services insist on one of them
- The region is found out: from the name of the server, or from what it answers. The same
  goes for a clock that is wrong
- Contents are signed too, also with TLS, so that damage on the way is noticed
- Files of more than 8 MiB go in parts, four at a time. The size of the parts grows with the
  file, up to the limit of 10,000 parts. Unfinished uploads are given up at once
- A new file never replaces one that came in between, as far as the server supports it
- Renaming is a copy on the server, which takes its time for large folders. Nothing is
  removed before everything has been copied
- Folders that become empty stay for as long as the connection. Making a folder leaves a
  marker on the server, like the web pages of the providers do
- An address that several plugins know goes to the one that was chosen in the form, then to
  the one that thinks of it first. So `https://` is still WebDAV when typed above a pane

Not possible: free space, permissions, links and the time of files, which is always that of
the upload. Not done: old versions of objects, and the settings of buckets.

Tests
- Signatures against the examples in the documentation of Amazon, dates, addresses, answers
- With a server that the test plays itself: busy servers, other regions, wrong clocks, and
  conditions that it does not know
- The checks for all file systems against versitygw, with and without TLS, and Garage, which
  has another region and encodes names in its own way
- With both: large files, copies in parts, unfinished uploads, special names, more than a
  thousand files, folders without markers, wrong logins, and both kinds of proxy servers
- Going on after the connection broke
- In the window: everything that is done with other servers too, and listing buckets
- By hand with SeaweedFS, whose folders are real. It takes `\` in names for a slash

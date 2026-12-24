# 04. Find out how to use rclone

Google Drive, OneDrive and Dropbox are to be reached through [rclone](https://rclone.org),
which the user installs. The program is then not registered with any of the three services.
S3 keeps the plugin of its own, and the login in the browser stays for plugins that need it.

To be found out with the real rclone, before the plugin is written:

- The oldest version that has everything that is needed
- Whether `rclone serve webdav` with the WebDAV plugin is good enough, or something else is
  better
- Whether a file is really in the cloud when the program says that it has been copied
- How to log in from the form, and whether the tokens can be kept in the keyring
- How to make sure that nobody but the program can use the local server, and that it ends
  with the program

The result will be a decision record, which replaces the part of
[ADR 0007](../../../adr/0007-cloud-storage-over-http.md) about these services.

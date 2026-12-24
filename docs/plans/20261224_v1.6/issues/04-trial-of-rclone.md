# 04. Find out how to use rclone

Google Drive, OneDrive and Dropbox are to be reached through [rclone](https://rclone.org),
which the user installs. The program is then not registered with any of the three services.
S3 keeps the plugin of its own, and the login in the browser stays for plugins that need it.

The result of the trial is [ADR 0009](../../../adr/0009-cloud-drives-through-rclone.md):

| Question | Answer |
|---|---|
| The oldest version | 1.75.2 |
| `rclone serve webdav` with the WebDAV plugin | Not good enough: an upload that breaks off leaves the beginning of the file. The remote control of rclone does not have this problem |
| Is a file in the cloud when it has been copied? | Yes, with the remote control. rclone answers after the service has confirmed the file |
| Login and tokens | rclone tells the page, the plugin opens it. The settings of rclone are only in memory, and the tokens go to the keyring |
| Nobody else can use the server | A new password for every start, and only on this computer |
| It ends with the program | The system ends it, even after a crash |

Not tried: real accounts. The login pages of all three services came up with the
registration of rclone.

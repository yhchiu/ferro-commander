# 02. Limits for servers

The same for copying a file there and back with each kind of server, in
`scripts/integration-tests.sh`.

- SMB, FTP, SFTP, NFS, WebDAV and S3, and rclone with a folder in place of a cloud drive
- Each byte goes through the network once. Nothing is written into temporary files
- A zip on an SMB server: extracting it, and looking at a text in it. Only twice the size of the
  archive may be read to get to the end of the text and to search it
- What rclone itself needs is shown, but it has no limit

Tests
- The ones above. They fail if the whole file is kept in memory, or sent twice

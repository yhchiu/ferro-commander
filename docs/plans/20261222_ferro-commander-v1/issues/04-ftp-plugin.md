# 04. FTP plugin

FTP and FTPS (explicit, implicit), passive and active mode, connection pool,
`MLSD` with `LIST` fallback, legacy file-name encodings, resume.

Tests
- Unit: listing parsers, encodings
- Integration: against `vsftpd`, plain and TLS, loaded through the plugin host

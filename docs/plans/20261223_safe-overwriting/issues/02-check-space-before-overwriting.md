# 02. Check the space before overwriting, and allow overwriting directly

A new version of a file is written next to the old one, which needs room for
both. Before each replacement the free space is compared with that. If it is too
small, the user chooses between trying it anyway, writing right over the old
file, which needs room for the difference only, and skipping the file.

- Unknown space (FTP) stops nothing
- The same question can be asked for files above a size given with the job
- Writing over the old file is not offered if it does not fit either, if the old
  file is a link, or if both may be the same file
- An interrupted file is removed, so that it does not look complete
- Links are replaced in one step too

Tests
- Jobs on a volume of a few bytes: every answer, for one file and for all
- The size limit, exactly at and above it
- Interruptions, cancelling, unreadable sources and protected targets
- Hard links and folders that are reached in two ways

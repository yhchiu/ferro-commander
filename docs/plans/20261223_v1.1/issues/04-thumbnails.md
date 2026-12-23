# 04. Make thumbnails and keep them

The groundwork for the view with thumbnails: small pictures of picture files, made
in the background and kept on the disk.

- Every frame says which files it shows. Only those are worked on, so scrolling
  or changing the folder ends all other work, also in the middle of a file
- Threads: half as many as the processor has, at most 4
- Files with more than 128 MB, or 24 MB on servers, and pictures that need more
  than 384 MB of memory are left out. Broken pictures just have no thumbnail;
  "Refresh" tries again
- Kept in the cache folder of the user, which nobody else can look into. A
  thumbnail is only used if place, size and time of the file are the same
- 200 MB at most (setting); the ones that were not used for the longest time go
  first. 0 keeps none
- Files on servers are fetched only if the user wants that (setting, off)

Not now: thumbnails of videos, documents and folders.

Tests
- New versions, broken files, transparent pictures, files without a time
- The limit, and that files which are not ours stay
- Pictures that claim to be huge
- Scrolling through a server whose files never end

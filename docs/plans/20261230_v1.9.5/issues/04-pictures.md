# 04. Large pictures with less memory

- One common limit for all pictures that are being read: the viewer, those next to it, quick view
  and thumbnails. It is a quarter of the memory of the computer, but not more than 1 GiB, and
  256 MiB for programs with 32 bits
- Whoever wants more than is free waits. The picture that the user looks at comes first
- Pictures next to it are only read ahead if they take less than 128 MiB
- JPEG can be read in a half, a quarter or an eighth of its size, which is enough for thumbnails
  and often for the screen. PNG is made smaller row by row while it is read
- If there is room for the points of a picture, but not for as many again on the screen, it is
  shown with fewer points
- If a picture is too large, the message has its size in points, and how much memory it needs

Tests
- The peak of the memory with eight large thumbnails, and with a large picture next to a small one
- The order in which waiting pictures are read. One that fails gives its room back
- Pictures of each kind in small sizes look like before

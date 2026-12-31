# 06. Searching in archives that are in others

- An archive in another one is only copied once for each search, for its names and its contents
- Before the search begins, the program says how much it has to fetch and unpack, if that is more
  than the limit of ticket 02 of v1.9.4. The user can leave out archives in archives
- Copies go away as soon as the search is done with the archive

Done: which archives are in others is only known when the search gets there. So it looks into
everything else first, and then asks about the rest together. An archive that can be opened is
not searched like a text as well, which had fetched each of them once more. Many small ones
count together until they reach the limit.

Tests
- How much is fetched for a folder with two archives in archives: each one at most once
- Leaving them out, stopping in the middle, an archive that contains itself

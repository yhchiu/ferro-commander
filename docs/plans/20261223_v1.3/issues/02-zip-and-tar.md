# 02. Reading zip and tar

- A new plugin, `archive`, for zip, tar with gzip, bzip2, xz, Zstandard and lzip, and
  for single compressed files, which are shown as archives with one file
- The contents of the file say what it is, not its name. Endings only tell the program
  which files to try
- Files are read from wherever the archive is, in blocks, and only the parts that are
  needed. An open file is closed after a few seconds, so that drives can be removed
- Compressed tar archives are unpacked from the beginning. Small ones stay in memory, and
  larger ones go to a temporary file once somebody has gone back often enough
- Names that are not in UTF-8 are recognised by all names together and the language of the
  user. The encoding can also be chosen
- Passwords of zip archives, both the old kind and AES
- Symbolic links and hard links work inside of the archive. Files with holes in tar
  archives are complete
- Damaged tar archives show what can still be read, after a question
- Limits for what a file made on purpose can do: paths stay in the archive, sizes and
  checksums are verified, and names, folders and memory have a maximum

Headers of tar archives are read by the plugin itself. The library reads names of any
length into memory, and does not know all kinds of files with holes.

Tests
- The common checks have a new part for file systems that cannot be changed
- Every type and every method of zip with the common checks
- Names in Big5 and GBK, passwords, paths that lead outside, a zip file that claims to be
  small, long names, deep folders, archives that were cut off, and random damage
- Archives by GNU tar in four formats, bsdtar, Info-ZIP and 7-Zip, in
  `scripts/integration-tests.sh`

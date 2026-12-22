# 0004. Represent every path as a lossless string

Status: accepted

## Context

Linux file names are arbitrary bytes and Windows names may contain unpaired
surrogates, while plugins and the user interface want text. Lossy conversion
would make some files impossible to open, copy or delete, and a file manager is
exactly the tool people reach for to fix such names.

## Decision

`VPath` holds a normalised, absolute, `/`-separated string for every file
system. A byte that is not part of valid UTF-8 is mapped to a private-use
character in U+F780..=U+F7FF and mapped back when talking to the operating
system. A genuine character from that range is escaped byte by byte, which keeps
the mapping reversible for every input.

On Windows, `C:\Users` is `/C:/Users`, `\\server\share` is `/UNC/server/share`,
and `/` lists the drives.

## Consequences

- One path type serves local and remote file systems.
- Escaped characters are replaced by U+FFFD for display only.

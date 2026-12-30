# 10. Lists that need less memory

A list keeps 160 bytes for each file, and its name. An archive has them twice, in the plugin and
in the window. With a million files that is 568 MiB, and 785 MiB while they are copied. Lists
of folders have no limit at all.

- What most files do not have, such as the target of a link, takes no room if it is not there.
  Names are kept together instead of each one on its own
- Archives hand over one folder after the other, not everything at once
- Copying works through the folders as it goes, instead of reading all of them first. The total
  is counted at the same time and shown as "at least" until it is known
- From 2 million files in one folder on, the list ends there and says so

Tests
- An archive with a million files: less than 250 MiB, also while it is copied
- 100 000 files are listed, sorted and scrolled as fast as before, or faster
- Everything about lists, marks and jobs as before. Plugins of 1.9 still work

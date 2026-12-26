# 01. Checks for every push

- Pushes to `master` and pull requests start the checks again. Changes of documents only do
  not
- A newer push stops the checks of the one before it
- The actions of GitHub are the current ones: those of version 4 use a Node.js that GitHub
  has retired
- Packages are only kept if somebody starts the checks by hand, for three days. Pictures of
  the program are kept if a test fails

Tests
- A push starts all jobs, and all of them pass

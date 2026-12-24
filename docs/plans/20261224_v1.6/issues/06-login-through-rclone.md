# 06. Log in to Google Drive, OneDrive and Dropbox

- The service is chosen in the form, and the browser opens for the login
- The tokens are kept in the keyring if the user wants that, never in a file
- What a service needs besides the login: shared drives of Google, the libraries of a
  company at Microsoft, and a client ID of the user

Tests
- With a service that the test plays itself: logging in, giving up, refusing, tokens that
  are replaced while connected
- By the user, with real accounts

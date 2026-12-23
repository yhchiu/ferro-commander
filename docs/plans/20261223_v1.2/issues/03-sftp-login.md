# 03. SFTP: connecting and logging in

A new plugin with russh and russh-sftp. Neither needs a C library.

- The key of a server that is seen for the first time has to be confirmed. It is kept
  with the connection, together with the address it belongs to
- Servers in the `known_hosts` file of OpenSSH are trusted. The file is only read
- A key that has changed is refused, unless the user confirms the new one. The types
  of the known keys are asked for first, since servers have several keys
- Tried in this order, as far as the server allows it: the chosen key file, or a typed
  password, then the agent and the usual key files, and at last asking for a password
- Encrypted keys are unlocked only when the server would accept them. Formats: OpenSSH,
  PEM and PuTTY
- Servers can ask in their own words, in several steps, and want several proofs
- The user can take their time: if the server hangs up meanwhile, the plugin connects
  again and uses the answer
- When a server hangs up because of too many keys, it is tried again without them
- Agents: the socket of OpenSSH, the one of Windows 10 and later, and Pageant

Old algorithms with SHA-1 are offered last, for devices that know nothing better. Those
that are broken for encryption, such as CBC, are not offered.

Tests
- Known, unknown and changed keys, also from `known_hosts`
- With real servers: passwords, keys, agents, dialogs, two proofs, an impatient server,
  an old one
- In the window: the whole way with a new server, and again once it is known

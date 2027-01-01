# 02. Programs that take addresses

The program knows which of the others can open an address, and starts them with one.

- Linux: those with `%u` or `%U` in their entry, unless `X-KDE-Protocols` is there and has no
  `http`. With `%f` or `%F` they want files
- Windows: those with `UseUrl` or with `http` in `SupportedProtocols`, and players that are known
  to do it, by the names of their programs. These are VLC, mpv and MPC-HC at first. Others, such
  as MPC-BE, PotPlayer and SMPlayer, are added when their code or documentation says so
- The address takes the place of the file in the command line, and there is no folder to start in
- Players must not ask a proxy server for an address of this computer. So `no_proxy` gets
  `127.0.0.1`, next to what is in it already
- Apps from the Microsoft Store have no command line, so they get a copy

Tests
- Unit, with the entries of real programs: mpv, VLC, Totem, Celluloid, one from Flatpak, one that
  only takes files; on Windows those of VLC, mpv, Windows Media Player and a program with each of
  the two values
- Unit: command lines with an address, and `no_proxy` when there is none, when it has others, and
  when it has this one
- On Linux and in the automatic tests on a real Windows: a program gets the address as it is, and
  the variable with it

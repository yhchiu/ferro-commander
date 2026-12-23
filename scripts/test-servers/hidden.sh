#!/bin/sh
# Runs servers that can only be reached through proxy servers: an HTTP one on port 3128
# and a SOCKS5 one on port 1080. Everything else has to stay inside of the container,
# where the name of the servers is hidden.example.
set -eu
htpasswd -bc /servers/proxy.users tester proxy-secret 2>/dev/null
chmod 644 /servers/proxy.users
squid -N -f /servers/squid.conf &
microsocks -p 1080 -u tester -P proxy-secret >/dev/null 2>&1 &
exec /servers/start.sh

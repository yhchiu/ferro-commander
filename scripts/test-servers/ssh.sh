#!/bin/sh
# Starts SSH servers that want different proofs, and makes the keys for them. The
# keys are new every time. The tests find them in /keys, if a folder is mounted
# there, together with agents that belong to the user OWNER.
set -eu
mkdir -p /run/sshd /keys /servers/ssh /home/tester/.ssh
cd /keys
rm -f ./*
passphrase=not-a-secret

make() {
    name=$1
    shift
    ssh-keygen -q -C "$name" -f "$name" "$@"
}
make plain -t ed25519 -N ""
make locked -t ed25519 -N "$passphrase"
make old-format -t rsa -b 2048 -m PEM -N "$passphrase"
make for-agent -t ecdsa -N ""
make not-known -t ed25519 -N "$passphrase"
cat plain.pub locked.pub old-format.pub for-agent.pub >/home/tester/.ssh/authorized_keys
# The same key in the format of PuTTY.
echo "$passphrase" >/tmp/passphrase
puttygen locked -O private -o locked.ppk --old-passphrase /tmp/passphrase \
    --new-passphrase /tmp/passphrase
chown -R tester /home/tester/.ssh
chmod 700 /home/tester/.ssh

for name in first second; do
    ssh-keygen -q -t ed25519 -N "" -f "/servers/ssh/$name"
done
ssh-keygen -q -t rsa -b 2048 -N "" -f /servers/ssh/rsa

# serve PORT HOST_KEY OPTION=VALUE...
sftp=internal-sftp
serve() {
    port=$1 key=$2
    shift 2
    {
        printf '%s\n' "Port $port" "HostKey /servers/ssh/$key" "PidFile none" "UsePAM yes" \
            "MaxStartups 100" "LogLevel VERBOSE" "Subsystem sftp $sftp"
        for option in "$@"; do
            echo "$option" | tr = ' '
        done
    } >"/servers/ssh/$port.conf"
    /usr/sbin/sshd -f "/servers/ssh/$port.conf" -E "/servers/ssh/$port.log"
}
serve 2242 first HostKey=/servers/ssh/rsa
serve 2243 first PasswordAuthentication=no PubkeyAuthentication=no KbdInteractiveAuthentication=yes
serve 2244 first AuthenticationMethods=publickey,password
serve 2245 second LoginGraceTime=2 MaxAuthTries=2
serve 2246 rsa HostKeyAlgorithms=ssh-rsa \
    KexAlgorithms=diffie-hellman-group14-sha1 MACs=hmac-sha1 Ciphers=aes128-ctr
# Without the additions of OpenSSH, like many other servers.
sftp="internal-sftp -P posix-rename,statvfs,fstatvfs,hardlink,fsync,lsetstat,limits"
sftp=$sftp,expand-path,copy-data,home-directory,users-groups-by-id
serve 2247 first

# Agents answer only their own user.
for name in 1 2 3; do
    make "other-$name" -t ed25519 -N ""
done
chown -R "${OWNER:=0}" /keys
agent() {
    socket=/keys/$1
    shift
    setpriv --reuid "$OWNER" --clear-groups ssh-agent -a "$socket" >/dev/null
    SSH_AUTH_SOCK=$socket setpriv --reuid "$OWNER" --clear-groups ssh-add -q "$@"
}
agent agent other-1 for-agent
agent crowded-agent other-1 other-2 other-3

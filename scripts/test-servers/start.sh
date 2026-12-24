#!/bin/sh
# Runs every server in one container until one of them stops.
set -eu
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj /CN=ftp.example \
    -keyout /servers/server.pem -out /servers/certificate.pem 2>/dev/null
cat /servers/certificate.pem >>/servers/server.pem

mkdir -p /var/run/vsftpd/empty /srv/files /srv/public \
    /srv/ftp-mlsd /srv/ftp-big5 /srv/ftp-tls13 /srv/ftp-strict
chown tester /srv/files /srv/ftp-* /srv/small
echo hello >/srv/public/readme.txt
sed 's/^listen_port=.*/listen_port=2990/; s/=21\(0..\)$/=22\1/' /servers/vsftpd.conf \
    >/servers/implicit.conf
echo implicit_ssl=YES >>/servers/implicit.conf
printf 'not-a-secret\nnot-a-secret\n' | smbpasswd -s -a tester

vsftpd /servers/vsftpd.conf &
vsftpd /servers/implicit.conf &
python3 /servers/pyftpd.py 2122 23000 mlsd &
python3 /servers/pyftpd.py 2123 23100 big5 &
python3 /servers/pyftpd.py 2124 23200 tls13 &
python3 /servers/pyftpd.py 2125 23300 strict &
smbd --foreground --no-process-group --configfile=/servers/smb.conf &
# Starts only if there is a port mapper, although nobody asks that here.
mkdir -p /srv/nfs/open /srv/nfs/strict /var/run/ganesha /var/lib/nfs/ganesha
chmod 777 /srv/nfs/*
rpcbind
ganesha.nfsd -F -L STDOUT -f /servers/nfs.conf &

mkdir -p /srv/webdav/page /srv/webdav/files /srv/webdav/small
echo hello >/srv/webdav/page/index.html
chown -R tester /srv/webdav
htpasswd -bc /servers/webdav.basic tester not-a-secret 2>/dev/null
digest=$(printf tester:files:not-a-secret | md5sum | cut -d' ' -f1)
echo "tester:files:$digest" >/servers/webdav.digest
apache2 -DFOREGROUND -f /servers/webdav.conf &

/servers/s3.sh
/servers/ssh.sh
echo ready
wait

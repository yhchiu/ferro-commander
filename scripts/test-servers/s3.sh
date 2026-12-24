#!/bin/sh
# Runs servers for S3: versitygw without and with encryption, on ports 7070 and 7443, and
# Garage on port 3900, which has another region and other ideas about many details.
set -eu
mkdir -p /srv/s3/files /srv/s3/small /srv/garage
export ROOT_ACCESS_KEY=tester ROOT_SECRET_KEY=not-a-secret
versitygw --quiet --port :7070 posix /srv/s3 >/dev/null &
versitygw --quiet --port :7443 --cert /servers/certificate.pem --key /servers/server.pem \
    posix /srv/s3 >/dev/null &

GARAGE_DEFAULT_ACCESS_KEY=GK$(printf %024d 1)
GARAGE_DEFAULT_SECRET_KEY=$(printf %064d 1)
export GARAGE_DEFAULT_ACCESS_KEY GARAGE_DEFAULT_SECRET_KEY GARAGE_DEFAULT_BUCKET=files
garage --config /servers/garage.toml server --single-node --default-bucket \
    >/dev/null 2>&1 &
for port in 7070 7443 3900; do
    for _ in $(seq 50); do
        openssl s_client -connect "127.0.0.1:$port" </dev/null 2>&1 | grep -q ^CONNECTED && break
        sleep 0.1
    done
done

# Servers for the integration tests of the network plugins. Not for any other
# use: the account and its password are public.
FROM versity/versitygw:v1.12.0 AS versitygw
FROM dxflrs/garage:v2.3.0 AS garage
FROM rclone/rclone:1.75.2 AS rclone
FROM debian:12-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends vsftpd samba openssl python3-openssl python3-pyftpdlib \
        openssh-server openssh-client putty-tools nfs-ganesha nfs-ganesha-vfs rpcbind \
        apache2 apache2-utils squid microsocks \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home tester \
    && echo tester:not-a-secret | chpasswd
COPY --from=versitygw /usr/local/bin/versitygw /usr/local/bin/
COPY --from=garage /garage /usr/local/bin/
# The oldest version that the plugin accepts. The tests take it from here.
COPY --from=rclone /usr/local/bin/rclone /usr/local/bin/
COPY start.sh ssh.sh s3.sh hidden.sh nfs.conf webdav.conf squid.conf vsftpd.conf smb.conf \
    garage.toml pyftpd.py /servers/
CMD ["/servers/start.sh"]

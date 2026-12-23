# Servers for the integration tests of the network plugins. Not for any other
# use: the account and its password are public.
FROM debian:12-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends vsftpd samba openssl python3-openssl python3-pyftpdlib \
        openssh-server openssh-client putty-tools nfs-ganesha nfs-ganesha-vfs rpcbind \
        apache2 apache2-utils squid microsocks \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home tester \
    && echo tester:not-a-secret | chpasswd
COPY start.sh ssh.sh hidden.sh nfs.conf webdav.conf squid.conf vsftpd.conf smb.conf \
    pyftpd.py /servers/
CMD ["/servers/start.sh"]

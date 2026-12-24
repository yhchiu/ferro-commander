# A small system for the virtual machine that tests drives.
ARG IMAGE=debian:13
FROM $IMAGE
RUN if grep -q '^VERSION_ID="10"' /etc/os-release; then \
        printf 'deb http://archive.debian.org/%s main\n' \
            'debian buster' 'debian-security buster/updates' > /etc/apt/sources.list; \
        more=libblockdev-crypto2; \
    fi \
    && apt-get -o Acquire::Check-Valid-Until=false update \
    && apt-get install -y --no-install-recommends \
        cpio cryptsetup-bin dbus e2fsprogs kmod linux-image-amd64 udev udisks2 $more \
    && rm -rf /var/lib/apt /usr/share/doc /usr/share/locale /usr/share/man \
    && cd /lib/modules/*/kernel && rm -rf sound net drivers/net drivers/gpu drivers/media \
    && depmod "$(basename "$(dirname "$PWD")")"
COPY init /init

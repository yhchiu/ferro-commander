# Debian 10, the oldest system the package has to work on. Programs built here
# need no newer C library than Debian 10 has.
FROM debian:10
RUN printf 'deb http://archive.debian.org/%s main\n' \
        'debian buster' 'debian-security buster/updates' > /etc/apt/sources.list \
    && apt-get -o Acquire::Check-Valid-Until=false update \
    && apt-get install -y --no-install-recommends \
        dpkg-dev fakeroot gcc libc6-dev make perl python3

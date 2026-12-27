# Builds Linux players for both processors.
#
# Debian 11 because a program runs on the glibc it was linked against and on
# every later one: 2.31 covers Ubuntu 20.04, Debian 11, RHEL 9 and newer.
#
# The image is native to the machine that builds it and cross-compiles when the
# target is the other processor, because emulating a whole build is several
# times slower. There is one image per target: libxdo-dev cannot be installed
# for two processors at once.
FROM debian:11

# amd64 or arm64, in Debian's spelling.
ARG FOR_ARCH
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

# Debian 11 no longer gets updates and its mirrors are being emptied, so the
# packages come from Debian's archive, frozen on one day.
ARG SNAPSHOT=20260824T000000Z
RUN set -eux; \
    for suite in "debian bullseye" "debian-security bullseye-security" "debian bullseye-updates"; do \
        set -- $suite; \
        echo "deb [check-valid-until=no] http://snapshot.debian.org/archive/$1/$SNAPSHOT $2 main"; \
    done > /etc/apt/sources.list; \
    echo 'Acquire::Retries "5";' > /etc/apt/apt.conf.d/80-retries

COPY packages.txt /tmp/packages.txt
RUN set -eux; \
    case "$FOR_ARCH" in \
        amd64) gnu=x86-64-linux-gnu ;; \
        arm64) gnu=aarch64-linux-gnu ;; \
        *) echo "FOR_ARCH must be amd64 or arm64" >&2; exit 1 ;; \
    esac; \
    dpkg --add-architecture "$FOR_ARCH"; \
    apt-get update; \
    apt-get install -y --no-install-recommends \
        ca-certificates curl git cmake make pkg-config wayland-protocols \
        gcc g++ libc6-dev "gcc-$gnu" "g++-$gnu" "libc6-dev:$FOR_ARCH" \
        $(sed -e '/^#/d' -e '/^$/d' -e "s/\$/:$FOR_ARCH/" /tmp/packages.txt); \
    rm -rf /var/lib/apt/lists/*

ARG RUST_VERSION=stable
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path \
        --profile minimal --component rustfmt,clippy --default-toolchain "$RUST_VERSION" \
        --target x86_64-unknown-linux-gnu,aarch64-unknown-linux-gnu

# Both compilers are named with their full prefix, so the same settings are
# right whichever processor the image itself runs on.
ENV CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_x86_64_unknown_linux_gnu=x86_64-linux-gnu-gcc \
    CXX_x86_64_unknown_linux_gnu=x86_64-linux-gnu-g++ \
    AR_x86_64_unknown_linux_gnu=x86_64-linux-gnu-ar \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++ \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar \
    PKG_CONFIG_ALLOW_CROSS=1 \
    PKG_CONFIG_LIBDIR_x86_64_unknown_linux_gnu=/usr/lib/x86_64-linux-gnu/pkgconfig:/usr/share/pkgconfig \
    PKG_CONFIG_LIBDIR_aarch64_unknown_linux_gnu=/usr/lib/aarch64-linux-gnu/pkgconfig:/usr/share/pkgconfig

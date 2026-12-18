#!/bin/sh
# Test-only. This runs as an unprivileged user of an emulated Linux host.
# The official Bubblewrap binary must isolate this inner process as well.
set -eu
test "$(id -u)" = 1000
test -r /private-marker
test -r /sbin/tool-suite
test -x /usr/bin/bwrap
/usr/bin/bwrap --version
/usr/bin/bwrap --unshare-all --die-with-parent --new-session --cap-drop ALL \
    --dev /dev --proc /proc --tmpfs /tmp \
    --ro-bind /lib /lib --ro-bind /usr/lib /usr/lib --ro-bind /bin/busybox /busybox \
    --chdir /tmp -- /busybox sh -ec '
    test ! -e /private-marker
    test ! -e /sbin/tool-suite
    test ! -e /dev/vda
    test ! -e /proc/1/root/private-marker
    test ! -e /etc/passwd
    test ! -e /work
    test ! -e /weights.gguf
    test ! -e /dev/kvm
    test ! -e /sys/class/net/eth0
    test ! -w /lib
    test -w /tmp
    '
echo 'Conflux Bubblewrap isolation passed'
if [ -e /weights.gguf ]; then
    test -r /weights.gguf
    echo 'Starting the x86-64 offline model benchmark'
    /sbin/confluxd benchmark /sbin/conflux-model /weights.gguf --threads 2 > /tmp/benchmark.json
    cat /tmp/benchmark.json
    grep -q '"generated": [1-9]' /tmp/benchmark.json
    echo 'Conflux Linux inference benchmark passed'
fi

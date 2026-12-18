#!/bin/sh
# Test-only init process in a microvm with no network or host directories.
set -eu
umask 077
export PATH=/bin:/sbin
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t tmpfs -o size=128m tmpfs /tmp
export TMPDIR=/tmp HOME=/tmp
export CONFLUX_HOME=/tmp/node CONFLUX_KEY_FILE=/tmp/device
# File limits can be set at a parent service slice. The helper has
# different cgroups for Firecracker. This controller governs only the daemon.
cg=/sys/fs/cgroup
mount -t cgroup2 cgroup2 "$cg"
echo +memory >"$cg/cgroup.subtree_control"
mkdir "$cg/team"
echo +memory >"$cg/team/cgroup.subtree_control"
mkdir "$cg/team/worker"
echo 402653184 >"$cg/team/worker/memory.max"
echo 268435456 >"$cg/team/memory.high"
start_service() {
    sh -ec 'echo $$ >/sys/fs/cgroup/team/worker/cgroup.procs; exec confluxd serve --offline' &
    service=$!
    for i in $(/bin/busybox seq 1 100); do
        if [ -S "$CONFLUX_HOME/control.sock" ]; then return 0; fi
        sleep 0.2
    done
    exit 1
}
check_memory() {
    for attempt in $(seq 1 30); do
        confluxd status --project "$project" >/tmp/readings
        if grep -q "\"limit_mib\": $1," /tmp/readings &&
            grep -q "\"total_mib\": $1" /tmp/readings &&
            grep -q '"unavailable": false' /tmp/readings; then
            if grep -q '/sys/fs/cgroup/team' /tmp/readings; then exit 1; fi
            return 0
        fi
        sleep .25
    done
    grep -E 'memory_pressure|limit_mib|unavailable|total_mib|remaining_mib|free_mib' /tmp/readings
    exit 1
}
echo 'Checking read-only Linux preflight'
confluxd doctor --verify >/tmp/doctor
test ! -e "$CONFLUX_HOME" && test ! -e "$CONFLUX_KEY_FILE"
grep -q '"hypervisor": "Firecracker"' /tmp/doctor
grep -q '"host_present": false' /tmp/doctor
grep -q '"image_present": false' /tmp/doctor
grep -q '"host_limits": null' /tmp/doctor
echo 'Checking Linux host resource inventory'
# The isolated initramfs has no host mount or privileged VM service. Check
# only the group-readable inventory exposed by the installer.
/bin/busybox mkdir -p /var/lib/conflux/image
inventory=/var/lib/conflux/image/host-limits.json
echo '{"cores":3,"memory_mib":2048,"disk_mib":16384,"pids":256,"seconds":1800}' >"$inventory"
/bin/busybox chmod 0666 "$inventory"
confluxd doctor >/tmp/untrusted
grep -q '"host_limits": null' /tmp/untrusted
/bin/busybox chmod 0444 "$inventory"
confluxd doctor >/tmp/limited
grep -q '"host_limits": {' /tmp/limited
grep -q '"disk_mib": 16384' /tmp/limited
grep -q '"memory_mib": 2048' /tmp/limited
grep -q '"host_present": false' /tmp/limited
test ! -e "$CONFLUX_HOME" && test ! -e "$CONFLUX_KEY_FILE"
echo 'Checking Linux identity and storage'
confluxd init >/tmp/identity
start_service
confluxd create --name "Offline project" --vision "Linux migration" >/tmp/project
project=$(sed -n 's/^  "project": "\([a-f0-9]*\)".*/\1/p' /tmp/project)
test -n "$project"
echo 'Checking live v2 memory bounds in a nested service'
check_memory 256
echo max >"$cg/team/memory.high"
check_memory 384
echo 234881024 >"$cg/team/memory.high"
check_memory 224
confluxd objective "$project" "Verify a private railway schedule" >/dev/null
echo '{"op":"doctor"}' | confluxd request - >/tmp/quick
grep -q '"verify": false' /tmp/quick
confluxd stop >/dev/null
confluxd backup /tmp/archive >/dev/null
if grep -q 'railway schedule' /tmp/archive; then exit 1; fi
confluxd shutdown >/dev/null
wait "$service"
echo 'Restoring Linux node in a second profile'
export CONFLUX_HOME=/tmp/restore
confluxd restore /tmp/archive >/dev/null
start_service
confluxd identity >/tmp/identity2
cmp /tmp/identity /tmp/identity2
check_memory 224
confluxd status --project "$project" >/tmp/state
grep -q 'Verify a private railway schedule' /tmp/state
grep -q '"enabled": false' /tmp/state
grep -q '"host_limits": {' /tmp/state
grep -q '"disk_mib": 16384' /tmp/state
confluxd shutdown >/dev/null
wait "$service"
echo 'Conflux Linux node restored and verified'
exec /bin/busybox poweroff -f

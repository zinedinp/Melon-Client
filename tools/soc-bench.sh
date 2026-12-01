#!/usr/bin/env bash
# Measures Melon on an APU/SoC machine (made for the Snapdragon X Plus with
# Gentoo, Mesa turnip and the msm kernel driver, runs on any Linux)

set -u

ROOT=$(pwd)
if [[ ! -f "$ROOT/Cargo.toml" || ! -d "$ROOT/crates/melon-base" ]]; then
    echo "Run this from the Melon-Client checkout." >&2
    exit 1
fi

QUICK=0
ONLY=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --quick) QUICK=1 ;;
        --only) ONLY="$2"; shift ;;
        *) echo "unknown option $1" >&2; exit 1 ;;
    esac
    shift
done

STAMP=$(date +%Y%m%d-%H%M%S)
NAME="melon-soc-$(hostname -s 2>/dev/null || echo host)-$STAMP"
OUT="$ROOT/target/soc-bench/$NAME"
mkdir -p "$OUT"/{info,runs,samples,bench,perf,logs}
MELON="$ROOT/target/fast/melon"
COOL_C=${COOL_C:-50}        # wait for every thermal zone below this
COOL_MAX=${COOL_MAX:-240}   # but no longer than this many seconds
STARTED=$(date +%s)
touch "$OUT/.start"

log() { echo "[$(date +%H:%M:%S)] $*" | tee -a "$OUT/progress.log"; }
have() { command -v "$1" >/dev/null 2>&1; }
# `--only` takes one group or several, comma-separated (`--only info,sysmem`).
want() { [[ -z "$ONLY" || ",$ONLY," == *",$1,"* ]]; }
save() { local file=$1; shift; { "$@"; } >"$OUT/info/$file" 2>&1 || true; }

# ---------------------------------------------------------------- info

collect_info() {
    log "info: system"
    save uname.txt uname -a
    save os-release.txt cat /etc/os-release
    save cmdline.txt cat /proc/cmdline
    save model.txt cat /proc/device-tree/model
    save cpuinfo.txt cat /proc/cpuinfo
    save lscpu.txt lscpu
    save lscpu-caches.txt lscpu -C
    save meminfo.txt cat /proc/meminfo
    save modules.txt lsmod
    save rust.txt sh -c 'rustc -Vv; cargo -V'
    save gpu-nodes.txt sh -c 'for f in /sys/bus/platform/devices/*/of_node/compatible; do
        c=$(tr "\0" " " <"$f"); case "$c" in *adreno*|*mdss*|*gpu*) echo "$f: $c";; esac; done'
    save firmware.txt sh -c 'ls -la /lib/firmware/qcom /lib/firmware/qcom/* 2>/dev/null | head -200'
    save cpufreq.txt sh -c 'for p in /sys/devices/system/cpu/cpufreq/policy*; do
        echo "$p cpus=$(cat $p/related_cpus) gov=$(cat $p/scaling_governor)" \
             "min=$(cat $p/scaling_min_freq) max=$(cat $p/scaling_max_freq)" \
             "avail=$(cat $p/scaling_available_frequencies 2>/dev/null)"; done'
    save devfreq.txt sh -c 'for d in /sys/class/devfreq/*; do
        echo "$d gov=$(cat $d/governor) cur=$(cat $d/cur_freq)" \
             "min=$(cat $d/min_freq) max=$(cat $d/max_freq)" \
             "avail=$(cat $d/available_frequencies 2>/dev/null)"; done'
    save thermal.txt sh -c 'for z in /sys/class/thermal/thermal_zone*; do
        echo "$z $(cat $z/type) $(cat $z/temp)"; done'
    save power-supply.txt sh -c 'for p in /sys/class/power_supply/*; do echo "== $p"; cat $p/uevent; done'
    save perf-paranoid.txt cat /proc/sys/kernel/perf_event_paranoid
    have vulkaninfo && { save vulkaninfo.txt vulkaninfo; save vulkaninfo-summary.txt vulkaninfo --summary; }
    have portageq && save versions.txt sh -c 'for p in media-libs/mesa sys-kernel/linux-firmware \
        llvm-core/clang llvm-core/lld media-libs/vulkan-loader media-libs/vulkan-layers; do
        echo "$p: $(portageq best_version / "$p")"; done'
    have eglinfo && save eglinfo.txt eglinfo -B
    have emerge && save emerge-info.txt emerge --info
    have equery && save mesa-use.txt equery uses media-libs/mesa
    have xrandr && save xrandr.txt xrandr
    have wlr-randr && save wlr-randr.txt wlr-randr
    have perf && save perf-list.txt perf list
    sudo -n true 2>/dev/null && {
        save dmidecode-17.txt sudo -n dmidecode -t 17
        save dmesg-gpu.txt sh -c 'sudo -n dmesg | grep -i -E "msm|adreno|drm|gpu|iommu|firmware" | tail -300'
    }
    git -C "$ROOT" log -1 --format='%H %s' >"$OUT/info/melon-commit.txt" 2>&1
    git -C "$ROOT" status --short >>"$OUT/info/melon-commit.txt" 2>&1
}

# ---------------------------------------------------------------- build

build() {
    log "build: melon (profile fast)"
    local t=$(date +%s)
    if ! cargo build --profile fast --bin melon >"$OUT/runs/build.log" 2>&1; then
        log "build failed, see runs/build.log"
        return 1
    fi
    echo "build seconds: $(( $(date +%s) - t ))" >>"$OUT/runs/build.log"
}

# The workspace's tests on this CPU (the Vulkan checks need media-libs/vulkan-layers),
# and the micro benchmarks.
check() {
    log "build: tests (correctness on this CPU)"
    cargo test --profile fast --workspace --no-fail-fast >"$OUT/runs/tests.log" 2>&1 \
        || log "tests failed, see runs/tests.log"
    log "build: micro benchmarks"
    cargo test --profile fast -p melon-world --lib column_cull_speed -- --ignored --nocapture \
        >"$OUT/runs/micro-column-cull.log" 2>&1
}

# ---------------------------------------------------------------- sampler

# The drm-* keys of process $1's busiest DRM fd: the display's fd comes first
# and stays at zero, the GPU's render node has the engine time.
drm_info() {
    local pid=$1 fd busy=-1 best="" ns
    for fd in /proc/$pid/fdinfo/*; do
        grep -q '^drm-driver:' "$fd" 2>/dev/null || continue
        ns=$(awk '/^drm-engine-gpu:/{print $2}' "$fd" 2>/dev/null)
        if (( ${ns:-0} > busy )); then busy=${ns:-0}; best=$fd; fi
    done
    [[ -n "$best" ]] || return
    grep -E '^drm-(driver|engine|cycles|curfreq|maxfreq|total|resident|active|purgeable|shared)' "$best" \
        | awk '{gsub(":", "", $1); printf "%s=%s%s ", $1, $2, $3}'
}

# Samples once a second while process $1 lives, into $2.
sample() {
    local pid=$1 file=$2 zones policies gpu bat
    zones=$(ls -d /sys/class/thermal/thermal_zone* 2>/dev/null)
    policies=$(ls -d /sys/devices/system/cpu/cpufreq/policy* 2>/dev/null)
    gpu=$(ls -d /sys/class/devfreq/*gpu* 2>/dev/null | head -1)
    bat=$(grep -l '^POWER_SUPPLY_TYPE=Battery' /sys/class/power_supply/*/uevent 2>/dev/null | head -1)
    bat=${bat%/uevent}
    {
        printf 't_s,cpu_khz(%s),gpu_hz,temp_max_mC,temps_mC,bat_status,bat_uW,bat_uWh,mem_avail_kB,rss_kB,pss_kB,cpu_ticks,drm\n' \
            "$(for p in $policies; do printf '%s ' "${p##*/}"; done)"
        local t0=$(date +%s.%N)
        while kill -0 "$pid" 2>/dev/null; do
            local now cpu temps max g st pw wh avail rss pss ticks
            now=$(awk -v a="$(date +%s.%N)" -v b="$t0" 'BEGIN{printf "%.1f", a-b}')
            cpu=$(for p in $policies; do printf '%s ' "$(cat $p/scaling_cur_freq 2>/dev/null)"; done)
            temps=$(for z in $zones; do printf '%s ' "$(cat $z/temp 2>/dev/null)"; done)
            max=$(echo $temps | tr ' ' '\n' | sort -n | tail -1)
            g=$([[ -n "$gpu" ]] && cat "$gpu/cur_freq" 2>/dev/null)
            st=""; pw=""; wh=""
            if [[ -n "$bat" ]]; then
                st=$(cat "$bat/status" 2>/dev/null)
                pw=$(cat "$bat/power_now" 2>/dev/null)
                # The charge left: its drop over a run is the energy where power_now reads 0.
                wh=$(cat "$bat/energy_now" 2>/dev/null)
                if [[ -z "$pw" ]]; then
                    pw=$(awk -v i="$(cat $bat/current_now 2>/dev/null)" -v v="$(cat $bat/voltage_now 2>/dev/null)" \
                        'BEGIN{if (i != "" && v != "") printf "%.0f", i * v / 1e6}')
                fi
            fi
            avail=$(awk '/^MemAvailable/{print $2}' /proc/meminfo)
            rss=$(awk '/^VmRSS/{print $2}' /proc/$pid/status 2>/dev/null)
            pss=$(awk '/^Pss:/{print $2}' /proc/$pid/smaps_rollup 2>/dev/null)
            ticks=$(awk '{print $14 + $15}' /proc/$pid/stat 2>/dev/null)
            printf '%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s,%s\n' "$now" "$cpu" "$g" "$max" "$temps" \
                "$st" "$pw" "$wh" "$avail" "$rss" "$pss" "$ticks" "$(drm_info "$pid")"
            sleep 1
        done
    } >"$file"
}

# ---------------------------------------------------------------- runs

# Waits until the machine has cooled down (all zones below COOL_C).
cool() {
    local waited=0 max
    while (( waited < COOL_MAX )); do
        max=$(cat /sys/class/thermal/thermal_zone*/temp 2>/dev/null | sort -n | tail -1)
        [[ -z "$max" || "$max" -lt $(( COOL_C * 1000 )) ]] && break
        sleep 5; waited=$(( waited + 5 ))
    done
    echo "cooled ${waited}s, hottest zone ${max:-?} m°C" >>"$OUT/progress.log"
}

# run NAME "ENV=a ENV2=b" "melon bench args" [wrapper...]
# One bench run with its sampler; NOCOOL=1 skips the cool-down before it.
run() {
    local name=$1 envs=$2 args=$3; shift 3
    [[ "${NOCOOL:-0}" == 1 ]] || cool
    log "run $name: ${envs:-default} $args ${*:-}"
    local t=$(date +%s)
    # shellcheck disable=SC2086
    env $envs "$@" "$MELON" --bench --label "$name" --out "$OUT/bench" $args \
        >"$OUT/runs/$name.log" 2>&1 &
    local wrapper=$!
    sleep 2
    local pid
    pid=$(pgrep -n -x melon || echo "$wrapper")
    sample "$pid" "$OUT/samples/$name.csv" &
    local sampler=$!
    wait "$wrapper"
    local status=$?
    wait "$sampler" 2>/dev/null
    local json
    json=$(ls "$OUT/bench/$name"-*.json 2>/dev/null | tail -1)
    log "run $name: exit $status, $(( $(date +%s) - t ))s, ${json:+summary written}${json:-NO SUMMARY}"
    [[ -n "$json" ]]
}

RD=12
scale() {
    local rds=(8 12 16 24 32)
    (( QUICK )) && rds=(12)
    for rd in "${rds[@]}"; do run "calm-rd$rd" "" "--render-distance $rd"; done
    run "active-rd$RD" "" "--scene active --render-distance $RD"
    (( QUICK )) || run "active-rd24" "" "--scene active --render-distance 24"
}

upload() {
    run "nodirect-rd$RD" "MELON_NO_DIRECT_UPLOAD=1" "--render-distance $RD"
    (( QUICK )) || run "nodirect-rd24" "MELON_NO_DIRECT_UPLOAD=1" "--render-distance 24"
}

# turnip. Melon renders untiled (TU_DEBUG=sysmem) by default; TU_DEBUG= (empty)
# gives turnip its own choice back, which picked tiled (GMEM) at 2.8 times the frame
# time. TU_AUTOTUNE_ALGO (newer Mesa) is the autotuner's own switch. noubwc = no
# framebuffer compression, nolrz = no low-resolution Z; perf logs why the driver
# falls back (its stderr lands in the run's log).
tiler() {
    run "tu-auto-rd$RD" "TU_DEBUG=" "--render-distance $RD"
    run "tu-gmem-rd$RD" "TU_DEBUG=gmem" "--render-distance $RD"
    run "at-prefer-sysmem-rd$RD" "TU_AUTOTUNE_ALGO=prefer_sysmem" "--render-distance $RD"
    (( QUICK )) && return
    run "tu-auto-rd24" "TU_DEBUG=" "--render-distance 24"
    run "at-profiled-rd$RD" "TU_AUTOTUNE_ALGO=profiled" "--render-distance $RD"
    run "tu-noubwc-rd$RD" "TU_DEBUG=sysmem,noubwc" "--render-distance $RD"
    run "tu-nolrz-rd$RD" "TU_DEBUG=sysmem,nolrz" "--render-distance $RD"
    run "tu-perf-rd$RD" "TU_DEBUG=sysmem,perf" "--render-distance $RD"
}

draw() {
    run "occlusion-rd$RD" "MELON_OCCLUSION=1" "--render-distance $RD"
    run "noexpand-rd$RD" "MELON_NO_EXPAND=1" "--render-distance $RD"
    run "nomultidraw-rd$RD" "MELON_NO_MULTIDRAW=1" "--render-distance $RD"
    (( QUICK )) && return
    run "occlusion-rd24" "MELON_OCCLUSION=1" "--render-distance 24"
    run "nomultidraw-rd24" "MELON_NO_MULTIDRAW=1" "--render-distance 24"
    run "noexpand-rd24" "MELON_NO_EXPAND=1" "--render-distance 24"
    run "nosmartcull-rd$RD" "MELON_NO_SMART_CULL=1" "--render-distance $RD"
}

# With the GPU three times as fast the CPU may now set the limit: also at 24.
cpu() {
    run "simd-scalar-rd$RD" "MELON_SIMD=scalar" "--render-distance $RD"
    (( QUICK )) || run "simd-scalar-rd24" "MELON_SIMD=scalar" "--render-distance 24"
    have taskset || return
    run "cores4-rd$RD" "" "--render-distance $RD" taskset -c 0-3
    (( QUICK )) && return
    run "cores2-rd$RD" "" "--render-distance $RD" taskset -c 0-1
    run "cores4-rd24" "" "--render-distance 24" taskset -c 0-3
    run "cores2-rd24" "" "--render-distance 24" taskset -c 0-1
}

compat() {
    run "vulkan10-rd8" "MELON_VULKAN=1.0" "--render-distance 8"
    (( QUICK )) || run "vulkan12-rd8" "MELON_VULKAN=1.2" "--render-distance 8"
}

# Power per frame: meaningful on battery (the sampler records the status).
energy() {
    run "cap60-rd$RD" "" "--render-distance $RD --fps-cap 60"
    (( QUICK )) || run "cap30-rd$RD" "" "--render-distance $RD --fps-cap 30"
}

# Three runs back to back without cooling: throttling under a long session.
soak() {
    local n=3
    (( QUICK )) && n=1
    for i in $(seq 1 $n); do NOCOOL=1 run "soak$i-rd16" "" "--render-distance 16"; done
}

profile() {
    have perf || { log "perf: not installed, skipped"; return; }
    run "perfstat-rd$RD" "" "--render-distance $RD" \
        perf stat -d -o "$OUT/perf/stat-rd$RD.txt" --
    run "perfrec-rd$RD" "" "--render-distance $RD" \
        perf record -F 499 -o "$OUT/perf/rec-rd$RD.data" --
    if [[ -f "$OUT/perf/rec-rd$RD.data" ]]; then
        perf report -i "$OUT/perf/rec-rd$RD.data" --stdio --no-children \
            --sort comm,dso,sym --percent-limit 0.3 >"$OUT/perf/report-by-thread.txt" 2>&1
        perf report -i "$OUT/perf/rec-rd$RD.data" --stdio --no-children \
            --sort sym --percent-limit 0.2 >"$OUT/perf/report-by-symbol.txt" 2>&1
        rm -f "$OUT/perf/rec-rd$RD.data"
    fi
}

# ---------------------------------------------------------------- main

log "out: $OUT"
want info && collect_info
# Always: the binary must match the checkout.
build || { log "no binary, stopping"; exit 1; }
want build && check
GROUPS_RUN=0
for g in scale upload tiler draw cpu compat energy soak perf; do
    want "$g" && GROUPS_RUN=1
done
if (( GROUPS_RUN )); then
    # A short first run: no summary means no assets or no GPU, so stop early.
    if ! NOCOOL=1 run "smoke-rd4" "" "--render-distance 4"; then
        log "the smoke run wrote no summary: check runs/smoke-rd4.log (assets? Vulkan?)"
    else
        want scale && scale
        want upload && upload
        want tiler && tiler
        want draw && draw
        want cpu && cpu
        want compat && compat
        want energy && energy
        want soak && soak
        want perf && profile
        [[ -z "$ONLY" ]] && run "calm-rd$RD-again" "" "--render-distance $RD"
    fi
fi

# Melon's own logs from this session (probe reports, the game logs).
find "$ROOT/logs" -maxdepth 2 -type f -newer "$OUT/.start" -exec cp {} "$OUT/logs/" \; 2>/dev/null
echo "total seconds: $(( $(date +%s) - STARTED ))" >>"$OUT/progress.log"
rm -f "$OUT/.start"

cd "$OUT/.." || exit 1
if have zstd; then
    tar -cf - "$NAME" | zstd -19 -T0 -q -o "$NAME.tar.zst"; ARCHIVE="$NAME.tar.zst"
elif have xz; then
    tar -cJf "$NAME.tar.xz" "$NAME"; ARCHIVE="$NAME.tar.xz"
else
    tar -czf "$NAME.tar.gz" "$NAME"; ARCHIVE="$NAME.tar.gz"
fi
log "archive: $(pwd)/$ARCHIVE ($(du -h "$ARCHIVE" | cut -f1))"

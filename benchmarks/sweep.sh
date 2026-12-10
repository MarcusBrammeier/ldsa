#!/usr/bin/env bash
# Reproducible encode sweep. One file at a time, warm each file before timing.
#
#   benchmarks/sweep.sh /path/to/dsf-corpus benchmarks/results.csv
#
# Environment:
#   LDSA        path to the scalar CLI (default: ldsa)
#   LDSA_FAST   path to the accelerated CLI (default: ldsa-fast)
#   THREADS     accelerated thread count (default: 6)
#
# CSV: file,config,source_bytes,output_bytes,ratio,seconds,mb_per_s.
# The temporary encode goes next to the output file, not to /tmp: on Linux /tmp
# is often RAM-backed, which would make the measured write path a memory copy.
set -euo pipefail

corpus=${1:?usage: sweep.sh CORPUS OUT.csv}
out=${2:-bench.csv}
ldsa=${LDSA:-ldsa}
fast=${LDSA_FAST:-ldsa-fast}
threads=${THREADS:-6}

outdir=$(cd "$(dirname "$out")" && pwd)
work=$(mktemp -d "$outdir/.ldsa-sweep.XXXXXX")
trap 'rm -rf "$work"' EXIT
tmp="$work/out.ldsa"

now_ns() {
    local v
    v=$(date +%s%N 2>/dev/null || true)
    case "$v" in
        '' | *N | *[!0-9]*) ;;
        *) printf '%s' "$v"; return 0 ;;
    esac
    # BSD/macOS date has no %N. Prefer a real sub-second clock; fall back to
    # whole seconds rather than refusing to run.
    if command -v python3 >/dev/null 2>&1; then
        python3 -c 'import time; print(int(time.time_ns()))'
    elif command -v perl >/dev/null 2>&1; then
        perl -MTime::HiRes=time -e 'printf "%.0f\n", time*1e9'
    else
        echo $(($(date +%s) * 1000000000))
    fi
}

file_size() {
    stat -c %s "$1" 2>/dev/null || stat -f %z "$1" 2>/dev/null || wc -c <"$1"
}

printf 'file,config,source_bytes,output_bytes,ratio,seconds,mb_per_s\n' >"$out"

run() {
    local file=$1 label=$2 outfile=$3
    shift 3
    cat "$file" >/dev/null
    local start end src dst
    start=$(now_ns)
    "$@" "$file" "$outfile" >/dev/null 2>&1
    end=$(now_ns)
    src=$(file_size "$file")
    dst=$(file_size "$outfile")
    awk -v f="$file" -v c="$label" -v b="$src" -v d="$dst" -v ns="$((end - start))" \
        'BEGIN { printf "\"%s\",%s,%d,%d,%.4f,%.3f,%.3f\n", f, c, b, d, b/d, ns/1e9, (ns > 0 ? b/1e6/(ns/1e9) : 0) }' >>"$out"
    rm -f "$outfile"
}

for file in "$corpus"/*.dsf; do
    [ -e "$file" ] || continue
    run "$file" "fast-1t" "$tmp" "$fast" --threads 1
    run "$file" "fast-${threads}t" "$tmp" "$fast" --threads "$threads"
    run "$file" "scalar-1t" "$tmp" "$ldsa" pack --frame-bytes 65536
    if command -v wavpack >/dev/null 2>&1; then
        for mode in h; do
            cat "$file" >/dev/null
            start=$(now_ns)
            wavpack "-$mode" -y -q -o "$work/out.wv" "$file" >/dev/null 2>&1
            end=$(now_ns)
            src=$(file_size "$file")
            dst=$(file_size "$work/out.wv")
            awk -v f="$file" -v c="wavpack-$mode" -v b="$src" -v d="$dst" -v ns="$((end - start))" \
                'BEGIN { printf "\"%s\",%s,%d,%d,%.4f,%.3f,%.3f\n", f, c, b, d, b/d, ns/1e9, (ns > 0 ? b/1e6/(ns/1e9) : 0) }' >>"$out"
            rm -f "$work/out.wv"
        done
    fi
done

echo "wrote $out"

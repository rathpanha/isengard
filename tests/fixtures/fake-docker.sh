#!/bin/sh
# Stand-in for `docker` in the Docker view tests. Link it into a scratch folder:
# it keeps `containers` (the `ps` output), logs every call to `calls`, and fails
# with the text of `fail` when that file exists.
dir=$(dirname "$0")
[ "$1" = --context ] && shift 2
echo "$@" | cut -c1-200 >>"$dir/calls"
if [ -f "$dir/fail" ]; then
    cat "$dir/fail" >&2
    exit 1
fi
case "$1" in
ps) cat "$dir/containers" ;;
start | stop)
    state=exited
    [ "$1" = start ] && state=running
    shift
    for id; do
        awk -F'\t' -v OFS='\t' -v id="$id" -v s="$state" '$1 == id { $4 = s } { print }' \
            "$dir/containers" >"$dir/next" && mv "$dir/next" "$dir/containers"
    done
    ;;
esac

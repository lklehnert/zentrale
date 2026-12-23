#!/bin/sh
# Unpack the legacy importer only for the duration of a migration.
set -eu
umask 077
tmp=$(mktemp -d)
trap 'rm -f -- "$tmp/import-duckdb"; rmdir -- "$tmp"' EXIT
gzip -dc /opt/zentrale/import-duckdb.gz > "$tmp/import-duckdb"
chmod 0700 "$tmp/import-duckdb"
"$tmp/import-duckdb" "$@"

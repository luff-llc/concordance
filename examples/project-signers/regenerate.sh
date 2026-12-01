#!/bin/sh
set -eu

cd "$(dirname "$0")"
keys=$(mktemp -d)
trap 'rm -rf "$keys"' EXIT
trap 'exit 1' HUP INT TERM
ssh-keygen -q -t ed25519 -N '' -C 'test-key' -f "$keys/authorized"
ssh-keygen -q -t ed25519 -N '' -C 'unknown-test-key' -f "$keys/unknown"

mkdir -p trusted authorized unknown revoked aliased out-of-scope

grant() {
    printf '[[signers]]\nprincipal = "%s"\npublic_key = "%s"\ndelegated_by = "sample-delegator"\nproject = "sample-project"\nrepo = "sample/pilot"\nactions = ["claim"]\nrevoked = %s\n' \
        "$1" "$2" "$3"
}

key=$(cat "$keys/authorized.pub")
grant sample-signer "$key" false > trusted/active.toml
grant sample-signer "$key" true > trusted/revoked.toml
{
    grant sample-signer "$key" false
    grant sample-alias "${key% *} alias-test-key" false
} > trusted/aliased.toml

for fixture in authorized unknown revoked aliased out-of-scope; do
    key=authorized
    action=claim
    if [ "$fixture" = unknown ]; then key=unknown; fi
    if [ "$fixture" = out-of-scope ]; then action=check; fi
    record="$fixture/record.toml"
    printf 'project = "sample-project"\nrepo = "sample/pilot"\naction = "%s"\n' "$action" > "$record"
    rm -f "$record.sig"
    ssh-keygen -q -Y sign -n concordance/project-record -f "$keys/$key" "$record"
done

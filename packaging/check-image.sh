#!/usr/bin/env bash
# Fails if an image, archive or folder holds what must never ship: source, a `.git` folder, a secret file, a key or
# token, a host build path. Run: `check-image.sh <image | archive | folder>`. `kind`: names an archive's format; the
# loop opens every nested one; `check`: reports a finder's hits; `keys`: private keys not in `check-image-keys.txt`.
# The patterns are split so this file never matches itself.
set -euo pipefail
export LC_ALL=C

target=${1:?usage: check-image.sh <image | archive | folder>}
canary='RMLX-CANARY-''7d41c9'
secrets='untrusted comment: minisign (encrypted )?secret'' key'
secrets+='|RW(RTY0|QAAE)I[y][A-Za-z0-9+/]{100}|[0-9]{8,10}:AA[A-Za-z0-9_-]{33}|gh[pousr]_[A-Za-z0-9]{36}'
nl='(?:\r?\n|(?:\\r)?\\n)'
pem="-----BEGIN [A-Z0-9 ]*PRIVATE"" KEY-----(?: *|(?:$nl[A-Za-z-]+: [^\r\n]*)*(?:$nl)+)[A-Za-z0-9+/=]{40}"
pem_block="$pem[A-Za-z0-9+/=\r\n\\\\]*+(?:-----END [A-Z0-9 ]*PRIVATE"" KEY-----)?"
build_paths='/usr/local/cargo/|/root/|/home/(?!buildozer/aports/)[^/]+/|[A-Za-z]:\\Users\\|/src/crates/|\.cargo[/\\]'
build_paths+='|git[/\\]checkouts'
declare -A known=()
keys_file=$(dirname "$0")/check-image-keys.txt
if [ -f "$keys_file" ]; then
    while read -r sum _; do
        [[ -z $sum || $sum = \#* ]] || known[$sum]=1
    done < "$keys_file"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/root
mkdir "$root"

if [ -d "$target" ]; then
    cp -R "$target/." "$root/"
elif [ -f "$target" ]; then
    cp "$target" "$root/"
else
    id=$(docker create "$target")
    trap 'docker rm "$id" >/dev/null; rm -rf "$work"' EXIT
    mkdir "$root/rootfs"
    docker export "$id" | tar -x -C "$root/rootfs" --anchored --exclude=dev --exclude=proc --exclude=sys
    docker history --no-trunc "$target" > "$root/history.txt"
fi

kind() {
    case $(od -An -tx1 -N4 "$1" | tr -d ' \n') in
        1f8b*) echo gzip ;;
        28b52ffd) echo zstd ;;
        504b0304) echo zip ;;
        *) [ "$(head -c 262 "$1" | tail -c 5 | tr -d '\0')" = ustar ] && echo tar ;;
    esac
}

opened=1
while [ $opened = 1 ]; do
    opened=0
    find "$root" -type f -print0 > "$work/files"
    while IFS= read -r -d '' file; do
        k=$(kind "$file") || continue
        mkdir "$file.d"
        case $k in
            gzip) gzip -dc "$file" > "$file.d/data" ;;
            zstd) zstd -qdc "$file" > "$file.d/data" ;;
            zip) unzip -qo "$file" -d "$file.d" ;;
            tar) if ! tar -xf "$file" -C "$file.d" 2> /dev/null; then
                    chmod -R u+rwX "$file.d"
                    [ -e "$file.d/.check-image-link" ] || : > "$file.d/.check-image-link"
                    tar -xf "$file" -C "$file.d" --skip-old-files --transform='s|.*|.check-image-link|RSh'
                fi ;;
        esac
        rm "$file"
        chmod -R u+rwX "$file.d"
        opened=1
    done < "$work/files"
done

failed=0
check() {
    local label=$1
    shift
    "$@" > "$work/hits"
    while IFS= read -r hit; do
        echo "check-image: $label: ${hit#"$root"/}"
        failed=1
    done < "$work/hits"
}
matches() { grep "$@" || [ $? = 1 ]; }
keys() {
    local file key
    matches -rlaPz -e "$pem" "$root" | while IFS= read -r file; do
        matches -aPzo -e "$pem_block" "$file" | while IFS= read -r -d '' key; do
            [ -n "${known[$(printf '%s' "$key" | sha256sum | cut -c1-64)]-}" ] || echo "$file"
        done | uniq
    done
}

check source find "$root" \( -name '*.rs' -o -name Cargo.toml -o -name megaapi.h -o -path '*cargo/git' \) -print
check 'git folder' find "$root" -name .git -print
check 'secret file' find "$root" \( -name config.toml -o -name config.env -o -name .env -o -name '*.pickle' \
    -o -name rclone.conf \) -print
check canary matches -rlaF -e "$canary" "$root"
check 'key or token' matches -rlaE -e "$secrets" "$root"
check 'key or token' keys
find "$root" -type f \( -name rmlx -o -name rmlx.exe \) -print0 > "$work/binaries"
while IFS= read -r -d '' binary; do
    check "build path in ${binary#"$root"/}" matches -aoP -m1 -e "$build_paths" "$binary"
done < "$work/binaries"

if [ $failed = 1 ]; then
    echo "check-image: $target holds what must not ship" >&2
    exit 1
fi
echo "check-image: $target is clean"

#!/bin/sh
# Installs typo3-rust for the user: the newest release in ~/.typo3-rust/versions, and a link to the
# program in a directory of the PATH. Without a release for this system it builds the source in
# ~/.typo3-rust/source. It uses no sudo and changes no file of the shell.
#
#   --from-source          build the source, also with TYPO3_RUST_FROM_SOURCE=1
#   --previous             back to the version before the last update
#   --no-build             end with status 3 when there is no release for this system
#
#   TYPO3_RUST_HOME        the directory, instead of ~/.typo3-rust
#   TYPO3_RUST_BIN         the directory for the link, instead of the first fitting one
#   TYPO3_RUST_RELEASES    the address of the releases, instead of the one on GitHub
#   TYPO3_RUST_REPOSITORY  build this repository, instead of the one on GitHub
#   TYPO3_RUST_BRANCH      build this branch, instead of main

set -eu

# Everything is in a function, so that a download that breaks off runs nothing.
main() {
    home=${TYPO3_RUST_HOME:-$HOME/.typo3-rust}
    releases=${TYPO3_RUST_RELEASES:-https://github.com/balatD/typo3-rust/releases}
    build=no may_build=yes back=no
    if [ -n "${TYPO3_RUST_FROM_SOURCE:-}${TYPO3_RUST_REPOSITORY:-}${TYPO3_RUST_BRANCH:-}" ]; then build=yes; fi

    colors
    for option in "$@"; do
        case $option in
            --from-source) build=yes ;;
            --no-build) may_build=no ;;
            --previous) back=yes ;;
            *) fail "Unknown option $option." "Use --from-source, --no-build or --previous." ;;
        esac
    done
    printf '\n  %sTYPO3%s %sRust%s\n\n' "$bold" "$reset" "$orange" "$reset"

    case $(uname -s) in
        Darwin | Linux) ;;
        *) fail "This system is not supported." "Use Linux, macOS or WSL." ;;
    esac
    mkdir -p "$home"
    home=$(cd "$home" && pwd -P)
    [ "$home" != / ] || fail "The directory of the tool cannot be /." "Set TYPO3_RUST_HOME to another one."
    source=$home/source
    chmod 700 "$home"

    if [ "$back" = yes ]; then
        go_back
    elif [ "$build" = yes ]; then
        from_source
        # `typo3-rust self update` builds the next version, too
        echo source >"$home/installed-from"
    elif install_release; then
        echo release >"$home/installed-from"
    elif [ "$may_build" = no ]; then
        step "There is no release for this system"
        exit 3
    else
        step "There is no release for this system, so it is built from source"
        from_source
    fi

    link
    printf '\n  %s✔%s Installed %s\n' "$green" "$reset" "$("$program" --version)"
    if [ "$on_path" = yes ]; then
        printf '  %s→%s Start with: typo3-rust\n' "$orange" "$reset"
    else
        printf '  %s→%s %s is not in your PATH. Add it, then start with: typo3-rust\n' "$orange" "$reset" "$bin"
        printf '      fish       fish_add_path %s\n' "$bin"
        printf '      zsh, bash  export PATH="%s:$PATH"    in ~/.zshrc or ~/.bashrc\n' "$bin"
    fi
    printf '  %s→%s Tab completion: typo3-rust help completions\n\n' "$orange" "$reset"
}

# A new directory for this run, removed at its end. It is in the directory of the user, because
# others can write to /tmp.
new_work() {
    mkdir -p "$home/versions"
    work=$(mktemp -d "$home/versions/.new.XXXXXX")
    trap 'rm -rf "${work:?}"' EXIT
    trap 'exit 130' HUP INT TERM
}

# Installs the newest release. Status 1 if there is none for this system; every other problem ends
# the script before anything that is installed has changed.
install_release() {
    target=$(target)
    [ -n "$target" ] || return 1
    new_work

    step "Looking for the newest release"
    status=0
    download "$releases/latest/download/SHA256SUMS" "$work/sums" || status=$?
    [ "$status" != 4 ] || return 1
    [ "$status" = 0 ] || no_download
    # The name becomes a path and an address, so nothing but a plain version is accepted
    line=$(grep -E "^[0-9a-f]{64}  typo3-rust-v[0-9]+\.[0-9]+\.[0-9]+-$target\.tar\.gz\$" "$work/sums") || return 1
    [ "$(printf '%s\n' "$line" | wc -l)" -eq 1 ] || fail "The release has two archives for this system." "Try again later."
    sum=${line%% *}
    file=${line##* }
    name=${file%.tar.gz}
    version=${name#typo3-rust-}
    version=${version%"-$target"}

    if [ ! -e "$home/versions/$version" ]; then
        step "Downloading $version for $target"
        download "$releases/download/$version/$file" "$work/$file" || no_download
        [ "$(checksum "$work/$file")" = "$sum" ] ||
            fail "The checksum of the download is wrong. Nothing was changed." "Try again. If it stays wrong, report it."
        unpack
        mv "$work/$name" "$home/versions/$version"
        step "The checksum is right. It comes from the same place as the archive, so it only finds broken downloads."
        step "Where the program was built: gh attestation verify $home/versions/$version/typo3-rust --repo balatD/typo3-rust"
    fi
    if [ "$(installed current)" != "$version" ]; then
        [ -z "$(installed current)" ] || point previous "$(installed current)"
        point current "$version"
    fi
    program=$home/current/typo3-rust
    remove_old
}

# The name of this system in the names of the archives, empty if there are none for it.
target() {
    machine=$(uname -m)
    case $(uname -s) in
        Darwin)
            # A shell under Rosetta calls the machine x86_64
            if [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ]; then machine=arm64; fi
            system=apple-darwin
            ;;
        *) system=unknown-linux-musl ;;
    esac
    case $machine in
        arm64 | aarch64) echo "aarch64-$system" ;;
        x86_64 | amd64) echo "x86_64-$system" ;;
    esac
}

# Writes an address into a file. Status 4 if it does not exist, 1 for every other problem.
download() {
    if command -v curl >/dev/null 2>&1; then
        case $1 in
            https://*) protocol='=https' ;;
            *) protocol='=http,https' ;;
        esac
        code=$(curl -sSL --proto "$protocol" --connect-timeout 20 --retry 2 -o "$2" -w '%{http_code}' "$1") || return 1
        case $code in
            200) return 0 ;;
            404) return 4 ;;
            *) return 1 ;;
        esac
    fi
    command -v wget >/dev/null 2>&1 || fail "curl and wget are missing." "Install one of them with the package manager of your system."
    wget -O "$2" "$1" 2>"$work/log" || {
        if grep -q ' 404' "$work/log"; then return 4; fi
        return 1
    }
    # Some builds of BusyBox accept any certificate
    if grep -qi 'validation not implemented' "$work/log"; then
        fail "This wget does not check certificates." "Install curl."
    fi
}

no_download() {
    fail "The download failed. Nothing was changed." "Check the connection to $releases, then run this again."
}

checksum() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum <"$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 <"$1" | cut -d ' ' -f 1
    else
        fail "sha256sum is missing." "Install the package coreutils or perl."
    fi
}

# Unpacks the archive and starts the program once, still beside the installed version.
unpack() {
    unsafe="The archive is not as expected. Nothing was changed."
    tar -tzf "$work/$file" >"$work/names" || fail "$unsafe" "Report it."
    # Only names below its own directory, and neither links nor devices
    if grep -qv "^$name/" "$work/names" || grep -qE '(^|/)\.\.(/|$)' "$work/names"; then fail "$unsafe" "Report it."; fi
    tar -tvzf "$work/$file" >"$work/names" || fail "$unsafe" "Report it."
    if grep -qv '^[-d]' "$work/names"; then fail "$unsafe" "Report it."; fi
    tar -xzof "$work/$file" -C "$work" || fail "The archive cannot be unpacked. Nothing was changed." "Is there enough space in $home?"
    says=$("$work/$name/typo3-rust" --version 2>&1) || says="it does not start: $says"
    case $says in
        "typo3-rust ${version#v} "*) ;;
        *) fail "The new version does not work here ($says). Nothing was changed." "Build it with --from-source." ;;
    esac
}

# The version a link leads to, empty if there is none.
installed() {
    if [ -e "$home/$1/typo3-rust" ]; then basename "$(readlink "$home/$1")"; fi
}

# Sets a link to a version in one step, so that there is always a program.
point() {
    ln -s "versions/$2" "$work/$1"
    # Without the option mv would follow the old link; it is -T on Linux and -h on macOS
    mv -fT "$work/$1" "$home/$1" 2>/dev/null || mv -fh "$work/$1" "$home/$1"
}

# Removes versions that are neither installed nor used by a server that still runs.
remove_old() {
    for directory in "$home"/versions/v*; do
        case ${directory##*/} in
            "$(installed current)" | "$(installed previous)") continue ;;
        esac
        { ps -A -ww -o args 2>/dev/null || ps -o args; } >"$work/processes"
        if grep -qF "$directory/" "$work/processes"; then continue; fi
        rm -rf "${home:?}/versions/${directory##*/}"
    done
}

go_back() {
    version=$(installed previous)
    if [ -n "$version" ]; then
        new_work
        now=$(installed current)
        point current "$version"
        point previous "$now"
        program=$home/current/typo3-rust
    elif [ -x "$source/target/release/typo3-rust" ]; then
        program=$source/target/release/typo3-rust
        echo source >"$home/installed-from"
    else
        fail "There is no previous version." "It exists after the first update."
    fi
}

from_source() {
    repository=${TYPO3_RUST_REPOSITORY:-https://github.com/balatD/typo3-rust.git}
    branch=${TYPO3_RUST_BRANCH:-main}
    command -v git >/dev/null 2>&1 || fail "git is missing." "Install it with the package manager of your system."
    command -v cc >/dev/null 2>&1 || fail "A C compiler is missing." "macOS: xcode-select --install   Debian, Ubuntu: apt install build-essential"
    cargo=${CARGO:-cargo}
    if ! command -v "$cargo" >/dev/null 2>&1; then
        cargo=$HOME/.cargo/bin/cargo
        [ -x "$cargo" ] || fail "Rust is missing." "Install it as described on https://rustup.rs, then run this script again."
    fi
    if [ -d "$source/.git" ]; then
        [ -z "$(git -C "$source" status --porcelain)" ] ||
            fail "There are changes in $source." "Save them elsewhere, or remove the directory to install again."
        step "Updating the checkout"
        git -C "$source" fetch --quiet --depth 1 "$repository" "$branch"
        git -C "$source" checkout --quiet -B "$branch" FETCH_HEAD
        git -C "$source" update-ref "refs/remotes/origin/$branch" FETCH_HEAD
    else
        [ ! -e "$source" ] || fail "$source exists, but is no checkout." "Remove or rename it."
        step "Downloading the source"
        rm -rf "${home:?}/source.new"
        git clone --quiet --depth 1 --branch "$branch" "$repository" "$source.new"
        mv "$source.new" "$source"
    fi

    step "Building, which takes some minutes the first time"
    (cd "$source" && "$cargo" build --release --locked -p typo3-cli)
    program=$source/target/release/typo3-rust
    [ -x "$program" ] || fail "The build has no result." "Look at the messages above."
}

# Links the program into the first directory of the user that is in the PATH.
link() {
    bin=${TYPO3_RUST_BIN:-}
    if [ -z "$bin" ]; then
        # The link of an earlier installation stays where it is
        known=$(command -v typo3-rust 2>/dev/null) || known=/nowhere
        case $(readlink "$known" 2>/dev/null) in
            "$home"/*) bin=$(dirname "$known") ;;
        esac
    fi
    if [ -z "$bin" ]; then
        for directory in "$HOME/.local/bin" "$HOME/bin" "$HOME/.cargo/bin" /usr/local/bin; do
            if in_path "$directory" && [ -d "$directory" ] && [ -w "$directory" ]; then
                bin=$directory
                break
            fi
        done
    fi
    bin=${bin:-$HOME/.local/bin}
    mkdir -p "$bin"
    target=$bin/typo3-rust
    if [ -e "$target" ] && [ ! -L "$target" ]; then
        fail "$target is another program." "Remove it, or name another directory with TYPO3_RUST_BIN."
    fi
    ln -sfn "$program" "$target"
    on_path=no
    if in_path "$bin"; then on_path=yes; fi
}

in_path() {
    case ":$PATH:" in
        *":$1:"*) return 0 ;;
        *) return 1 ;;
    esac
}

colors() {
    if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
        orange=$(printf '\033[38;5;209m') green=$(printf '\033[38;5;71m') red=$(printf '\033[38;5;204m')
        bold=$(printf '\033[1m') reset=$(printf '\033[0m')
    else
        orange='' green='' red='' bold='' reset=''
    fi
}

step() {
    printf '  %s·%s %s\n' "$orange" "$reset" "$1"
}

fail() {
    printf '\n  %s✖%s %s\n  %s→%s %s\n\n' "$red" "$reset" "$1" "$orange" "$reset" "$2" >&2
    exit 1
}

main "$@"

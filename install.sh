#!/bin/sh
# Installs typo3-rust for the user: checkout and build in ~/.typo3-rust/source, and a link to the
# program in a directory of the PATH. It uses no sudo and changes no file of the shell.
#
#   TYPO3_RUST_HOME        the directory, instead of ~/.typo3-rust
#   TYPO3_RUST_REPOSITORY  the repository, instead of the one on GitHub
#   TYPO3_RUST_BRANCH      the branch, instead of main
#   TYPO3_RUST_BIN         the directory for the link, instead of the first fitting one

set -eu

# Everything is in a function, so that a download that breaks off runs nothing.
main() {
    home=${TYPO3_RUST_HOME:-$HOME/.typo3-rust}
    repository=${TYPO3_RUST_REPOSITORY:-https://github.com/balatD/typo3-rust.git}
    branch=${TYPO3_RUST_BRANCH:-main}
    source=$home/source

    colors
    printf '\n  %sTYPO3%s %sRust%s\n\n' "$bold" "$reset" "$orange" "$reset"

    case $(uname -s) in
        Darwin | Linux) ;;
        *) fail "This system is not supported." "Use Linux, macOS or WSL." ;;
    esac
    command -v git >/dev/null 2>&1 || fail "git is missing." "Install it with the package manager of your system."
    command -v cc >/dev/null 2>&1 || fail "A C compiler is missing." "macOS: xcode-select --install   Debian, Ubuntu: apt install build-essential"
    cargo=${CARGO:-cargo}
    if ! command -v "$cargo" >/dev/null 2>&1; then
        cargo=$HOME/.cargo/bin/cargo
        [ -x "$cargo" ] || fail "Rust is missing." "Install it as described on https://rustup.rs, then run this script again."
    fi

    mkdir -p "$home"
    chmod 700 "$home"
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
        rm -rf "$source.new"
        git clone --quiet --depth 1 --branch "$branch" "$repository" "$source.new"
        mv "$source.new" "$source"
    fi

    step "Building, which takes some minutes the first time"
    (cd "$source" && "$cargo" build --release --locked -p typo3-cli)
    program=$source/target/release/typo3-rust
    [ -x "$program" ] || fail "The build has no result." "Look at the messages above."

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

# Links the program into the first directory of the user that is in the PATH.
link() {
    bin=${TYPO3_RUST_BIN:-}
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

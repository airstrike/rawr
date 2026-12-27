#!/bin/sh
# The checks pre-commit and pre-push share (D507, D1168). Sourced by them
# with CHECK_FILES set to the files to check (added files for the layout
# rules).
#
#   RAWR_CLIPPY_TOOLCHAIN  toolchain for Clippy (default: the pinned nightly)
#   RAWR_FMT_TOOLCHAIN     toolchain for rustfmt (default: stable)

clippy_toolchain=${RAWR_CLIPPY_TOOLCHAIN:-nightly-2026-11-26}
fmt_toolchain=${RAWR_FMT_TOOLCHAIN:-stable}

# Advisories cargo audit may report without failing. Each needs a reason and
# goes when its reason does.
# - RUSTSEC-2026-0724: zbus 5.12 comes through iced_winit's mundy, and the fix
#   is zbus 6.9, a major version mundy doesn't take yet. It goes when iced
#   moves mundy to a zbus that has the fix.
audit_ignore="RUSTSEC-2026-0724"

check_audit() {
    if ! cargo audit --version >/dev/null 2>&1; then
        echo "cargo-audit is not installed. Installing it: cargo install cargo-audit --locked"
        cargo install cargo-audit --locked || {
            echo "ERROR: could not install cargo-audit."
            return 1
        }
    fi
    echo "Running cargo audit..."
    set --
    for id in $audit_ignore; do
        set -- "$@" --ignore "$id"
    done
    # Its warnings (unmaintained, yanked) print only when it fails.
    if ! report=$(cargo audit "$@" 2>&1); then
        printf '%s\n' "$report"
        echo "ERROR: cargo audit found vulnerabilities. Update the affected dependencies."
        return 1
    fi
}

check_layout() {
    # No new mod.rs: use foo.rs beside foo/. Vendored copies keep their own.
    bad=$(printf '%s\n' "$CHECK_FILES" | grep -E '(^|/)mod\.rs$' | grep -vE '^(toml/edit|watch/notify)/')
    if [ -n "$bad" ]; then
        echo "ERROR: new mod.rs files are not allowed. Use foo.rs beside a foo/ directory."
        printf '%s\n' "$bad" | sed 's/^/  /'
        return 1
    fi
    # Markdown at the root only from the allow list; subdirectories are free.
    allowed=" README.md CONTRIBUTING.md ARCHITECTURE.md CLAUDE.md AGENTS.md CHANGELOG.md "
    bad=""
    for f in $(printf '%s\n' "$CHECK_FILES" | grep -E '^[^/]+\.md$'); do
        case "$allowed" in
            *" $f "*) ;;
            *) bad="$bad  $f\n" ;;
        esac
    done
    if [ -n "$bad" ]; then
        echo "ERROR: only${allowed}are allowed as Markdown at the repository root."
        printf "$bad"
        return 1
    fi
}

check_rust() {
    check_fmt && check_clippy "$@"
}

check_fmt() {
    # With FMT_FILES set (pre-commit), check only those files, so another
    # agent's unformatted work elsewhere in a shared checkout doesn't block
    # this commit. Without it (pre-push), check the whole workspace.
    if [ -n "${FMT_FILES:-}" ]; then
        echo "Running rustfmt --check on the staged files..."
        # shellcheck disable=SC2086
        if ! rustfmt "+$fmt_toolchain" --edition 2024 --check $FMT_FILES >/dev/null 2>&1; then
            echo "ERROR: staged code is not formatted. Run: rustfmt +$fmt_toolchain --edition 2024 <files>"
            # shellcheck disable=SC2086
            rustfmt "+$fmt_toolchain" --edition 2024 --check $FMT_FILES 2>&1 | grep '^Diff in' | sed 's/^/  /'
            return 1
        fi
    else
        echo "Running cargo fmt --check..."
        if ! cargo "+$fmt_toolchain" fmt --all --check >/dev/null 2>&1; then
            echo "ERROR: code is not formatted. Run: cargo +$fmt_toolchain fmt --all"
            cargo "+$fmt_toolchain" fmt --all --check 2>&1 | grep '^Diff in' | sed 's/^/  /'
            return 1
        fi
    fi
}

check_clippy() {
    # Clippy over the packages "$@" selects, in the current directory's tree:
    # pre-commit runs it in a mirror of the index, pre-push in the checkout.
    # It runs through scripts/cargo.mjs, which records its units and removes
    # the ones a newer build supersedes (#2314). It checks with the `local`
    # profile the tests and installs build with, so it adds no `debug` tree.
    echo "Running cargo clippy $* ..."
    if ! node "$PWD/scripts/cargo.mjs" "+$clippy_toolchain" clippy -q --profile local "$@" --all-targets -- -D warnings; then
        echo "ERROR: Clippy found issues (D114: fix them; only narrow, named, documented exceptions)."
        return 1
    fi
}

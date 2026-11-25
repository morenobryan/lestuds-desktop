# The gate every task runs: formatting, lints, tests, dependency policy.
check: fmt clippy test deny

fmt:
    cargo fmt --all --check

clippy:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace --all-features

deny:
    cargo deny check

# Milestone gate only; not part of `check`, because coverage is measured per milestone.
coverage:
    cargo llvm-cov -p lestuds-core --fail-under-lines 90

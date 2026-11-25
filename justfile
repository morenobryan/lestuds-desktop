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

# The acceptance path through the real binary over a loopback server.
e2e:
    cargo test -p lestuds-cli --test e2e

# Unused-dependency policy; part of the milestone gate.
machete:
    cargo machete

# Milestone gate only; not part of `check`, because coverage is measured per milestone.
coverage:
    cargo llvm-cov -p lestuds-core --fail-under-lines 90

# The milestone bar: formatting, lints, tests, deny, acceptance, coverage, machete.
gate: check e2e coverage machete

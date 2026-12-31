# SPDX-License-Identifier: GPL-2.0-or-later
.PHONY: check test clean

# Everything except the boot.
check:
	./dev sh -c 'cargo fmt --check && \
	    cargo clippy --all-targets -- -D warnings && \
	    cargo build --lib --target x86_64-unknown-none && \
	    cargo test'

test:
	./dev cargo test

clean:
	rm -rf build

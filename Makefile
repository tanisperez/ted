.DEFAULT_GOAL := help

.PHONY: help run build release check lint lint-fix format format-check test clean bench-files docs plugins plugins-check

help:
	@echo "Usage: make [target]"
	@echo ""
	@echo "  run           Build and run the app (debug)"
	@echo "  build         Build in debug mode"
	@echo "  release       Build an optimized release binary"
	@echo "  check         Fast type-check without producing a binary"
	@echo "  lint          Run Clippy (warnings are errors)"
	@echo "  lint-fix      Run Clippy and apply automatic fixes"
	@echo "  format        Format all Rust code with rustfmt"
	@echo "  format-check  Check formatting without modifying files"
	@echo "  test          Run all tests"
	@echo "  clean         Remove build artifacts"
	@echo "  bench-files   Generate the bench fixtures under target/bench-files/"
	@echo "  docs          Build the user documentation of the website into site/docs/"
	@echo "  plugins       Build the packages of the external plugins (needs the wasm32 target)"
	@echo "  plugins-check Check, lint and test the external plugins and their packages"

run:
	cargo run

build:
	cargo build

release:
	cargo build --release

check:
	cargo check --all-targets

lint:
	cargo clippy --all-targets -- -D warnings

lint-fix:
	cargo clippy --all-targets --fix --allow-dirty --allow-staged

format:
	cargo fmt --all

format-check:
	cargo fmt --all -- --check

test:
	cargo test --all-targets

clean:
	cargo clean

bench-files:
	cargo run --release -p ted-workspace --example bench_files

docs:
	python3 site/docs-src/build.py

plugins:
	plugins/build.py

plugins-check: plugins
	cd plugins/external && cargo fmt --all -- --check
	cd plugins/template && cargo fmt -- --check
	cd plugins/external && cargo clippy --all-targets --all-features -- -D warnings
	cd plugins/external && cargo test --all-features
	cargo test -p ted-plugins --test external -- --ignored
	plugins/catalog.py test

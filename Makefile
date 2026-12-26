.DEFAULT_GOAL := build
.PHONY: build run dev web test format check e2e goose

ifeq ($(strip $(ZENTRALE_GOOSE_BINARY)),)
export ZENTRALE_GOOSE_BINARY := $(abspath target/tools/goose)
goose: target/tools/goose
target/tools/goose: crates/worker/install-goose.sh
	sh $< "$@"
else
goose:
	test -x "$(ZENTRALE_GOOSE_BINARY)"
endif

build: web
	cargo build --locked --release -p zentrale -p zentrale-worker

web:
	cd frontend && npm run build
	sh crates/web/build.sh

run: build goose
	./target/release/zentrale

dev: web goose
	cargo run --locked -p zentrale

test:
	cargo test --locked
	python3 -B -m unittest discover -s scripts
	cd frontend && npm test
	python3 -m unittest discover -s deploy/wireguard -p 'test_*.py'
	python3 -m unittest discover -s backend/agent/scripts -p 'test_*.py'
	python3 -m unittest discover -s backend/remote/scripts -p 'test_*.py'
	python3 -m unittest discover -s backend/remote/microvm -p 'test_*.py'

format:
	cargo fmt --all
	cd frontend && npm run format

check:
	cargo fmt --all -- --check
	cargo clippy --locked --workspace --all-targets --no-deps -- -D warnings
	cargo clippy --locked --release --no-deps --target wasm32-unknown-unknown -p zentrale-web -p zentrale-transcript --features zentrale-transcript/offline -- -D warnings
	cd frontend && npm run format:check && npm run typecheck

e2e: web goose
	cargo build --locked -p zentrale
	node frontend/scripts/standalone.mjs "$${CARGO_TARGET_DIR:-target}/debug/zentrale" frontend/dist
	node frontend/scripts/oidc.mjs "$${CARGO_TARGET_DIR:-target}/debug/zentrale" frontend/dist

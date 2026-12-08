CARGO  ?= cargo
PREFIX ?= $(HOME)/.local
FILE   ?=

.DEFAULT_GOAL := help
.PHONY: help build release test test-server lint fmt fmt-check ci install uninstall run-check run-edit clean

help: ## List the targets
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk -F':.*## ' '{printf "  \033[36m%-12s\033[0m %s\n", $$1, $$2}'

build: ## Debug build
	$(CARGO) build

release: ## Optimized build (target/release/grammar)
	$(CARGO) build --release

test: ## Unit and fake-server tests
	$(CARGO) test

test-server: ## Also run the real-server test (LT_SERVER=url, default localhost:8081)
	$(CARGO) test -- --include-ignored

lint: ## Clippy with warnings as errors
	$(CARGO) clippy --all-targets -- -D warnings

fmt: ## Format the code
	$(CARGO) fmt

fmt-check: ## Fail if the code is not formatted
	$(CARGO) fmt --check

ci: fmt-check lint test ## Everything a CI would run

install: ## Install grammar into $(PREFIX)/bin
	$(CARGO) install --path . --root $(PREFIX)

uninstall: ## Remove the installed grammar
	$(CARGO) uninstall grammar --root $(PREFIX)

run-check: build ## Review a file: make run-check FILE=notes.md
	@test -n "$(FILE)" || { echo 'usage: make run-check FILE=path'; exit 2; }
	./target/debug/grammar check $(FILE)

run-edit: build ## Live editor: make run-edit [FILE=notes.md]
	./target/debug/grammar edit $(FILE)

clean: ## Remove build artifacts
	$(CARGO) clean

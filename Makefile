.DEFAULT_GOAL := help
.PHONY: help install open build check test lint format packages clean reset

help: ## Show these commands
	@awk -F ':.*## ' '/^[a-z]+:.*## / { printf "  make %-10s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

install: ## Build, sign, put the app in /Applications and open it (quit Micropop first)
	scripts/bundle.sh --install
	open /Applications/Micropop.app

open: ## Open the installed app
	open /Applications/Micropop.app

build: ## Build and sign target/Micropop.app without installing it
	scripts/bundle.sh

check: lint test packages ## Run every check

test: ## Run the tests
	cargo test --locked

lint: ## Check formatting and run Clippy
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings

format: ## Format the code
	cargo fmt

packages: ## Check packages for vulnerabilities, age and source (needs a network)
	scripts/check-packages.sh

clean: ## Delete the build files, which can take several GB
	cargo clean

reset: ## Delete your History, settings and saved API keys, after asking (quit Micropop first)
	scripts/reset.sh

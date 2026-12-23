# `make` on its own lists what you can do.

SIGMA ?= target/sigma
SIGMA_COMMIT := 7e5653f48a85fd2e12f79f2ead7451776e49dce0
PYTHON ?= python3
ARCH ?= arm64

.PHONY: help demo test lint docs-check package test-aws compat images

help: ## List these commands
	@grep -hE '^[a-z-]+:.*##' $(MAKEFILE_LIST) | awk -F ':.*## ' '{ printf "  make %-12s %s\n", $$1, $$2 }'

demo: ## Break a field, miss an alert, repair it and get the alert back
	rm -rf gauge-demo
	cargo run --release -- demo

test: ## Test the engine, the ledger and the README's demo output
	cargo test --workspace

lint: ## Check formatting, and lint Rust, CloudFormation and Terraform
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- --deny warnings
	cfn-lint deploy/cloudformation/streamgauge.yaml
	terraform -chdir=deploy/terraform fmt -recursive -check
	terraform -chdir=deploy/terraform init -backend=false -input=false >/dev/null
	terraform -chdir=deploy/terraform validate
	terraform -chdir=deploy/terraform test

docs-check: ## Check the docs against the code
	cargo build --release --package streamgauge
	$(PYTHON) tests/docs/check.py target/release/gauge

package: ## Build the Lambda zip. ARCH=x86_64 for the other kind
	scripts/package.sh $(ARCH)

test-aws: ## Deploy both ways to a local stand-in for AWS, and run the worker
	scripts/package.sh x86_64
	cargo zigbuild --release --package streamgauge --target x86_64-unknown-linux-musl
	$(PYTHON) tests/aws/end_to_end.py cloudformation
	$(PYTHON) tests/aws/end_to_end.py terraform

compat: ## Compare with sigma-rust on the public Sigma rules
	test -d $(SIGMA) || git clone --quiet https://github.com/SigmaHQ/sigma $(SIGMA)
	git -C $(SIGMA) checkout --quiet $(SIGMA_COMMIT)
	cargo build --release --manifest-path tools/compat/Cargo.toml
	for part in rules/cloud/aws/cloudtrail rules rules-emerging-threats rules-threat-hunting; do \
	  echo "== $$part"; tools/compat/target/release/compat $(SIGMA)/$$part 200 || true; done

images: ## Draw the pictures in the README again
	$(PYTHON) docs/images/draw.py

# Makefile — the single entry point of the project.
# Recipes are POSIX sh: they run from Git Bash on Windows, and on Linux / macOS.
# Every command is relative to the repository root, so run `make` from there.

.DEFAULT_GOAL := help
# test-impact: see below
.PHONY: help msix probe-msix site source-publish qa-step10 install ui-install hooks build release test test-impact test-nodefault wasm wasm-pkg lint \
        format format-check bench bench-1m demo security docs ci clean dev run app-build app-lint app-test \
        types types-check ui-ready ui-check test-ui ui-headless bench-wasm ci-app ci-all \
        fake-gmail cli-fake check-net test-keyring qa-step3 bench-scan qa-step4 bench-sync qa-step5 bench-attachments qa-step6 bench-trash qa-step7 \
        dist release-check disk clean-bench locale-sheet qa-step8 qa-step9

SHELL := sh

# `python` first: on Windows `python3` can be the Microsoft Store stub.
PYTHON ?= $(shell command -v python 2>/dev/null || command -v python3 2>/dev/null || echo python)

# The wasm-bindgen CLI must equal the `wasm-bindgen` crate (exact `=` pin in the root Cargo.toml, entry of
# Cargo.lock). scripts/check_wasm_bindgen.py compares the four and the installed CLI (spec 02-ui.md 12.1).
WASM_BINDGEN_VERSION := 0.2.130

# Name of the recorded benchmark: docs/bench/<date>-<os>-<arch>.json
BENCH_DATE := $(shell date +%Y-%m-%d)
UNAME_S    := $(shell uname -s)
UNAME_M    := $(shell uname -m)
BENCH_OS   := $(if $(filter MINGW% MSYS% CYGWIN%,$(UNAME_S)),windows,$(if $(filter Darwin,$(UNAME_S)),macos,linux))
BENCH_ARCH := $(if $(filter x86_64 amd64,$(UNAME_M)),x86_64,$(if $(filter arm64 aarch64,$(UNAME_M)),aarch64,$(UNAME_M)))
BENCH_FILE := docs/bench/$(BENCH_DATE)-$(BENCH_OS)-$(BENCH_ARCH).json

help: ## Show this help (default target)
	@grep -E '^[a-zA-Z0-9_-]+:.*## ' $(MAKEFILE_LIST) \
		| awk 'BEGIN {FS = ":.*## "}; {printf "  \033[36m%-16s\033[0m %s\n", $$1, $$2}'

install: ## Install the toolchain: rustup pieces, wasm-bindgen-cli (pinned), npm packages of app/
	rustup toolchain install --no-self-update
	rustup component add rustfmt clippy
	rustup target add wasm32-unknown-unknown
	@if [ "$$(wasm-bindgen --version 2>/dev/null)" = "wasm-bindgen $(WASM_BINDGEN_VERSION)" ]; then \
		echo "wasm-bindgen-cli $(WASM_BINDGEN_VERSION) already installed"; \
	else \
		cargo install wasm-bindgen-cli --version $(WASM_BINDGEN_VERSION) --locked; \
	fi
	$(MAKE) ui-install

ui-install: ## Install the npm packages of app/ from the committed lockfile (npm ci)
	npm ci --prefix app

hooks: ## Install the git hooks (commit-msg rejects AI co-signed commits)
	git config core.hooksPath .githooks
	chmod +x .githooks/commit-msg
	@# Fallback copy for tools that ignore core.hooksPath (and for check_project_docs.py).
	@hookdir="$$(git rev-parse --git-common-dir)/hooks"; \
		mkdir -p "$$hookdir" && cp .githooks/commit-msg "$$hookdir/commit-msg" && chmod +x "$$hookdir/commit-msg"

# The Tauri shell (whosmailing-app) stays out of build, release, test, lint and bench: a cold build takes
# minutes and Linux needs GTK packages (spec 02-ui.md 12.4). It has its own targets: app-build, app-lint, app-test.
build: ## Build the workspace without the Tauri shell (debug)
	cargo build --workspace --exclude whosmailing-app

release: ## Build the workspace without the Tauri shell (release: fat LTO, slow to link)
	cargo build --workspace --exclude whosmailing-app --release

test: ## Run every test of the workspace except the Tauri shell, plus the CLI suites that need the fake server
	cargo test --workspace --exclude whosmailing-app
	cargo test -p whosmailing-cli --features fake-endpoints

# Targeted run for the tests a change can affect. TESTS are integration test binaries (tests/<name>.rs
# or tests/<name>/main.rs, e.g. `qa` for crates/headers/tests/qa/) of CRATE, one `--test` each; with
# TESTS empty the whole crate runs (unit tests included).
# It never replaces `make test` / `make ci` before a commit.
test-impact: ## Targeted tests: make test-impact CRATE=whosmailing-headers TESTS="qa linear_cases" (whole crate when TESTS is empty)
	@test -n "$(CRATE)" || { echo "usage: make test-impact CRATE=<crate> [TESTS=\"<test file> ...\"]" >&2; exit 2; }
	cargo test -p $(CRATE) $(foreach t,$(TESTS),--test $(t))

test-nodefault: ## Run the model tests on the sequential (wasm-like) path
	cargo test -p whosmailing-model --no-default-features

wasm: ## Check that model, headers, bridge and wasm still build for wasm32 (CI gate)
	cargo build -p whosmailing-model -p whosmailing-headers -p whosmailing-bridge -p whosmailing-wasm --target wasm32-unknown-unknown --no-default-features

wasm-pkg: ## Build the browser engine into app/wasm-pkg (checks the wasm-bindgen CLI version first)
	$(PYTHON) scripts/check_wasm_bindgen.py
	cargo build -p whosmailing-wasm --target wasm32-unknown-unknown --release
	wasm-bindgen --target web --out-dir app/wasm-pkg --out-name whosmailing_wasm target/wasm32-unknown-unknown/release/whosmailing_wasm.wasm

lint: ## Clippy on every target except the Tauri shell, warnings are errors
	cargo clippy --workspace --exclude whosmailing-app --all-targets -- -D warnings

format: ## Format the code with rustfmt
	cargo fmt --all

format-check: ## Check the formatting without changing files
	cargo fmt --all --check

bench: ## Run the Criterion benchmarks (1M-row models: about 5 minutes)
	cargo bench --workspace --exclude whosmailing-app

bench-1m: ## CLI benchmark on 1M messages with --check; writes docs/bench/<date>-<os>-<arch>.json
	@mkdir -p docs/bench target
	@rc=0; \
		cargo run --release -p whosmailing-cli -- bench --count 1000000 --json --check > target/bench-1m.json || rc=$$?; \
		if [ -s target/bench-1m.json ]; then cp target/bench-1m.json "$(BENCH_FILE)"; echo "recorded $(BENCH_FILE)"; fi; \
		exit $$rc

demo: ## Generate the 1M-message demo database at target/demo.db
	@mkdir -p target
	@rm -f target/demo.db target/demo.db-wal target/demo.db-shm
	cargo run --release -p whosmailing-cli -- demo generate --db target/demo.db --count 1000000

security: ## cargo-deny: advisories, licenses, bans, sources (skipped with a message when it is not installed)
	@if command -v cargo-deny >/dev/null 2>&1; then \
		cargo deny check -W unmaintained; \
	else \
		echo "SKIPPED: cargo-deny is not installed (cargo install cargo-deny --locked), no dependency check was run."; \
	fi

docs: ## Regenerate AGENCEMENT.md, then check every pilot file and README
	$(PYTHON) scripts/gen_agencement.py .
	$(PYTHON) scripts/check_project_docs.py .

# `ci` is the gate of every commit. It leaves out the Tauri shell (see `ci-app`, `ci-all`). `check-net` (step 3) needs only
# cargo, git and Python. `types-check` and `test-ui` (spec 02-ui.md 12.4) run last: they need `app/node_modules`
# (`make ui-install`) and, for `test-ui`, the wasm engine (`make wasm-pkg`, run by `test-ui` itself).
ci: format-check lint test test-nodefault wasm check-net security ui-check types-check test-ui ## What a CI run executes: format-check lint test test-nodefault wasm check-net security ui-check types-check test-ui

# `cargo clean` deletes the whole of target/, and `real*.db*` there is the user's REAL mailbox data (a scanned account, its
# backups, `-wal`, `-shm` and `.lock` files). So `clean` refuses, with a non-zero exit, while any such file exists anywhere
# under target/ (any depth, upper or lower case: `Real.db`, `sub/real.db`), and for any top-level entry whose name starts with
# `real` whatever its extension, folders included (spec 08 I57: `target/real*`); there is no override. Move the files out of the
# repository first, or use `clean-bench`, which keeps them. `CARGO_CLEAN` exists so that the guard can be tested in a
# scratch folder without running cargo (`make -f <Makefile> -C <scratch> clean CARGO_CLEAN=true`).
CARGO_CLEAN ?= cargo clean

# `TARGET_DIR` is the folder `clean-bench` looks at, and only that target. It is set here and an environment variable of the
# same name is ignored (also under `make -e`); the command line may change it (`make clean-bench TARGET_DIR=<scratch>/target`),
# which is what the tests do. `clean` never reads it: `cargo clean` always deletes ./target and `$CARGO_TARGET_DIR` when set,
# so those two are the folders its guard searches (a missing one has nothing to protect, a search that fails refuses).
TARGET_DIR := target
ifneq ($(filter environment%,$(origin TARGET_DIR)),)
override TARGET_DIR := target
endif

clean: ## Remove build artifacts (cargo clean, also drops target/demo.db); REFUSES while a real*.db* exists under target/
	@refused=0; \
	for d in target "$$CARGO_TARGET_DIR"; do \
	  [ -n "$$d" ] || continue; \
	  { [ -e "$$d" ] || [ -L "$$d" ]; } || continue; \
	  deep=$$(find "$$d" -iname 'real*.db*' 2>/dev/null) || { echo "make clean: refused. $$d could not be searched completely for real data." >&2; exit 1; }; \
	  top=$$(find "$$d" -mindepth 1 -maxdepth 1 -iname 'real*' 2>/dev/null) || { echo "make clean: refused. $$d could not be searched completely for real data." >&2; exit 1; }; \
	  found=$$(printf '%s\n%s\n' "$$deep" "$$top" | sed '/^$$/d' | sort -u); \
	  if [ -n "$$found" ]; then \
	    echo "make clean: refused. $$d holds real data that cargo clean would delete:" >&2; \
	    echo "$$found" | sed 's/^/  /' >&2; \
	    refused=1; \
	  fi; \
	done; \
	if [ "$$refused" = 1 ]; then \
	  echo "Move these files out of the target folder first (outside the repository), or run make clean-bench, which keeps them." >&2; \
	  exit 1; \
	fi
	$(CARGO_CLEAN)

# Scratch output of the benches and the checks, nothing else (spec 08 D17): target/bench-*, and the top-level scratch files
# *.db*, *.log, *.json, *.err of target/. A name that starts with `real`, in any case (the user's data), is always kept, and
# so is a bench-* folder that holds one at any depth; target/release, target/debug and target/wasm32-unknown-unknown are
# never matched. `TARGET_DIR` (above) lets the rule be tested in a scratch folder (`TARGET_DIR=<scratch>/target`). It refuses a `TARGET_DIR` that
# resolves (`cd` and `pwd -P`) to the repository root, one of its parents or `/`, whatever its spelling (`./`, `target/..`).
clean-bench: ## Remove target/bench-* and the scratch databases, logs and json of target/ (never real*.db*, never target/release)
	@case "$(TARGET_DIR)" in ""|/|.|..) echo "clean-bench: refused, TARGET_DIR is '$(TARGET_DIR)'" >&2; exit 1;; esac; \
	here=$$(pwd -P); \
	if resolved=$$(cd "$(TARGET_DIR)" 2>/dev/null && pwd -P); then \
	  if [ "$$resolved" = / ]; then resolved=$$here; fi; \
	  case "$$here/" in "$$resolved"/*) echo "clean-bench: refused, TARGET_DIR resolves to the repository root or one of its parents ($$resolved)" >&2; exit 1;; esac; \
	fi; \
	n=0; \
	for f in "$(TARGET_DIR)"/bench-* "$(TARGET_DIR)"/*.db* "$(TARGET_DIR)"/*.log "$(TARGET_DIR)"/*.json "$(TARGET_DIR)"/*.err; do \
	  { [ -e "$$f" ] || [ -L "$$f" ]; } || continue; \
	  lower=$$(printf '%s' "$${f##*/}" | tr 'A-Z' 'a-z'); \
	  case "$$lower" in real*) echo "kept $$f"; continue;; esac; \
	  if [ -d "$$f" ] && [ ! -L "$$f" ]; then \
	    inside=$$(find "$$f" -iname 'real*.db*' 2>/dev/null) || { echo "kept $$f (could not be searched)"; continue; }; \
	    [ -z "$$inside" ] || { echo "kept $$f (holds real data)"; continue; }; \
	  fi; \
	  rm -rf -- "$$f" && n=$$((n + 1)); \
	done; \
	echo "clean-bench: removed $$n item(s) from $(TARGET_DIR)/"

# ---- Step 2: UI (app/), desktop shell (app/src-tauri), browser engine (crates/wasm) ----

# Internal guard (no help line): every npm-based target needs the installed packages.
ui-ready:
	@test -d app/node_modules || { echo "app/node_modules is missing: run \`make ui-install\`" >&2; exit 1; }

dev: ui-ready wasm-pkg ## Browser mode with hot reload: wasm-pkg, then Vite on http://127.0.0.1:5173
	npm run dev --prefix app

run: ui-ready ## Desktop mode with hot reload (Tauri dev, no wasm; the first build takes minutes)
	npm run tauri --prefix app -- dev

app-build: ui-ready ## Release build of the desktop shell, executable only (no installer: packaging is step 8)
	npm run tauri --prefix app -- build --no-bundle

app-lint: ## Clippy on the Tauri shell (whosmailing-app), warnings are errors
	cargo clippy -p whosmailing-app --all-targets -- -D warnings

app-test: ## Tests of the Tauri shell (whosmailing-app)
	cargo test -p whosmailing-app

# TS types generated from the bridge DTOs by the exporter test crates/bridge/tests/ts_export.rs. Both targets
# fail when it is missing: running zero tests would "pass" and prove nothing.
types: ## Regenerate app/src/backend/generated from the bridge DTOs (ts-rs, feature `ts`)
	@test -f crates/bridge/tests/ts_export.rs || { echo "types: crates/bridge/tests/ts_export.rs is missing: nothing to generate" >&2; exit 1; }
	@mkdir -p app/src/backend/generated
	TS_RS_EXPORT_DIR="$(CURDIR)/app/src/backend/generated" cargo test -p whosmailing-bridge --features ts export_bindings

types-check: ## Fail when app/src/backend/generated differs from what the bridge DTOs export
	@test -f crates/bridge/tests/ts_export.rs || { echo "types-check: crates/bridge/tests/ts_export.rs is missing" >&2; exit 1; }
	@test -d app/src/backend/generated || { echo "types-check: app/src/backend/generated is missing: run \`make types\`" >&2; exit 1; }
	@tmp="$$(mktemp -d)" || exit 1; \
		native="$$tmp"; if command -v cygpath >/dev/null 2>&1; then native="$$(cygpath -m "$$tmp")"; fi; \
		rc=0; \
		TS_RS_EXPORT_DIR="$$native" cargo test -p whosmailing-bridge --features ts export_bindings || rc=$$?; \
		if [ $$rc -eq 0 ]; then diff -r -x README.md "$$tmp" app/src/backend/generated || rc=$$?; fi; \
		rm -rf "$$tmp"; exit $$rc

ui-check: ui-ready ## UI static checks: typecheck, eslint, prettier, npm license check
	npm run typecheck --prefix app
	npm run lint --prefix app
	npm run format:check --prefix app
	$(PYTHON) app/scripts/check_npm_licenses.py

# test-ui runs both vitest projects (`unit`, jsdom; `headless`, Node on the real wasm engine). ui-headless runs the second one only.
test-ui: ui-ready wasm-pkg ## Build the wasm engine, then every vitest project (unit + headless, contract test)
	npm test --prefix app

ui-headless: ui-ready ## Headless check: the real wasm engine in Node plays the scripted session (needs make wasm-pkg)
	npm run test:headless --prefix app

bench-wasm: ## Node-wasm model benchmark on 1M demo messages; writes docs/bench/<date>-wasm-node-<os>-<arch>.json
	@test -f app/scripts/bench-wasm.mjs || { echo "bench-wasm: app/scripts/bench-wasm.mjs is missing: nothing to run" >&2; exit 1; }
	node app/scripts/bench-wasm.mjs

ci-app: app-lint app-test ## The Tauri shell gates: app-lint app-test (kept out of ci: cold build, GTK on Linux)

ci-all: ci ci-app ## ci + ci-app: run after touching the shell, the bridge or Cargo.toml, and before closing a step

# ---- Step 3: OAuth, IMAP (read-only), fake Gmail (crates net, auth, imap, engine, fake-imap), spec 03-auth-imap.md ----

# The binary writes target/fake-gmail.json (public connection data: addresses, ports, test CA certificate; no key) and runs until Ctrl-C.
# `ARGS` (optional) is appended to the fake's own flags, e.g. ARGS="--messages 1000000 --fast" (see crates/fake-imap/README.md).
fake-gmail: ## A fake Gmail in the foreground for manual runs; optional ARGS="--messages 1000000 --fast" (connection file: target/fake-gmail.json)
	@mkdir -p target
	cargo run -p whosmailing-fake-imap --bin fake-gmail -- --out target/fake-gmail.json $(ARGS)

# The feature `fake-endpoints` exists only for this target and for tests: it is never a default feature and the release CLI has it off.
cli-fake: ## The CLI against the fake Gmail: make cli-fake ARGS="auth login --email a@gmail.com --no-browser --fake-gmail target/fake-gmail.json --db target/fake.db"
	@test -n "$(ARGS)" || { echo "usage: make cli-fake ARGS=\"<whosmailing arguments>\"  (run \`make fake-gmail\` first)" >&2; exit 2; }
	cargo run -p whosmailing-cli --features fake-endpoints -- $(ARGS)

check-net: ## Network surface: no fake-endpoints/rcgen/fake-imap in the release graph, expose() allow-list, no secret pattern in tracked files (self-test first)
	$(PYTHON) scripts/check_network_surface.py --self-test
	$(PYTHON) scripts/check_network_surface.py

# Opt-in: one round trip in the real OS keyring under the throwaway service `WhosMailing.test.<pid>`, deleted at the end. Never part of `ci`.
test-keyring: ## One round trip in the real OS keyring (opt-in, never part of ci)
	WHOSMAILING_TEST_REAL_KEYRING=1 cargo test -p whosmailing-auth --test keyring_real -- --ignored

# The step-3 QA suites alone, a fast re-run when only these are of interest. They are already part of `test` (workspace
# crates, then the CLI with `fake-endpoints`) and of `ci-app` (the shell); this target never replaces `make ci`.
qa-step3: ## Only the step-3 QA suites (net, auth, imap, engine, fake-imap, CLI with fake-endpoints, Tauri shell); a subset of ci / ci-all
	cargo test -p whosmailing-net -p whosmailing-auth -p whosmailing-imap -p whosmailing-engine -p whosmailing-fake-imap --test qa_step3
	cargo test -p whosmailing-cli --features fake-endpoints --test qa_step3
	cargo test -p whosmailing-app --test qa_accounts

# The step-4 QA suites alone (spec 04 section 15), a fast re-run; they are already part of `test` and `ci-app`. Never a replacement for `make ci-all`.
qa-step4: ## Only the step-4 QA suites (imap, engine, fake-imap, store, CLI with fake-endpoints, Tauri shell); a subset of ci / ci-all
	cargo test -p whosmailing-imap -p whosmailing-fake-imap -p whosmailing-store --test qa_step4
	cargo test -p whosmailing-engine --test scan qa_step4::
	cargo test -p whosmailing-cli --features fake-endpoints --test qa_step4
	cargo test -p whosmailing-app --test qa_scan

# End-to-end scan of 1,000,000 fake messages (spec 04 section 13, P5 to P7). The release test binary is fake-capable, so it
# goes to its own target dir and never replaces target/release/whosmailing. The test writes docs/bench/<date>-scan-<os>-<arch>.json
# and fails (exit 5 convention) when a gated target is missed.
bench-scan: ## Scan 1M fake messages end to end (release, fake Gmail on loopback); writes docs/bench/<date>-scan-<os>-<arch>.json
	@mkdir -p docs/bench
	CARGO_TARGET_DIR=target/bench-scan cargo test --release -p whosmailing-cli --features fake-endpoints --test bench_scan -- --ignored --nocapture \
	&& { [ "$(KEEP)" = 1 ] || rm -rf target/bench-scan; }

# The step-5 QA suites alone (spec 05 section 15), a fast re-run; never a replacement for `make ci-all`.
qa-step5: ## Only the step-5 QA suites (imap, engine, fake-imap, store, CLI with fake-endpoints, Tauri shell); a subset of ci / ci-all
	cargo test -p whosmailing-imap -p whosmailing-store --test qa_step5
	cargo test -p whosmailing-fake-imap --test sync qa_step5::
	cargo test -p whosmailing-engine --test sync qa_step5::
	cargo test -p whosmailing-cli --features fake-endpoints --test sync_cli qa_step5::
	cargo test -p whosmailing-app --test qa_sync
	npm test --prefix app -- src/test/qa/sync

# Incremental sync of 1,000,000 fake messages, base then base plus a mutation plan (spec 05 section 13). Own target dir like
# bench-scan; the test writes docs/bench/<date>-sync-<os>-<arch>.json and fails when a gated target is missed.
bench-sync: ## Sync 1M fake messages after a mutation plan (release, fake Gmail on loopback); writes docs/bench/<date>-sync-<os>-<arch>.json
	@mkdir -p docs/bench
	CARGO_TARGET_DIR=target/bench-sync cargo test --release -p whosmailing-cli --features fake-endpoints --test bench_sync -- --ignored --nocapture \
	&& { [ "$(KEEP)" = 1 ] || rm -rf target/bench-sync; }

# The step-6 QA suites alone (spec 06 sections 16 and 17), a fast re-run; never a replacement for `make ci-all`.
qa-step6: ## Only the step-6 QA suites (imap, fake-imap, store, engine, model, CLI with fake-endpoints, Tauri shell); a subset of ci / ci-all
	cargo test -p whosmailing-imap --test structure --test qa_step6
	cargo test -p whosmailing-fake-imap --test attach
	cargo test -p whosmailing-store --test qa_step6
	cargo test -p whosmailing-engine --test attachments qa_step6::
	cargo test -p whosmailing-model --test attach_classify --test qa_step6
	cargo test -p whosmailing-cli --features fake-endpoints --test attachments_cli
	cargo test -p whosmailing-app --test qa_attachments
	npm test --prefix app -- src/test/qa/attachments

# The attachments pass over 1,000,000 fake messages (spec 06 section 14). Own target dir like bench-scan; the test writes
# docs/bench/<date>-attachments-<os>-<arch>.json and fails when a gated target is missed.
bench-attachments: ## Attachments pass over 1M fake messages (release, fake Gmail on loopback); writes docs/bench/<date>-attachments-<os>-<arch>.json
	@mkdir -p docs/bench
	CARGO_TARGET_DIR=target/bench-attachments cargo test --release -p whosmailing-cli --features fake-endpoints --test bench_attachments -- --ignored --nocapture \
	&& { [ "$(KEEP)" = 1 ] || rm -rf target/bench-attachments; }

# The step-7 QA suites alone (spec 07 sections 15 and 16), a fast re-run; never a replacement for `make ci-all`.
qa-step7: ## Only the step-7 QA suites (imap, fake-imap, store, engine, CLI with fake-endpoints, Tauri shell, UI); a subset of ci / ci-all
	cargo test -p whosmailing-imap -p whosmailing-fake-imap --test qa_step7
	cargo test -p whosmailing-store --test trash
	cargo test -p whosmailing-engine --test trash -- qa_step7:: qa_amend::
	cargo test -p whosmailing-cli --features fake-endpoints --test trash_cli
	cargo test -p whosmailing-app --test qa_trash --test qa_confirm --test capabilities --test confirm
	npm test --prefix app -- src/test/qa/trash

# The Trash move over a fake mailbox (spec 07 section 13). Own target dir like bench-scan; the test is `#[ignore]`d, writes
# docs/bench/<date>-trash-<os>-<arch>.json and fails (exit 101) when a gated target is missed. Fake Gmail only.
bench-trash: ## Trash move plan, verify and move over a fake mailbox (release, fake Gmail on loopback); writes docs/bench/<date>-trash-<os>-<arch>.json
	@mkdir -p docs/bench
	CARGO_TARGET_DIR=target/bench-trash cargo test --release -p whosmailing-cli --features fake-endpoints --test bench_trash -- --ignored --nocapture \
	&& { [ "$(KEEP)" = 1 ] || rm -rf target/bench-trash; }

# ---- Step 8: polish and packaging (spec 08 sections 12, 13 and D17). The scripts are written by stream S6; until they
# exist a target fails with a message saying so. The four bench-* targets above delete their own target/bench-<name> folder
# once the test has passed (a fat-LTO build is several GB); `KEEP=1 make bench-scan` keeps it. ----
dist: ## Build every artifact this machine can into dist/ (zip, notices, SHA256SUMS, installer if allowed); needs scripts/dist.py
	@test -f scripts/dist.py || { echo "dist: scripts/dist.py is missing (spec 08 D2, stream S6): nothing to run" >&2; exit 1; }
	$(PYTHON) scripts/dist.py

# Does not build: a clean tree, version consistency (I51), notices complete (I48), check-net (I47, I52), security, docs.
release-check: ## Release gate without building: clean tree, set_version --check, notices, check-net, security, docs
	@test -f scripts/set_version.py || { echo "release-check: scripts/set_version.py is missing (spec 08 D13, stream S6): nothing to run" >&2; exit 1; }
	@test -f scripts/gen_notices.py || { echo "release-check: scripts/gen_notices.py is missing (spec 08 D9, stream S6): nothing to run" >&2; exit 1; }
	@test -z "$$(git status --porcelain)" || { echo "release-check: the working tree is not clean (spec 08 section 15 item 11)" >&2; exit 1; }
	$(PYTHON) scripts/set_version.py --check
	$(PYTHON) scripts/gen_notices.py --check
	$(MAKE) check-net
	$(MAKE) security
	$(MAKE) docs

disk: ## Size of each top-level folder of target/ and its largest files (stdlib Python, no du)
	@test -f scripts/disk.py || { echo "disk: scripts/disk.py is missing" >&2; exit 1; }
	$(PYTHON) scripts/disk.py target

locale-sheet: ## Print every visible string in each language with its key, for proofreading (spec 08 P7); needs scripts/locale_sheet.py
	@test -f scripts/locale_sheet.py || { echo "locale-sheet: scripts/locale_sheet.py is missing (spec 08 P7, stream S6): nothing to run" >&2; exit 1; }
	$(PYTHON) scripts/locale_sheet.py

# The step-8 QA suites alone (spec 08 section 14), a fast re-run; never a replacement for `make ci-all`.
qa-step8: ## Only the step-8 QA suites (shell capabilities and confirm, scripts tests, UI); a subset of ci / ci-all
	cargo test -p whosmailing-app --test capabilities --test confirm
	cargo test -p whosmailing-app --test qa_step8
	cargo test -p whosmailing-cli --test qa_step8
	cargo test -p whosmailing-cli --features fake-endpoints --test trash_cli qa_step8::
	$(PYTHON) -m unittest discover scripts/tests
	npm test --prefix app -- src/test/qa/step8

# Step 10 (spec 10 section 8). All local: nothing here publishes, uploads, installs or signs. The publication-time values
# come from the environment only (`scripts/README.md`).
msix: ## Build the unsigned Store package into dist/ from the archive of `make dist` (needs makeappx.exe of the Windows SDK)
	$(PYTHON) scripts/msix.py

probe-msix: ## Build the probe package into target/msix-probe/ (never a release file)
	$(PYTHON) scripts/msix.py --probe

site: ## Build the public site into target/site-out/ and check it (needs dist/; `check_site.py --release` before publishing)
	$(PYTHON) scripts/public/build_site.py
	$(PYTHON) scripts/public/check_site.py

source-publish: ## Prepare the public source folder target/public-source/ from the release archive; lists what to read first
	$(PYTHON) scripts/public/publish_source.py

qa-step10: ## Step-10 suites (scripts tests, check-net self-test, shell capabilities); opt-in QA extras as environment variables: WHOSMAILING_QA_APP_EXE=<built whosmailing-app.exe> (a window appears), WHOSMAILING_QA_CLI_EXE, WHOSMAILING_QA_DEFECTS=1
	$(PYTHON) -m unittest discover scripts/tests
	$(PYTHON) scripts/check_network_surface.py --self-test
	cargo test -p whosmailing-app --test capabilities

# The step-9 QA suites alone (spec 09 section 15), a fast re-run; never a replacement for `make ci-all`.
qa-step9: ## Only the step-9 QA suites (app password: imap, engine, fake-imap, CLI with fake-endpoints, shell, UI); a subset of ci / ci-all
	cargo test -p whosmailing-imap -p whosmailing-fake-imap -p whosmailing-engine --test qa_step9
	cargo test -p whosmailing-cli --features fake-endpoints --test qa_step9
	cargo test -p whosmailing-app --test qa_app_password --test capabilities
	npm test --prefix app -- src/test/qa/appPassword

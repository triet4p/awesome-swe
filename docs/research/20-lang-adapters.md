# 20 — Language adapters (Python, Rust, Java, C++)

Chi tiết + link primary source: `artifacts/research/*.md`. Đây là bản quyết định.

## Nguyên tắc chung cho mọi adapter

- **Không fake-pass.** Thiếu tool / thiếu DB / timeout ⇒ `status: skipped|timeout` + lý do, hiện ra như finding mức `warning`. Không im lặng.
- **Không làm yếu config**: config tool là một phần của gate; diff làm yếu = finding (CFG-001).
- **Changed-set trước, full sau.** Fast tier chỉ chạy trên file/crate bị đổi.
- **Output phải actionable**: `file:line:col -> rule: message; fix: ...`, cap N finding/rule.
- **Exit code** (toàn CLI, không phải từng tool): `0` sạch, `1` có finding, `2` lỗi tool/config. Không dùng exit code của native tool trực tiếp.

## Python

| | |
|---|---|
| Fast tier | `ruff check --output-format json` · `ruff format --check` · `pyright --outputjson` (hoặc basedpyright) · `pytest -q -x <changed>` |
| Config | `pyproject.toml`: `[tool.ruff]` (`line-length`, `target-version`), `[tool.ruff.lint]` (`select`/`extend-select`/`per-file-ignores`); `pyrightconfig.json` (ưu tiên hơn `[tool.pyright]`) |
| Strict set | ruff: `E,F,W,I,N,UP,B,S,RET,SIM,PTH,PLR,PERF,C4,RUF,ANN,TCH`; `RUF100` bắt buộc. pyright `typeCheckingMode: strict`; **`reportUnnecessaryTypeIgnoreComment: error`, `reportUnnecessaryCast: error`, `reportUnnecessaryIsInstance: error`** (strict KHÔNG bật các cái này). |
| Lưu ý đã verify | pyright **không có** `reportExplicitAny` — đó là basedpyright (`reportExplicitAny`, `reportAny`, `reportIgnoreCommentWithoutRule`). Nếu cần ban `Any` + ban ignore-trần ⇒ dùng basedpyright. `reportIgnoreCommentWithoutRule` cũng là basedpyright-only. |
| Suppression | `# noqa: F401` (ruff), `# type: ignore[code]` (mypy) / `# pyright: ignore[rule]` (pyright). Stale: `RUF100`, `reportUnnecessaryTypeIgnoreComment`, mypy `warn_unused_ignores`. |
| Không chạy cả mypy + pyright | 2 dialect suppression đánh nhau; chọn **một** typed gate. |
| Custom checks | import graph (`ast`), budget, scope, docs-sync, typed comments, `Field(description=)` qua `model_json_schema()`, test mirror/private-import. |
| Precondition | env đúng (`uv sync`), không có ⇒ `skipped: broken-env` (không phải pass). |

## Rust

| | |
|---|---|
| Fast tier | `cargo fmt --all --check` · `cargo clippy --workspace --all-targets --message-format=json -- -D warnings` (clippy bao gồm `check`) |
| Slow tier | `cargo deny check` (advisories/bans/licenses/sources) · `cargo machete` (unused deps; `cargo-udeps` cần nightly) · `cargo mutants` |
| Config | `clippy.toml` (thresholds), `Cargo.toml` `[workspace.lints.clippy]` + member `[lints] workspace = true`; `rustfmt.toml` |
| Lints quan trọng | pedantic: `too_many_lines` (100), `cognitive_complexity`, `too_many_arguments` (7); restriction: `allow_attributes_without_reason`; `undocumented_unsafe_blocks`; rustc: `unreachable_pub`, `unsafe_op_in_unsafe_fn`; `deny(unsafe_code)` nếu không cần FFI |
| Suppression | `#[allow(clippy::x)]`; dùng `#[expect(clippy::x)]` khi tạm thời ⇒ stale detection tự động (lint hết fire thì `expect` báo). |
| Changed-set | crate-level (`-p <crate>`), **không** file-level. Public API đổi ⇒ phải build crate phụ thuộc. |
| Precondition | `cargo metadata` chạy được; feature set (`--all-features` khác `--all-targets`). |

## Java

| | |
|---|---|
| Fast tier | `javac -Xlint:all -Werror --release N` + **Error Prone** + PMD curated ruleset + CPD `--minimum-tokens 100` + ArchUnit tests + Maven Enforcer (`dependencyConvergence`, `requireUpperBoundDeps`, `bannedDependencies`) |
| Slow tier | SpotBugs + find-sec-bugs (SECURITY) + `US_USELESS_SUPPRESSION`; PMD `UnnecessaryWarningSuppression`; pitest |
| Exclude | Checkstyle formatting (formatter lo layout), full SpotBugs ở fast gate, jQAssistant, jdeps-as-gate, japicmp (trừ khi publish library) |
| Config | `errorprone.cfg` (@argfile), `spotbugs-exclude.xml`, `pmd-ruleset.xml`, `checkstyle.xml`, `suppressions.xml`, ArchUnit test sources |
| Suppression | `@SuppressWarnings("Check")`, `@SuppressFBWarnings(value, justification)`, `// NOPMD`, `// CPD-OFF/ON` |
| Stale detection | SpotBugs `US_USELESS_SUPPRESSION_ON_*` (4.9.2+), PMD `UnnecessaryWarningSuppression` (7.14+ experimental). Error Prone/javac: **không có** ⇒ multiplexer audit. |
| Giới hạn đã verify | **ArchUnit không diễn đạt được ràng buộc file-level** (chỉ class/package/slice/layer). Ràng buộc file-level ⇒ Checkstyle `FileSetCheck` hoặc check riêng của CLI. |
| Complexity defaults | PMD: CC 10 (method), NPath 200, Cognitive 15. Sonar S3776=15, S1541=10 (chưa re-read ⇒ `[unverified]`). |

## C++

| | |
|---|---|
| Fast tier | `-Wall -Wextra -Werror` (+ `-Wconversion -Wshadow` warn-first) + clang-tidy curated + `clang-format --dry-run --Werror` (changed lines) + cppcheck `--project=compile_commands.json --cppcheck-build-dir=...` |
| clang-tidy | `.clang-tidy`: `Checks`, `WarningsAsErrors`, `CheckOptions`; `-p build`; `--export-fixes=` (YAML, không tự sửa). Curated: `bugprone-*`, `performance-*`, `modernize-*` (opt-in), `readability-function-cognitive-complexity` (default **25**). Exclude `readability-identifier-naming`, `google-readability-*`, `-Weverything`. |
| Trùng lặp check | `cppcoreguidelines-narrowing-conversions` **là alias** của `bugprone-narrowing-conversions` — không bật cả hai. |
| Suppression | `// NOLINT`, `NOLINTNEXTLINE(...)`, `NOLINTBEGIN/END(...)`. **Không có stale detection trong core** ⇒ multiplexer audit. |
| Include cycle | **Không tool nào phát hiện** (IWYU/clang-format không làm). Lấy graph từ `clang -H`/`-M`, tự chạy SCC. |
| Precondition | `compile_commands.json` phải tươi (`-DCMAKE_EXPORT_COMPILE_COMMANDS=ON`). Không có ⇒ `skipped: no-compilation-database`, **không** fallback im lặng. Không có số liệu đáng tin về tỉ lệ repo lấy được DB ⇒ probe, đừng giả định. |
| IWYU | advisory only; auto-apply phá public header/template. |

## Hệ quả cho CLI

1. Mỗi adapter khai báo **precondition probe** (env, metadata, DB) — thiếu thì `skipped`, không pass.
2. Mỗi adapter khai báo **capability**: `fix`, `suppression_audit`, `incremental`, `sarif_native`.
3. Ba ngôn ngữ có stale-suppression native; C++/Error Prone/javac không ⇒ **audit phải nằm ở CLI**, không thể delegate.
4. C++ không có file-level dependency graph sẵn ⇒ DEP-001 cần extractor riêng cho cả 4 ngôn ngữ; chỉ Java/Python/Rust có tool gần đúng.

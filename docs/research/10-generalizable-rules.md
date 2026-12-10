# 10 — Rule catalog: generalizable vs specific

> **STATUS: bị `50` thay thế khi mâu thuẫn.** Phân loại chốt (hard / advisory / protocol /
> skill / merge / drop) nằm ở `50` §2 — đây là nguồn duy nhất, không đếm lại ở file này.
> Tiêu chí 3-test ở §0 đã bị thay bằng tiêu chí 4 bước ở `50` §1.

Nguồn: `artifacts/research/python-rust-research.md`, `artifacts/research/java-cpp-static-analysis-research.md`, cộng với `00-problem-model.md`.
Mọi tên tool/flag dưới đây đã đối chiếu primary source trong hai artifact đó.

## 0. Ba tiêu chí phân loại

Một rule là **GENERALIZABLE** chỉ khi thoả cả ba:

1. **Failure mode tồn tại ở mọi ngôn ngữ** — không phải đặc thù ecosystem.
2. **Predicate diễn đạt được độc lập ngôn ngữ** — graph property, size, ratio, presence, shape. Không phải "đúng theo framework X".
3. **Chỉ phần *extraction* khác nhau** — lấy import graph / function spans / test discovery từ tool của từng ngôn ngữ.

Ngược lại, **SPECIFIC** khi:

- Giá trị đúng **đổi theo version ecosystem** (clippy group membership, ruff rule rename, Pydantic API). Cost của tri thức cũ > cost search ⇒ đừng ship thành rule; ship **pointer + probe**.
- Đã có native tool làm được bằng một lệnh ⇒ ship **adapter**, không ship rule text.
- Predicate phụ thuộc kiến trúc riêng của repo (tên layer, tên target) ⇒ là **config**, không phải rule.

## 1. Bảng rule generalizable

Cột `Tier`: **H** = hard (exit code), **P** = protocol artifact (bắt record có shape), **S** = skill/judgment.
Cột `Bypass`: nước đi rẻ hơn sửa thật mà check phải đóng hoặc đếm.

### Boundary

| ID | Claim | Predicate độc lập ngôn ngữ | Extraction per language | Tier | Bypass |
|---|---|---|---|---|---|
| DEP-001 | Không có import cycle ở **file granularity** | SCC (Tarjan) trên import graph; fail nếu SCC chứa file trong changed set | Py: `ast` import; Rust: `use`/`mod` + crate graph; Java: class deps (jdeps/bytecode); C++: `#include` từ `clang -H`/`-M` | H | khai báo "cycle ngoại lệ" trong config; lazy import |
| DEP-002 | Layer chỉ phụ thuộc xuống | Mọi edge (u→v) phải có `layer_index(v) >= layer_index(u)`; ma trận allow khai báo | import-linter / tach (Py), ArchUnit (Java), CMake `target_link_libraries` (C++), `Cargo.toml` deps (Rust) | H | đổi layer map; thêm `TYPE_CHECKING` import để lách runtime graph |
| DEP-003 | Cấm cạnh cụ thể | Edge ∈ forbidden set | như trên | H | như trên |
| DEP-004 | File budget | `wc -l` ≤ 800 soft / 1500 hard; file mới phải < soft | language-neutral | H | generated file không đánh dấu; tách file rỗng |
| DEP-005 | Function budget | CC ≤ 10, cognitive ≤ 15, nesting ≤ 3, params ≤ 7, length ≤ 60; **ratchet trên changed function** | Py: radon/lizard; Rust: clippy `too_many_lines`/`cognitive_complexity`/`too_many_arguments`; Java: PMD `CyclomaticComplexity`(10)/`CognitiveComplexity`(15); C++: `readability-function-cognitive-complexity` (default 25) | H (warn first) | chẻ hàm vô nghĩa; suppress per-function |
| DEP-006 | Public surface tối thiểu | Symbol export ra ngoài module không được dùng ở ngoài | Py: `__all__` + `_private`; Rust: `unreachable_pub`, `redundant_pub_crate`; Java: `public` vs package-private; C++: header thuộc target nào | H (slow) | đánh dấu `pub` rồi suppress |
| DEP-007 | Không lặp cấu trúc (clone type-2) | Hash AST đã chuẩn hoá identifier; tỉ lệ block trùng trên changed lines ≤ ngưỡng | CPD `--minimum-tokens 100` (Java), jscpd, normalizer riêng | H (slow) | đổi tên biến để phá hash; copy có sửa nhỏ (type-3) |

### Verifier

| ID | Claim | Predicate | Extraction | Tier | Bypass |
|---|---|---|---|---|---|
| TST-001 | Test nằm đúng root, mirror source | mapping `src/a/b.py ↔ tests/a/test_b.py`; test file không có source tương ứng = orphan | glob per language | H | đặt test ngoài root để khỏi bị scan |
| TST-002 | Test chỉ chạm seam công khai | Test không import symbol private (`_x`, package-private, `pub(crate)`, header `internal/`) | AST import của test | H | re-export private symbol thành public |
| TST-003 | Test không mock SUT / không chỉ assert call-count | Heuristic AST + review | — | P | mock tên khác |
| TST-004 | Regression proof cho `fix` | Revert source hunk → ≥1 test đỏ | chạy test 2 lần | H (slow) | test đỏ vì lý do khác (flaky) |
| TST-005 | Public API mới phải có test chạm tới | Static call-graph hoặc dynamic coverage trên entry point khai báo | coverage per language | H | gọi API trong test vô nghĩa |
| TST-006 | Stage tách biệt (unit/integration/e2e) và map vào CI job | marker/path/CI job phải khớp | pytest markers, cargo features, JUnit tags, CTest labels | H | gộp hết vào "unit" |

### Suppression / config (quan trọng nhất — đây là nơi agent lách)

| ID | Claim | Predicate | Extraction | Tier | Bypass |
|---|---|---|---|---|---|
| SUP-001 | Suppression phải nêu rule cụ thể | bare `# type: ignore`, `# noqa`, `// NOLINT`, `@SuppressWarnings` (không tên) = finding | regex + AST comment | H | đặt tên rule rồi ignore sai rule |
| SUP-002 | Suppression phải có reason + expiry/issue | parse annotation; thiếu = finding | regex schema `rule: reason; expires: YYYY-MM` | H | reason rỗng "needed" |
| SUP-003 | Suppression phải còn hiệu lực (stale) | native nếu có; không thì strip-suppressions-rồi-so | Py: `RUF100`, `reportUnnecessaryTypeIgnoreComment`, mypy `warn_unused_ignores`; Rust: `#[expect]`; Java: SpotBugs `US_USELESS_SUPPRESSION`, PMD `UnnecessaryWarningSuppression`; C++/Error Prone/javac: **multiplexer audit** | H | không có (đây là check tự phản) |
| SUP-004 | Tỉ lệ suppression/rule được đếm và có trần | count(rule)/count(files) trend | registry | H | tăng trần |
| CFG-001 | Config tool không được làm yếu đi | diff normalized config vs baseline; loosening (thêm ignore/exclude, hạ severity) cần decision record | per-tool config | H | sửa baseline |
| CFG-002 | Tool version pin | lockfile/pin hiện diện | per-tool | H | dùng latest |

### Process / hygiene

| ID | Claim | Predicate | Tier |
|---|---|---|---|
| SCP-001 | Diff ⊆ scope declared | tập path diff ⊆ scope manifest | H |
| SCP-002 | Commit budget | ≤800 added lines / 10 files; hard 2000 | H |
| SCP-003 | Một concern / commit | heuristic: ≤1 area declared | P |
| DOC-001 | User-visible change có CHANGELOG trong cùng commit | hunk touches code ⇒ CHANGELOG present | H |
| DOC-002 | Comment phải typed hoặc machine-consumed | comment không tag, không phải docstring export/doctest = finding | H |
| DOC-003 | Không có commented-out code | comment parse được như code = finding | H |
| DOC-004 | TODO/FIXME phải có owner + issue | regex | H |
| DOC-005 | Public schema field có description | Py: `Field(description=)` trong `model_json_schema()`; Rust: `///` + `#![deny(missing_docs)]`; Java: Javadoc `@param`/record component; C++: `\param` | H |
| HYG-001 | Không absolute/machine path | regex | H |
| HYG-002 | Không secret | gitleaks-style | H |
| HYG-003 | Không phase-ID trong durable code | regex | H |
| HYG-004 | Không commit file generated/scratch | path + header marker | H |

## 2. Cái KHÔNG generalize — để agent search hoặc để config

| Thứ | Vì sao SPECIFIC | Xử lý |
|---|---|---|
| Rule ID + threshold của từng tool | đổi theo version (clippy group, ruff rename, PMD ruleset) | adapter config; `aw-swe explain` trỏ docs |
| Idiom framework (Pydantic/attrs/dataclass, Spring/Quarkus/Axum, CMake/Bazel) | vô hạn, đổi nhanh | skill trigger ngắn + agent search |
| Chọn abstraction/pattern cho UC | không decidable | P hoặc S |
| Chất lượng đặt tên, domain modeling | không decidable | S |
| Build-system quirks (compile_commands.json, Maven profile, cargo workspace layout) | đặc thù repo | probe + adapter |
| Dependency choice (uv/cargo/maven/cmake) | ecosystem | pointer |
| Structure navigability ("path dự đoán nội dung") | cần benchmark, không phải lint | eval (xem 40) |

## 3. Rule record schema (đề xuất)

```yaml
id: SUP-001
kind: hard            # hard | protocol | soft
claim: "suppression phải nêu rule cụ thể"
trigger: [any-language, diff]
predicate: "suppression comment không có rule id"
extract: {python: "check:py/suppressions", rust: "check:rs/suppressions"}
gate: pre-commit      # pre-commit | pre-push | ci | nightly
bypass: ["đặt tên rule sai"]
fixtures: {red: fixtures/SUP-001/red, green: fixtures/SUP-001/green}
precedence: floor
evidence: [reviews/omp-...-26_12_07.md]
```

Điều kiện vào registry: có **red fixture** + **green fixture**. Không có ⇒ `proposed`, không vào `docs/rules.md`.

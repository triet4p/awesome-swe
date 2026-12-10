# 70 — Architecture: Rust, monorepo, plugin protocol

```
status: decisions của owner, 2026-12-09
thay thế: mọi giả định Python-first trong 30/50. Thứ tự triển khai: 50 §9 (chưa lập kế hoạch).
```

## 0. Quyết định

- **Rust**, Cargo workspace, binary `aw-swe`.
- **Monorepo**: catalog + checks + adapters + skills + fixtures + docs cùng version.
- **Skills** cài vào `~/.agents/skills` bằng `aw-swe skills install`. Mặc định **nhúng trong binary**
  (deterministic, offline, version luôn khớp); `--source <path|url>` để override.
  Marker `.aw-swe-skills.json` (version + hash) để `aw-swe skills status` báo drift.
- **Plugin-first = protocol-first, không phải in-process extension.**

## 1. Workspace

```
Cargo.toml                     [workspace]
crates/
  swe-model/     Finding, Run, Location, Remediation, Severity   — chỉ serde
  swe-registry/  catalog load, lifecycle, doctor
  swe-policy/    bindings, baseline, exceptions, scope
  swe-context/   changed set, FileIndex, imports, language detect
  swe-check/     built-in predicates
  swe-adapter/   native tool: probe → argv → parse
  swe-verifier/  external verifier protocol (process, JSON)
  swe-app/       orchestrate, merge, exit
  swe-report/    text | json | sarif | generated docs
  swe-cli/       bin `aw-swe`
xtask/           fixture runner, docs gen, release, skills embed
plugins/         example verifier (Python) — hợp đồng sống
skills/ rules/ fixtures/ docs/
```

Hướng phụ thuộc (tự dogfood DEP-002):

```
cli → app → {registry, policy, context, check, adapter, verifier} → model
report ← model
```

Cấm: `model` import crate nội bộ; `adapter` ↔ `check` chéo; `verifier` import `check`.

Đặt tên: binary `aw-swe`; crate prefix `swe-*`; thư mục policy trong repo dùng là `.swe/`.

CLI surface: `check · fix · explain · scope · rules · doctor · audit · docs · plugin · skills`.
`check` không bao giờ sửa file; `fix` explicit, chỉ safe + in-scope, recheck sau khi sửa.

## 2. Context — một reader duy nhất

`swe-context` sở hữu: git diff (rename-aware), changed set, language detect, FileIndex
(đọc một lần, hash nội dung), import lists. Check built-in nhận `&Context`, không tự
mở file. Đây là lý do tool không tái tạo chi phí grep bên trong chính nó.

## 3. Ba loại "verifier"

| Loại | Cơ chế | Quyền | Dùng cho |
|---|---|---|---|
| **built-in** | crate Rust, compile-time, nhận `&Context` | toàn bộ context, zero copy | rule lõi (scope, cycle, suppression, schema) |
| **adapter** | spawn native tool, parse output → Finding | chỉ đọc | ruff, pyright, clippy, archunit, clang-tidy |
| **plugin (external verifier)** | spawn process, JSON protocol | context JSON giới hạn + đọc file trong repo | convention riêng của project |

`registry` field `verifier` trỏ một trong ba. Không có loại thứ tư.

Bên trong, cả ba cùng implement một trait:

```rust
trait Verifier {
    fn probe(&self, ctx: &Context) -> Probe;      // ready | skipped(reason) | broken(reason)
    fn plan(&self, ctx: &Context) -> Vec<Invocation>;  // requested scope
    fn run(&self, ctx: &Context) -> RunResult;    // findings + runs[]
}
```

Built-in implement trực tiếp (zero copy). Plugin implement qua `ProcessVerifier` (JSON).
Nhờ vậy một built-in có thể hạ xuống thành plugin mà không đổi kiến trúc — nhưng **không**
serialize mọi thứ qua JSON chỉ để "thuần nhất": đó là tự làm chậm 4–8× cho một lợi ích lý thuyết.

## 4. Plugin protocol v1

### 4.1 Manifest — `.swe/plugins/<name>/plugin.toml`

```toml
name = "proj-x"
version = "0.1.0"
protocol = 1                         # major; host từ chối major khác
command = ["python", "checks/main.py"]
rules = ["rules/LOCAL-001.toml"]     # rule record do plugin ship
applies = ["src/**"]                 # changed paths được giao cho plugin
timeout_ms = 5000
```

Manifest canonical gồm đúng các field trên. `languages` suy ra từ `applies`; `capabilities`
chưa tồn tại vì v1 không hỗ trợ plugin `fix`.

Rule ID của plugin bị **namespace** thành `local/<name>/<ID>`; không được trùng catalog.
`doctor` báo `plugin-id-collision`.

### 4.2 Gọi

Host spawn: cwd = repo root, stdin = context JSON, stdout = result JSON, stderr = log.
Không network (không đảm bảo được sandbox ở v1 — ghi rõ là "không khuyến khích", không phải "cấm").

### 4.3 Context JSON

```jsonc
{
  "protocol": 1,
  "repo": "/abs/path",
  "base": "3f2a91c",
  "changed": [{"status": "M", "path": "src/a.py", "old_path": null}],
  "policy": {"bindings": {"local/proj-x/LOCAL-001": "pre-push"}},
  "files": {
    "src/a.py": {"lang": "python", "size": 1203, "hash": "…", "imports": ["os", "src.b"]}
  }
}
```

`files` chỉ chứa path khớp `applies` của plugin. Host giữ **changed set + scope + policy**;
plugin được đọc file nhưng không được tự quyết "cái gì đã đổi".

### 4.4 Result JSON

```jsonc
{"findings": [ /* đúng Finding schema */ ],
 "runs": [{"rule": "...", "status": "completed|skipped",
           "reason": null, "covered": ["src/a.py"]}]}
```

Phân quyền field: plugin cung cấp `rule, severity, locations, message, evidence, remediation`;
host điền `policy, baseline, suppression, run`, và **override** severity theo rule record/policy.
Plugin không được tự khai `required` hay policy — hai thứ đó thuộc host.

Validation ở host: schema sai ⇒ **exit 2** (`plugin-output-invalid`). Rule ID không khai báo ⇒
`plugin-undeclared-rule`. Thiếu `runs` cho rule đã bind ⇒ `required-run-missing` ⇒ exit 2.

### 4.5 Ràng buộc

- Không được emit finding cho rule không khai báo.
- Không được ghi file ở phase check (chỉ đọc). `fix` phase: v1 không hỗ trợ plugin.
- Timeout ⇒ run `timeout` ⇒ exit 2, không phải pass.
- Output phải deterministic; host sort lại để ổn định.
- Plugin là **protected input** như policy: load từ base ref, thay đổi ở head ⇒ `CFG-001`.

## 5. Vì sao plugin ≠ test script

| | Test script | Verifier plugin |
|---|---|---|
| Đầu ra | pass/fail nhị phân | `Finding[]` có rule, span, severity, evidence, remediation |
| Danh tính | không có | rule ID + namespace; `doctor` kiểm conflict |
| Chính sách | runner quyết | host quyết: baseline, suppression, precedence, gate tier |
| Coverage | không báo | `runs[]` bắt buộc: cái gì chạy, cái gì skip, vì sao |
| Thiếu tool | thường silent skip | **exit 2**, không được giả pass |
| Tin cậy | chạy trong CI của bạn | có thể untrusted: timeout, không ghi, không network khuyến khích |
| Vòng đời | xoá file là hết | có counters, retirement, suppression rate |

Khác biệt cốt lõi: test script **tự khẳng định**; verifier **báo cáo dữ liệu** để host hợp nhất
và ra phán quyết. Nếu plugin tự quyết pass/fail thì nó đã chiếm quyền của policy engine.

## 6. Rust — lựa chọn kỹ thuật

| Việc | Chọn | Lý do |
|---|---|---|
| Plugin in-process | **không** (không dylib) | Rust không có stable ABI; `dylib` plugin gãy theo compiler version |
| WASM | **hoãn** | chỉ cần khi có plugin untrusted bên thứ ba; thêm wasmtime + build chain |
| AST phi-Rust | `tree-sitter` (python/java/cpp) | error-tolerant, đủ cho import graph; Rust dùng `syn` |
| Git | shell `git diff --name-status -z` | semantics rename phức tạp; git luôn có mặt. `gix` sau nếu đo thấy chậm |
| Protocol schema | `serde` + `schemars` | một nguồn: JSON Schema sinh ra cho plugin đa ngôn ngữ |
| Song song | `rayon` cho check/adapter; process cho tool | — |
| Timeout/Windows | job object + kill tree | agent loop không được treo |
| Docs generation | `xtask` | `docs/rules/` sinh từ catalog, không viết tay |

## 7. Thêm protocol/plugin vào binary đã có

### 7.1 Nguyên tắc

- **Schema là artifact versioned**, không phải chi tiết implementation. `xtask` sinh
  `schema/context.schema.json` + `schema/result.schema.json`, commit vào repo.
- **Binary là runner + judge**, không import code plugin.
- Thêm plugin = thêm một directory. **Không rebuild Rust.**

### 7.2 Build cost thực tế nằm ở đâu

| Việc | Rebuild host? |
|---|---|
| thêm/sửa plugin | **không** |
| thêm rule trong plugin | **không** |
| sửa built-in | có |
| thêm field vào Context/Result | có — và đây là schema change |

Mục tiêu thiết kế rút ra: **giữ schema nhỏ và ổn định, đẩy đa dạng vào plugin.** Đừng thêm
field vào Context vì một plugin cần; plugin tự suy ra từ `files[]` + nội dung file.

### 7.3 Versioning

- `protocol = 1`. Additive-only trong major; breaking ⇒ major mới.
- Host chấp nhận đúng major hiện tại; lệch ⇒ exit 2 `plugin-protocol-unsupported`.
- Unknown field: trong context **bỏ qua** (forward-compat); trong result ⇒ `unknown-field` warning,
  không fail.
- `aw-swe plugin doctor` in ra major host hỗ trợ.

### 7.4 Binary cung cấp gì cho plugin author

| Lệnh | Việc |
|---|---|
| `aw-swe plugin init <name> --lang python\|ts\|go\|rust` | scaffold manifest + stub đọc context, xuất result rỗng + fixture mẫu |
| `aw-swe plugin test <dir>` | chạy trên fixture: validate schema, determinism (2 lần), timeout, ghi file, rule không khai báo, `runs` thiếu |
| `aw-swe plugin doctor <dir>` | manifest, command resolve được, rule TOML hợp lệ, namespace collision |
| `aw-swe plugin schema` | in JSON Schema (cho editor/LSP) |
| `aw-swe plugin run <dir> --context <file>` | chạy tay, in raw output |

Điểm cốt lõi: **`plugin test` là CI của plugin**. Author không cần toolchain Rust, không cần
build host, không cần hiểu crate nào.

### 7.5 Ngôn ngữ khác: được, và nên

Protocol là JSON ⇒ plugin viết bằng bất kỳ ngôn ngữ, đúng với mục tiêu "convention của
project, viết bằng ngôn ngữ của project".

- **Không ship SDK** — SDK là thuế bảo trì + version drift. Ship schema + template.
- Helper 30 dòng chỉ khi template lặp lại thật (đo trước).
- Plugin tự parse ngôn ngữ nó cần; host chỉ cấp `files[].imports` cho path khớp `applies`.

### 7.6 Giai đoạn (không phải lịch)

- **Trước khi schema ổn định:** plugin nằm trong monorepo `plugins/`; schema + plugin bump
  trong cùng một PR. Churn không đau vì không có consumer ngoài.
- **Sau khi ổn định:** cho `.swe/plugins/<name>/` per-project. Schema đổi = major.
- Không registry/network cho plugin; discovery = scan `.swe/plugins/*/plugin.toml`.

### 7.7 Promotion: plugin → built-in

Khi contract đã ổn định **và** perf cần, port vào `swe-check`. Giữ plugin làm reference
implementation. Đây là lý do plugin-first không mâu thuẫn với Rust: plugin là nơi thử
nghiệm, built-in là nơi tối ưu.

### 7.8 Acceptance của protocol (test, không phải lịch)

Fixtures bắt buộc: `valid` · `invalid-schema` · `timeout` · `undeclared-rule` · `missing-runs` ·
`wrong-protocol` · `writes-file`. CI chạy **plugin template cũ đã check-in** với host mới ⇒
breaking lộ ra ngay, không chờ người dùng phát hiện.

### 7.9 Khi không dùng plugin

- Rule đã có built-in.
- Rule cần Context sâu (AST đã parse, type info) mà JSON không mang được — dùng built-in.


## 8. Rủi ro riêng của plugin-first

1. **Protocol đóng băng quá sớm** → v1 có consumer thật trước khi tuyên bố stable.
2. **Plugin làm yếu gate** → protected input + base-ref load + không được sửa policy.
3. **Plugin chậm** → mỗi process đọc lại file; giảm bằng `files[]` + imports do host cấp.
4. **Plugin phình thành hệ sinh thái** → ngân sách: plugin chỉ tồn tại khi có ≥1 convention
   riêng của project mà catalog không diễn đạt được; không plugin cho rule đã có built-in.

## 9. Ba tầng: core / packs / project plugins

Plugin-first **không** có nghĩa core được lười. Lazy core sinh ra N plugin khác nhau cho
cùng một convention — tức fork sản phẩm, mất counters chung, mất fixture chung.

| Tầng | Sở hữu | Ví dụ | Ai viết | Version |
|---|---|---|---|---|
| **core** | predicate phổ quát + substrate | cycle, complexity, budget, suppression, scope, schema description, secret, portability | team aw-swe | cùng binary |
| **packs** | ecosystem/framework, **opt-in** | FastAPI `response_model`, Spring layering, CMake target boundary | team aw-swe (và cộng đồng), **qua plugin protocol** | riêng, pin trong policy |
| **project plugin** | vocabulary riêng của repo | `@tool` / `TOOLS` / `capability` | project | trong repo, protected input |

Nguyên tắc chia: **core = predicate, config = topology, plugin = vocabulary.**

- *topology* (layer names, target names, entry points, thresholds) là config — core không
  hard-code.
- *vocabulary* (`@tool` là gì, registry nào) là plugin.

Vì sao packs đi qua plugin protocol, không phải built-in:

1. Protocol được chứng minh bởi chính sản phẩm trước khi mở cho bên thứ ba.
2. Thêm pack không cần build core.
3. Pack bật/tắt theo repo, không làm bẩn repo không dùng framework đó.

## 10. Core không lười — đo được, không phải khẩu hiệu

**Core floor:** mỗi ngôn ngữ hỗ trợ, mỗi trục phải có ≥ 1 rule đã bind:

| Trục | Rule tối thiểu |
|---|---|
| boundary | DEP-001 (cycle) |
| verifier | TST-006 (stage ↔ CI job, zero-collection) |
| legibility | DOC-005 (schema description) hoặc SUP-001 |

`aw-swe doctor --coverage` in ma trận *ngôn ngữ × trục × rule*. Thiếu extraction path = **gap**,
và CI của chính repo fail vì gap. Đây là cách "core không lười" có thể kiểm.

**Ba tín hiệu chứng minh core đủ:**

1. **Two-plugin promotion** — cùng một claim xuất hiện trong ≥ 2 plugin độc lập ⇒ `audit` báo
   `core-candidate`. Core thiếu, không phải project đặc biệt.
2. **Plugin density** — số rule plugin/repo vượt ngưỡng ⇒ review core, không mặc định thêm plugin.
3. **Native coverage** — mỗi ngôn ngữ có adapter cho formatter / linter / type / test tối thiểu;
   thiếu ⇒ `skipped` hiện ra, không im lặng.

**Core không được nuốt:**

- framework semantics (đó là pack)
- topology không có config (đó là config)
- thứ không giữ được FP budget trên repo lạ (naming, comment quality)
- biến thể đúng/sai phụ thuộc team (file budget là config, không phải predicate)

**Rule of thumb:** cùng predicate ở 2 repo với cùng remediation → core. Chỉ khác threshold/topology
→ core + config. Khác vocabulary → pack/plugin.

## 11. Seam harness — SCP-004

**Predicate universal, dữ liệu thuộc project.** "Diff ⊆ tập path cho phép" chạy được cho mọi repo;
cái riêng là *UC nào được chạm path nào*. Nên harness ở `swe-check`, seam data ở `.swe/seams/`.
Không phải plugin — đúng nguyên tắc §9: core = predicate, config = topology.

### 11.1 Dữ liệu

`.swe/seams/<uc>.toml`:

```toml
uc      = "add-parser-variant"
allow   = ["src/parsers/**", "src/registry.rs", "tests/parsers/**"]
deny    = ["src/core/**"]            # thắng allow khi giao
exclude = ["**/*.snap"]              # generated, không tính vào surface
derived_from = "a1b2c3d"             # nguồn derive; null nếu viết tay
```

Scope record (`55` A.3) trỏ tới bằng `uc = "add-parser-variant"`. Không có `uc` ⇒ SCP-004
không áp dụng. Có `uc` mà thiếu seam ⇒ `skipped: no-seam` (warning), **không pass**.

### 11.2 Derive, không viết tay

```bash
aw-swe scope seam derive --uc add-parser-variant --from main..HEAD
```

Đọc diff của reference implementation, gom path thành glob (≥3 file cùng thư mục ⇒ collapse
thành `dir/**`), ghi `derived_from`. Người siết lại rồi commit cùng task. Tool **không** tự bật seam.

Lý do phải derive: viết tay từ trí nhớ cho ra seam sai — quá rộng thì vô dụng, quá hẹp thì chặn
thay đổi hợp lệ. Reference diff là bằng chứng duy nhất về surface thật.

### 11.3 Check

Chạy trong `check`, cùng pipeline với SCP-001:

1. `paths` = diff name-status, rename/copy tính **cả hai vế**, trừ `exclude`.
2. Mỗi path phải match `allow` **và** không match `deny`.
3. Vi phạm ⇒ hard fail; message nêu path, glob bị vi phạm, file seam.

Ràng buộc kế thừa từ SCP-001: config, lockfile, CI cũng phải nằm trong `allow` — nếu không,
agent nới gate bằng cách chạm file ngoài seam.

### 11.4 Ratchet

- **Siết** seam (xoá glob) miễn phí.
- **Nới** seam cần `reason` trong scope record; counters ghi `seam-widened`.
- Seam không fire trong K run ⇒ `seam-dead` (audit), ứng viên xoá.
- `allow` phủ `**` ⇒ `seam-vacuous` (audit): seam tồn tại nhưng không đo gì.

### 11.5 Chi phí và bẫy

Chi phí: O(changed × seams), không build, không replay. Đó là lý do chọn *declared seam* thay vì
*replay golden diff*: replay cần dựng lại base, patch, chạy build — chậm và giòn.

Bẫy: rename (xử lý ở 11.3), case sensitivity (theo repo config, không tự đoán), submodule (so path,
không đệ quy), generated files (phải khai `exclude`, không tự nhận diện), docs/CHANGELOG (khai
tường minh — SCP-001 đã yêu cầu vậy).

Code: `swe-check/src/scope/seam.rs`; `Seam` trong `swe-model`.

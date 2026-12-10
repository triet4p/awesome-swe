# 55 — Scope manifest và rule registry

Hai cơ chế này là phần **duy nhất mới** so với những gì đã có trong flow hiện tại
(plan, review, commit). Mọi thứ khác chỉ là biến prose thành check.

---

## A. Scope manifest (SCP-001)

### A.1 Vấn đề nó giải

"One concern per task" hiện là **tính từ**. Agent có thể sửa 4 file ngoài lề, thêm
dependency, format lại cả repo, đổi config — và mọi gate hiện có vẫn xanh, vì không
có tập nào để so.

Scope manifest biến nó thành **predicate**: `diff paths ⊆ approved paths`.

### A.2 Nguyên tắc: scope được duyệt độc lập với diff

Nếu scope được suy ra từ diff thì check là tautology. Advisor: *"Keep where scope is
authorized independently of the candidate diff."*

⇒ Manifest phải tồn tại **trước** lần sửa đầu tiên, và ghi lại `base` sha tại thời
điểm tạo. Nếu tạo sau khi đã có commit trên base ⇒ warning `scope-after-fact`.

**Ai viết: Main, tại dispatch.** Nguồn là plan/task brief; manifest là projection máy
đọc được của nó. Worker **không** tự viết scope của chính mình — đó là để candidate tự
định nghĩa gate. Worker chỉ được request extension; Main duyệt và append.

Validate lúc tạo: `base` resolve được; mỗi glob match ≥ 1 path tồn tại; không path
ngoài repo; `forbid` không rỗng vô nghĩa. Manifest lưu hash của plan section; section
đổi sau đó ⇒ `stale` (warning), phải tạo lại trước khi check.

### A.3 Format

`.swe/scope/<task-id>.toml`:

```toml
task = "ASW-42"
base = "3f2a91c"                 # merge-base lúc task bắt đầu
created_at = "2026-12-09T10:12:00+07:00"
criteria = ["AC-1", "AC-2"]      # nối sang plan, không bắt buộc cho check
uc = "add-parser-variant"         # tuỳ chọn: bật SCP-004 (xem `70` §11)

allow = [
  "src/parser/**",               # repo-relative, POSIX, ** = xuyên thư mục
  "tests/parser/**",
  ".swe/scope/ASW-42.toml",      # manifest tự cho phép chính nó
]

forbid = [
  "src/parser/vendor/**",        # forbid thắng allow
]
```

Ngữ nghĩa glob: `*` không qua `/`, `**` qua `/`, case-sensitive, không follow symlink
ra ngoài repo.

### A.4 Thuật toán check

```
paths := git diff --name-status -z <base>...HEAD
for entry in paths:
    for p in (entry.path, entry.old_path if rename/copy):
        if not match(allow, p)  -> SCP-001 "outside scope"
        if match(forbid, p)     -> SCP-001 "forbidden path"
```

Chi tiết bắt buộc:

- **Rename/copy tính cả hai vế** (advisor). Xoá file cũng là path.
- **Không** bỏ qua path không phải source: config, lockfile, CI workflow đều phải
  nằm trong `allow` — nếu không, agent không thể lách bằng cách sửa gate.
- Submodule: so path của submodule, không đệ quy.
- `base` không resolve được ⇒ `skipped: bad-base` (warning), **không pass**.
- Không có manifest ⇒ `skipped: no-scope` (warning), không pass.
- Có `uc` và `.swe/seams/<uc>.toml` tồn tại ⇒ SCP-004 chạy thêm trên **cùng** `paths` (rename cả hai vế).
  Có `uc` mà thiếu seam ⇒ `skipped: no-seam` (warning), không pass.

### A.5 Mở rộng scope

Append-only, có lý do và người duyệt:

```toml
[[extension]]
paths = ["docs/parser.md"]
reason = "API doc bắt buộc theo docs-sync"
approved_by = "owner"
at = "2026-12-09T11:40:00+07:00"
```

Đếm số extension/task. > 2 ⇒ tín hiệu **task bị scope sai**, không phải lỗi agent.
Không cho sửa `allow` trực tiếp sau khi tạo (diff của manifest sẽ bị CFG-001 bắt).

### A.6 Finding

```
src/util/strings.py:1 -> SCP-001 outside task scope ASW-42
  evidence: path ∉ allow
  policy:   .swe/scope/ASW-42.toml
  action:   revert path, or extend scope with a reason
  verify:   aw-swe scope check --task ASW-42
```

### A.7 Nó KHÔNG làm gì

- Không phán "thay đổi này có một concern không" (ngữ nghĩa) — đó là SCP-003, đã drop.
- Không phán code đúng/sai.
- Không thay review. Nó chỉ chặn **blast radius**.

---

## B. Rule registry

### B.1 Vấn đề nó giải

Rule hiện là **đoạn văn trong file**. Không ID ⇒ không tham chiếu được, không đếm
được, không retire được, không biết rule nào đang bị lách. Advisor: *"Zero findings are
not a retirement signal until you know how often the rule applied and actually ran."*

Registry cho mỗi rule một **định danh + vòng đời + số đo**.

### B.2 Layout

Hai lớp, không lẫn:

```
# catalog — sản phẩm, ship một lần
rules/<ID>.toml
fixtures/<ID>/{red,green}/

# policy — thể hiện per-repo
.swe/policy.toml        # rule nào bắt buộc, gate nào, override threshold; pin catalog version
.swe/exceptions.toml    # SUP-002 grants
```

Lý do tách: rule definition không copy vào từng repo (drift), nhưng binding phải nằm
trong repo (tái lập được, review được, load từ base ref).

Ở v1, catalog **chỉ chứa rule sắp được bind** — không pre-populate toàn bộ 30 rule.
Rule chưa có fixture + binding không phải record, chỉ là đề xuất trong docs.

### B.3 Record schema

```toml
id = "SUP-001"
version = 1
kind = "hard"                     # hard | advisory | protocol | skill
claim = "suppression phải nêu rule id cụ thể"
trigger = ["python", "rust", "java", "cpp"]   # ngôn ngữ áp dụng
applies = { include = ["**/*.py", "**/*.rs"], exclude = ["vendor/**"] }

verifier = "check:suppression/bare"           # hoặc "native:ruff:PGH004"
predicate = "comment dạng '# noqa' / '# type: ignore' không có [rule-id]"

binding = { gate = "pre-commit", required = true, severity = "error" }
precedence = "floor"              # floor | project | default
verdict = "code"                  # code | artifact | consumer  (xem B.3b)
# consumer = "reviewer"           # bắt buộc khi kind = "protocol"

bypass = [                        # nước đi rẻ hơn sửa thật
  "đặt tên rule nhưng không phải rule thật",
  "noqa ở file level thay vì line",
]
fixtures = { red = "fixtures/SUP-001/red", green = "fixtures/SUP-001/green" }
evidence = ["reviews/omp-awesome-swe-26_12_07.md"]  # incident đã sinh ra rule
status = "active"                 # draft | active | deprecated | dead
owner = "owner"
```

### B.3b — "Green" nghĩa là gì, theo `kind`

Cấu trúc hoá không làm rule mềm trở nên đúng/sai. Nó làm **chủ thể của verdict** rõ ràng.
Mọi rule đều có green/red; điều khác nhau là *cái gì* được phán.

| kind | verdict trên | green | red | ai quyết |
|---|---|---|---|---|
| hard | code | predicate không vi phạm | vi phạm | máy |
| advisory | code | metric không xấu đi (ratchet) | xấu đi | máy, không block |
| protocol | artifact | record đủ field + reference tồn tại + **consumer đã disposition** | thiếu / reference chết / chưa disposition | máy check shape, consumer quyết nội dung |
| skill | consumer | không có verdict trên code; tín hiệu là disposition + rejection rate | — | người |

Luật chống theatre: **record chưa được consumer disposition thì fail**, không phải pass.
Nếu chỉ cần "record tồn tại", agent sẽ viết record đẹp cho quyết định tồi — đúng
Goodhart mà registry sinh ra để chặn.

Hệ quả: rule `protocol` bắt buộc khai báo `consumer`. `doctor` báo `protocol-no-consumer`.
`verdict` là field bắt buộc; `doctor` báo `kind-verdict-mismatch` khi cặp không khớp bảng trên
(ví dụ rule khai `hard` nhưng thực chất chỉ kiểm sự tồn tại của record).

### B.4 Vòng đời

```
draft ──(red+green pass)──> active ──(superseded)──> deprecated
                              └──(0 fire / K runs, applicable>0)──> dead
```

- `draft`: có claim, chưa có fixture. **Không** vào generated docs, không vào gate.
- `active`: có fixture đỏ + xanh; có binding; xuất hiện trong `docs/rules.md`.
- `deprecated`: còn trong lịch sử, không chạy.
- `dead`: không fire trong K lần chạy dù có áp dụng. Ba khả năng: đã đúng by
  construction (xoá), chưa từng được wire (nối), hoặc sai (viết lại). `doctor` báo.

### B.5 `doctor` — lint chính ruleset

Chạy được mà không cần đọc 40 file:

| Check | Bắt gì |
|---|---|
| duplicate-id | hai file cùng ID |
| orphan-rule | `verifier` không tồn tại |
| orphan-check | check không gắn ID nào |
| missing-fixture | active mà thiếu red hoặc green |
| failing-fixture | check không fire trên red / fire trên green |
| shadowed | rule B không bao giờ fire khi A fire (cùng span + A chặt hơn) |
| threshold-conflict | hai rule trên cùng metric, hướng ngược nhau |
| unbound | active nhưng `binding.required = false` và không gate nào |
| dead | 0 fire / K runs, `applicable > 0` |
| stale-grant | SUP-002 hết hạn hoặc target không còn tồn tại |

### B.6 Đếm — thứ khiến rule có thể bị xoá

Mỗi rule ghi (trong CI artifact, tổng hợp vào `docs/rules.md`):

```
applicable   số lần rule áp dụng
fired        số lần fire
suppressed   số lần bị suppression hợp lệ
fixed        số lần finding dẫn tới sửa
false_pos    số lần được báo là FP
baseline     số finding pre-existing
```

Hệ quả trực tiếp:

- `fired` cao + `fixed` thấp ⇒ gate đang bị phớt lờ, hoặc rule sai.
- `suppressed` tăng dần ⇒ **rule sai**, không phải codebase xấu (signal chính cho
  "agent tối ưu proxy").
- `false_pos` > ngưỡng ⇒ demote hoặc xoá.
- `applicable = 0` ⇒ rule không áp dụng cho repo này; không phải thành tích.

### B.7 Precedence và conflict

- Precedence là **data** (`floor > project > default`).
- Hai finding cùng span, cùng precedence ⇒ **lỗi của ruleset**, báo người.
- Agent **không bao giờ** trọng tài conflict.
- Không silent-drop: finding thấp hơn hạ xuống `advisory`, vẫn hiện.

### B.8 Registry là gate input

`.swe/rules/`, `.swe/policy.toml`, `.swe/exceptions.toml`, workflow, pin đều là
**protected input**:

- Load từ **base ref** khi chạy PR (amendment trong `50` §7).
- Thay đổi ở head ⇒ `CFG-001 policy-changed`, cần approval.
- Nếu không, candidate tự định nghĩa lại gate của chính nó — đúng lỗi đang muốn diệt.

### B.9 Bind native trước

Nếu native đã làm được: `verifier = "native:ruff:PGH004"`, `swe` chỉ chuẩn hoá
output + bắt buộc + đếm. Chỉ viết check mới khi native không có (ví dụ: reason +
expiry của suppression; scope; cycle ở C++; stale NOLINT).

### B.10 Generated docs

`docs/rules.md` sinh từ registry: ID, claim, kind, gate, native/verifier, bypass,
số đo. **Không viết tay.** Prose không thể drift vì prose không tồn tại độc lập.

---

## C. Hai cơ chế này khớp nhau thế nào

```
task start ──> .swe/scope/<task>.toml        (Main ghi, duyệt cùng plan)
                    │
agent làm việc ─────┤
                    ▼
              swe check --changed
                    │
        ┌───────────┼──────────────┐
        ▼           ▼              ▼
   SCP-001      SUP-001/002     native adapters
   diff ⊆ scope  suppression     ruff/clippy/...
        │           │              │
        └───────────┴──────┬───────┘
                           ▼
              Finding[] + runs[] coverage
                           ▼
                  1 (violation) / 2 (not run) / 0
```

Điểm mấu chốt: **scope trả lời "được phép chạm gì", registry trả lời "kiểm bằng gì,
ai duyệt, đếm bao nhiêu"**. Thiếu một trong hai thì quay lại đúng trạng thái cũ:
rule không ID (không retire được) hoặc diff không biên (không biết agent đã chạm gì).

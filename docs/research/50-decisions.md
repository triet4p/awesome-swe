# 50 — Final design decisions (v1, accepted)

```
status: accepted (owner ruling, 2026-12-09)
authority: thay thế 10/30 khi mâu thuẫn. 60 là memo nguyên văn của advisor.
participants: owner · Main · task-advisor (ASW-R1/A1/C1)
```

## 0. Owner ruling

- **Ba chỗ Main bất đồng advisor: theo Main.** Owner: "tôi nghĩ theo bạn vẫn hợp lý hơn."
  → DEP-004 (file budget), SCP-002 (commit budget), DOC-003 (commented-out code) giữ ở mức advisory/note với predicate đã thu hẹp.
- **Toàn bộ còn lại: theo advisor**, trừ 2 amendment của Main: điều kiện acceptance của lần bind đầu (§9) và loading policy từ base ref (§7).
- Còn mở: §11 (2 câu).

## 1. Tiêu chí phân loại — bản chốt (thay 3 test cũ)

Lý do thay: 3 test cũ hỏi "ý tưởng này có portable không", trong khi câu hỏi đúng là **"gate có cưỡng chế được không"**.

Advisor, nguyên văn: *"The tests in `10` §0 answer the wrong question: whether an idea looks portable, not whether a gate can enforce it."*

Thứ tự áp dụng, dừng ở cái đầu tiên khớp:

1. **CODE** nếu: contract phát biểu trên **observable artifact**; manifest nêu **scope + verifier + required event**; có **red fixture** và **green fixture cho case lân cận hợp lệ**; finding **chỉ nói điều verifier quan sát**. Nếu contract nói "meaningful" mà verifier đo "called" ⇒ trượt.
2. **PROTOCOL** nếu: workflow hiện có nêu **record + consumer + quyết định consumer đưa ra + thời điểm**. Validate shape + reference máy móc; disposition do consumer đưa. **Không có consumer ⇒ không có record bắt buộc.**
3. **SKILL** nếu: nêu trigger + hướng dẫn chọn/thứ tự, **không** claim gate verdict. Còn lại ⇒ **drop**.
4. Native đã chứng minh contract ⇒ **bind native**, không viết lại.

Kèm theo, advisor: *"Sharing a graph algorithm does not make two graph contracts equivalent"* — tái dùng checker qua ngôn ngữ chỉ khi contract **và** fixture expectations sống sót qua mapping.

## 2. Rule set chốt — advisor nói gì, Main nhận gì

| ID | Advisor | Main | Final |
|---|---|---|---|
| DEP-001 | "Opt in for a declared graph with reliable extraction; reject newly cyclic edges and show a cycle path" | nhận | **hard, pre-push/CI**; ratchet trên cạnh mới; finding in cycle path |
| DEP-002 | "Keep as a repository-declared edge policy … not a universal layer ordering" | nhận | **hard**; allow/deny; layer chỉ là một dạng |
| DEP-003 | "Merge into DEP-002 as explicit denies" | nhận | **merge** |
| DEP-004 | "Drop the default line-count gate" | **giữ** (owner ruling) | **advisory ratchet**: file đã vượt ngưỡng không được tăng; file mới < soft cap |
| DEP-005 | "Keep advisory, opt in per native metric … drop the shared thresholds and the five-metric bundle" | nhận | **advisory**, per native metric, pin version, so like-for-like |
| DEP-006 | "Drop … review intended consumers and compatibility" | nhận | **skill** |
| DEP-007 | "Drop the clone gate … native clone reports as review hints" | nhận | **skill** (native CPD/jscpd là hint) |
| DEP-008 | Main đề xuất (2026-12-10) — "coupling chưa có gate nào" | nhận | **advisory ratchet**: fan-out per file không được tăng so với base; metric lấy từ import graph đã có cho DEP-001 |
| TST-001 | "Drop source mirroring; merge discovery into TST-006" | nhận | **merge vào TST-006** |
| TST-002 | "Merge declared test import boundaries into DEP-002 … not an underscore heuristic" | nhận | **merge vào DEP-002** |
| TST-003 | "Keep as test-review guidance … call counts can be correct for retry contracts" | nhận | **skill** |
| TST-004 | "Keep for regression fixes … record base/head revisions, the targeted command, expected failure and pass" | nhận | **protocol**; không auto-revert |
| TST-005 | "Drop the API-touch gate … not proof that a line executed" | nhận | **skill** (merge TST-003) |
| TST-006 | "Keep for declared stages … fail unexpected zero collection" | nhận | **hard, CI** |
| SUP-001 | "Keep and ship first … reject bare and wildcard forms" | nhận | **hard, pre-commit** |
| SUP-002 | "Keep for exceptions … rule, target, rationale, expiry, approval reference" | nhận | **protocol**; code validate match + date |
| SUP-003 | "Keep per tool and suppression form … report unsupported coverage explicitly" | nhận | **hard, CI/nightly**; unit = tool × version × form |
| SUP-004 | "Drop the cap … report new grants and suppressions by rule and project" | nhận | **drop**; chỉ reporting |
| CFG-001 | "Keep protected review of gate inputs … automate only enumerated invariants" | nhận | **protocol** |
| CFG-002 | "Keep … verify that the required invocation uses the locked tool version" | nhận | **hard, CI** |
| SCP-001 | "Keep where scope is authorized independently of the candidate diff … including both sides of renames" | nhận | **hard, pre-push** |
| SCP-002 | "Drop the default commit budget" | **giữ** (owner ruling) | **warn 800 / hard 2000** |
| SCP-003 | "Drop the standalone rule; merge task intent into the SCP-001 scope record" | nhận | **merge** |
| SCP-004 | Main đề xuất (2026-12-10) — "thay đổi thuộc UC X chỉ chạm seam đã khai báo" | nhận | **hard**, chỉ áp dụng khi scope khai `uc` **và** seam tồn tại; harness ở `70` §11 |
| DOC-001 | "Keep only where a release process consumes the record" | nhận | **protocol**, PR scope |
| DOC-002 | "Drop mandatory comment tags … enforce a tag only as part of a named consumer's input contract" | nhận | **skill** |
| DOC-003 | "Drop the parser gate" | **giữ** (owner ruling) | **note**, thu hẹp: comment parse được **và** tham chiếu identifier trong cùng file |
| DOC-004 | "Drop the TODO regex gate … record in the existing tracker" | nhận | **skill** |
| DOC-005 | "Keep for explicitly registered exported schemas … do not claim that presence proves quality" | nhận | **hard, CI** |
| HYG-001 | "Keep narrowly … do not ban absolute paths that are part of a deployment contract" | nhận | **hard**, theo form khai báo |
| HYG-002 | "Keep … pinned secret scanner … redact matched values" | nhận | **hard, pre-commit** |
| HYG-003 | "Drop the generic phase-ID regex … opt in only when the workflow defines an exclusive token namespace" | nhận | **opt-in per repo** |
| HYG-004 | "Keep as a tracked-path policy … explicitly permit generated artifacts the repository ships" | nhận | **hard, pre-commit** |

## 2b. Metric policy — đo trước, gate sau

Coupling/cohesion **không** thành gate ở v1. Lý do: metric cần đơn vị `module`, mà `module` chỉ
tồn tại khi boundary được khai báo (DEP-002 config). Repo flat ⇒ metric vô nghĩa. Thứ tự đúng là
**structure trước, metric sau**.

**Đo, không gate** — `aw-swe audit --metrics`: không exit code, không finding, không counters.

| Số đo | Đơn vị | Ghi chú |
|---|---|---|
| `Ca`, `Ce`, `I = Ce/(Ca+Ce)` | module đã khai báo ở DEP-002 | chỉ report khi boundary tồn tại; nếu không ⇒ `undefined` |
| fan-out per file | file | histogram + top 20; proxy cho locality bias |
| fan-in per module | module | phân biệt "core thật" với orphan |
| change surface | UC | số path chạm, từ SCP-004 |

**Bị loại: LCOM/cohesion.** Không tương quan ổn với defect, dễ lách bằng cách di chuyển method.

**Promote thành gate khi đủ cả 3:** (a) chỉ ra regression cụ thể nó bắt được; (b) ngưỡng lấy từ
≥2 repo độc lập; (c) ratchet, không absolute. Chưa đủ thì ở lại `audit`.

**Ứng viên gần nhất:** DEP-008. Advisory trước; hard khi có dữ liệu 2 repo.

## 3. Vì sao nhóm bị drop — để nó không quay lại

| Nhóm | Rule | Lý do chung |
|---|---|---|
| Proxy không chứng minh tên rule | TST-005, DOC-002, DOC-003 (một phần), DOC-001 (hard) | Portable + deterministic nhưng đo thứ khác: "được gọi" ≠ "có nghĩa"; "có tag" ≠ "hữu ích"; "có changelog" ≠ "user-visible" |
| Sai đơn vị | SUP-004 | Ratio theo file có thể cải thiện bằng cách thêm file |
| Không có consumer | DOC-004 | Tracker đã tồn tại; comment là hệ tracking thứ hai |
| Ngữ nghĩa không đồng nhất | DEP-006 | "Unused trong repo" ≠ "không phải public API" (consumer ngoài repo không có trong graph) |
| Merge | DEP-003, TST-001, TST-002, SCP-003 | Cùng extractor/policy/diagnostic |

## 4. `Finding` contract (advisor, accepted)

Thay `fix.text` bằng contract đầy đủ:

```jsonc
{
  "rule": "SCP-001",
  "tool": "aw-swe",
  "native": null,
  "severity": "error",
  "locations": [
    {"role": "primary", "path": "src/util/strings.py", "span": [1, 1]},
    {"role": "policy",  "path": ".swe/scope/ASW-42.toml", "span": [4, 9]}
  ],
  "evidence": {"observed": "path outside allow-list", "expected": "path ∈ allow"},
  "policy": {"source": ".swe/scope/ASW-42.toml", "why_blocking": "required pre-push gate"},
  "message": "outside task scope ASW-42",
  "remediation": {
    "action": "revert this path, or extend scope with a reason",
    "verify": "aw-swe scope check --task ASW-42",
    "edits": []
  },
  "baseline": "new",
  "suppression": null,
  "run": "scope:ASW-42"
}
```

Quy tắc: finding **chỉ nói điều verifier quan sát**; không có verified edit thì nói rõ, không bịa.
Với plugin: plugin chỉ cấp `rule, severity, locations, message, evidence, remediation`;
`policy/baseline/suppression/run` do host điền, severity bị host override theo policy.

## 5. Execution scope (advisor, accepted)

- Adapter trả **planned invocations**: working dir, analysis units, **requested vs covered scope**.
- Tách bạch ba thứ: *what changed* / *what ran* / *where a finding appeared*.
- Check ở package/project level: report diagnostic ngoài diff nếu affected; impact không xác định ⇒ chạy declared project scope hoặc đánh dấu run incomplete.
- `runs[]`: required/optional, covered scope, lý do incomplete.

## 6. Exit codes (advisor, accepted)

```
0  mọi required run chạy xong, không có blocking finding
1  có policy violation (finding mới / budget vượt)
2  required run bị skip / timeout / unparseable  ← kể cả khi có finding khác
```

## 7. Policy files (advisor, accepted + 1 amendment)

```
.swe/
├─ policy.toml         bindings, selectors, gate tiers; pin catalog version
├─ exceptions.toml     SUP-002 grants (rule, target, rationale, expiry, approval)
├─ scope/<task>.toml   SCP-001
└─ baseline.json       ratchet

# catalog (sản phẩm, không copy vào từng repo)
rules/<ID>.toml        xem 55
fixtures/<ID>/{red,green}/
```

- Pin tool trong lock hiện có của repo.
- **Amendment (Main):** policy/rules/exceptions load từ **base ref** của PR, không phải head. Thay đổi ở head ⇒ finding `CFG-001 policy-changed`, cần approval. Nếu không, candidate tự định nghĩa lại gate của mình.
- Không cấu hình home-dir nào ảnh hưởng required result.
- Bảo vệ cùng lúc: workflow + pin + policy + rules + exceptions.

## 8. Gate tiers

| Tier | Chạy khi | Nội dung |
|---|---|---|
| fast | pre-commit / mỗi lượt sửa | format, lint changed, type incremental, SCP-001, SUP-001, HYG-001/002/004, DOC-003(note), DEP-004(advisory), DEP-008(advisory) |
| full | pre-push / PR | full lint, DEP-001/002, DEP-005, TST-006, DOC-005, CFG-002, SCP-004 |
| slow | nightly | SUP-003 full, TST-004, DEP-007 hints, mutation |

## 9. Thứ tự triển khai

**Chưa lập kế hoạch.** Không có mốc ngày/tuần trong design docs.

Ràng buộc khi lập kế hoạch sau này (không phải lịch): rule đầu tiên được bind phải chứng minh được ba điều **trên cùng một thay đổi** — (a) native tool xanh nhưng `aw-swe` đỏ; (b) thiếu tool ⇒ exit 2; (c) sửa thật ⇒ 0. Không đạt cả ba thì "bind" chưa xảy ra.

## 10. Tín hiệu rủi ro (advisor, accepted)

| Rủi ro | Early signal |
|---|---|
| Agent thoả proxy thay vì sửa defect | mọi blocker được phân loại **fix / valid exception / false positive**; một case hợp lệ chỉ pass được bằng cách làm code xấu đi ⇒ demote binding |
| Xanh bị hiểu là đã cover | fixture: analyzer bị gỡ ⇒ **exit 2**; policy change không duyệt ⇒ **0 merge** |
| CLI thành thuế bảo trì | lần upgrade Ruff đầu tiên: số fixture fail + số sửa shared engine; target **0** shared-engine edit cho format-only; fast-tier p95 warm vs ngân sách 3s |

## 11. Đã chốt (thay phần "còn mở")

**Q1 — Scope manifest do ai sinh.** **Main ghi, tại dispatch, trước dòng code đầu tiên.**
Không suy ra từ plan prose, không cho worker tự viết.

- Nguồn ý định là plan/task brief; manifest là **projection máy đọc được** của nó.
- Worker viết scope của chính mình = candidate tự định nghĩa gate (đúng thứ CFG-001 chống).
- Lệnh: `aw-swe scope init --task <id> --base <ref>` → ghi `base`, `created_at`, hash của plan section.
- Validate lúc tạo: base resolve được; mỗi glob match ≥1 path tồn tại; không path ngoài repo.
- Worker chỉ được **request extension**; Main duyệt và append (append-only). Không rewrite `allow`.
- Plan section đổi sau đó ⇒ manifest `stale` (warning), phải tạo lại trước khi check.

**Q2 — Registry bắt đầu thế nào.** **TOML ngay từ rule đầu, nhưng chỉ tạo record cho rule sắp được bind.**
Không pre-populate 30 draft.

- Lý do: `doctor` + counters chỉ có giá trị khi có ID từ đầu; retrofit ID sau phải sửa docs + reference.
- Nhưng: "registry đầy rule chưa bind" đúng là thứ advisor cảnh báo. Nên catalog **chỉ chứa rule đã có fixture + binding**, cộng tối đa vài `draft` đang trong 1 sprint.
- Lần bind đầu: 4–5 record (SUP-001, SUP-002 shape, CFG-002, SCP-001, DEP-004 advisory).
- Schema đọc **subset** ở v1; key lạ ⇒ `doctor` báo `unknown-key`, không crash ⇒ schema lớn dần không migration.


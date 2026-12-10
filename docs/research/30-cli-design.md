# 30 — Candidate CLI design (để advisor phản biện)

> **STATUS: SUPERSEDED.** Rule/CLI contract chốt ở `50`; kiến trúc Rust + plugin ở `70`.
> Binary là `aw-swe` (các lệnh dưới đây viết `swe` theo bản cũ). `Finding` schema bị thay bởi `50` §4.
> Giữ tài liệu để truy vết, không dùng làm spec.

Mục tiêu: **một interface cho agent**, gom N tool rời rạc, nhiều ngôn ngữ, một shape output, một exit-code contract. Không phải wrapper mỏng.

## 1. Mô hình

```
swe (binary)
├─ registry/     rule records (TOML) + precedence + budgets
├─ adapters/     native tool → Finding
├─ checks/       predicate tự implement (graph, AST, repo invariant)
├─ policy/       config, baseline/ratchet, allowlist, suppression ledger
└─ report/       text (agent), json, sarif (output), docs/rules.md (generated)
```

Nguyên tắc: **Finding là sản phẩm**, CLI chỉ là multiplexer + policy engine.

## 2. Finding schema (nội bộ — không phải SARIF)

```jsonc
{
  "rule": "DEP-001",            // registry id (bắt buộc)
  "tool": "swe|ruff|clippy|archunit",
  "native": "F401",             // id gốc, để tra docs
  "severity": "error|warning|note",
  "path": "src/a.py",
  "span": {"start": 12, "end": 18},   // line-based; col optional
  "message": "...",
  "fix": {"kind": "edit|command", "text": "..."} | null,
  "baseline": "new|pre-existing",
  "suppression": null | {"kind":"noqa","reason":"...","expires":"2027-01"},
  "provenance": {"argv": [...], "exit": 0, "partial": false}
}
```

**Vì sao không dùng SARIF làm model nội bộ:** SARIF 2.1.0 là chuẩn tốt để *xuất* (GitHub code scanning, VS Code), nhưng lossy khi merge: severity scale khác nhau, suppression state chỉ một số emitter có, fingerprint không đồng nhất. Giữ SARIF làm output format; model nội bộ giữ đủ ngữ nghĩa.

## 3. Lệnh agent-facing (giữ nhỏ)

| Lệnh | Việc |
|---|---|
| `swe check [--changed BASE] [--fast\|--full] [--json\|--sarif]` | chạy toàn bộ gate áp dụng, gộp finding, policy/ratchet |
| `swe fix [--changed]` | chỉ autofix an toàn (ruff `--fix`, clippy `--fix`, clang-format) rồi re-check |
| `swe explain RULE` | contract: claim, predicate, bypass surface, ví dụ đỏ/xanh, gate |
| `swe scope init\|check` | scope manifest per task; check diff ⊆ scope |
| `swe rules [--unbound] [--dead]` | registry: rule chưa có check, check chưa từng fire |
| `swe doctor` | lint **chính ruleset**: trùng trigger, rule bị shadow, ngưỡng mâu thuẫn, orphan |
| `swe audit` | coverage rule↔check, suppression rate, baseline age, adapter skip rate |
| `swe docs` | sinh `docs/rules.md` từ registry |

Agent chỉ cần nhớ `swe check` + `swe fix` + `swe explain`.

## 4. Exit code

```
0  sạch (kể cả pre-existing dưới ngưỡng)
1  có finding mới / budget vượt
2  lỗi tool hoặc config (agent KHÔNG được cố "sửa" — báo người)
```

Không pass-through exit code native. Lý do: `clang-tidy` trả 1 cho mọi finding, `cargo` trả 101 khi panic, `ruff` trả 1 cho cả warning — không đồng nhất.

## 5. Ratchet / baseline

- `policy/baseline.json`: fingerprint → count. Fingerprint = `hash(rule, path, normalized snippet)`, **không** dùng line number (line shift không tạo finding mới).
- `check` chỉ fail khi `new > 0` hoặc budget tăng.
- `swe baseline update` yêu cầu reason + ghi vào `CHANGELOG`/decision; không có ⇒ chạy từ chối.
- Mục đích: legacy không làm gate chết; agent không có động cơ thêm suppression hàng loạt.

## 6. Gate tiers

| Tier | Thời điểm | Nội dung | Ngân sách |
|---|---|---|---|
| fast | mỗi lần agent sửa (hoặc pre-commit) | format, lint changed files, type incremental, repo invariants (budget, scope, suppression, docs, phase-id) | < 3s |
| full | pre-push / PR | full lint, import graph + cycles, complexity toàn repo (ratchet), ArchUnit | < 3 phút |
| slow | CI nightly | mutation, e2e, SpotBugs, cargo-deny, sanitizers | không giới hạn |

## 7. Adapter contract

```python
class Adapter:
    name: str
    languages: set[Lang]
    caps: Caps            # fix, suppression_audit, incremental, sarif_native
    def probe(ctx) -> Probe   # ready | skipped(reason) | broken(reason)
    def argv(ctx) -> list[str]
    def parse(stdout, stderr, exit) -> list[Finding]
```

Bắt buộc:
- `probe` phải kiểm tra precondition (env, `compile_commands.json`, `cargo metadata`, build tool).
- `parse` phải xử lý output rỗng/không parse được ⇒ finding `tool-output-unparsed` (không phải pass).
- Tool trả exit ≠ 0 mà không có finding parse được ⇒ `tool-broken`, exit 2.

## 8. Rủi ro đã thấy

1. **CLI thành wrapper mỏng**: agent vẫn phải hiểu `ruff` vs `clippy`. Chống: mọi thứ agent cần (rule id, fix hint, gate tier) phải nằm trong Finding; cấm output raw tool.
2. **False positive giết adoption**: C++ `-Wconversion`, `bugprone-narrowing`, `-Wshadow` noisy trên legacy. Chống: warn-first, ratchet, fixture đo FP.
3. **Tốc độ**: full clippy/clang-tidy trên repo lớn vượt ngân sách fast. Chống: changed-set + cache theo content hash + timeout per adapter.
4. **Config drift**: agent sửa `pyproject.toml`/`.clang-tidy` để lách (CFG-001).
5. **Agent gaming**: thêm suppression, đổi baseline. Chống: SUP-001..004 + baseline cần reason.
6. **Adapter skip bị hiểu là pass**: chống bằng `skipped` là finding mức warning + `swe audit` báo tỉ lệ skip.
7. **4 ngôn ngữ × N tool = ma trận nổ**: chống bằng "fast tier tối thiểu" (mỗi ngôn ngữ ≤4 tool) và chỉ thêm tool khi có incident thật.

## 9. Câu hỏi cho advisor

1. Adapter model trên có chỗ nào sẽ vỡ đầu tiên khi thêm ngôn ngữ thứ 5 (Go/TS)?
2. Nên để **policy** (ratchet, precedence) trong repo hay global? (Repo: tái lập được; global: không drift giữa project.)
3. Finding schema: thiếu field nào mà agent cần để sửa mà không phải đọc thêm?
4. Có nên tách `check` (read-only) và `fix` (mutating) thành 2 binary để tránh agent tự động apply fix sai?
5. Changed-set cho Rust là crate-level ⇒ có nên chấp nhận chậm hơn hay cố map file→crate?
6. Cái gì nên ship trước để chứng minh thesis trong 1 ngày?

# 90 — Advisor brief

```
task_id: ASW-R1
attempt_id: A1
consultation_id: C1
necessity: accelerator
approval: owner explicitly requested this consultation ("Spawn 1 con task-advisor")
role: task-advisor (read-only)
```

## Đọc gì

Theo thứ tự:

1. `docs/research/00-problem-model.md` — toàn bộ thảo luận owner↔assistant, 7 triệu chứng code, hiện trạng flow, nguyên tắc đã chốt.
2. `docs/research/10-generalizable-rules.md` — catalog rule + tiêu chí generalize.
3. `docs/research/20-lang-adapters.md` — toolchain per language.
4. `docs/research/30-cli-design.md` — candidate CLI.
5. `docs/research/40-code-vs-skill.md` — tiêu chí code/protocol/skill.
6. (tuỳ chọn, để kiểm chứng hiện trạng) `~/.agents/skills/tester/check_repo.py`, `~/.agents/rules/python.md`, `~/.agents/skills/implement-atomic-task/SKILL.md`.

## Leading hypothesis của Main

- Thất bại chính không phải thiếu rule mà thiếu **binding** (rule ↔ check ↔ gate) và thiếu **vòng promote** (observation → rule → gate → retire).
- Mọi thứ có predicate trên (diff, repo, tool output) phải thành code; phần dư mới là skill, và skill phải ngắn + trigger-scoped + kết thúc bằng lệnh verify.
- CLI nên là multiplexer + policy engine (finding schema, ratchet, suppression ledger), không phải wrapper mỏng.
- Research đã xác nhận: SARIF dùng để xuất chứ không làm model nội bộ; 3/4 ngôn ngữ có stale-suppression native, C++/Error Prone/javac thì không ⇒ audit phải ở CLI.

## Đã thử

- Đọc trực tiếp 11 rule + 13 skill + `check_repo.py` + ledger (18 review, 17 decision, 14 lesson).
- Đo: ~55 rule prose, 6 check, 0 binding; 18/18 review log là về flow, 0 về chất lượng code.
- Research 2 nhánh (Python/Rust; Java/C++) đã xong, artifact trong `artifacts/research/`.

## Cần advisor trả lời

1. **Decision table**: với từng nhóm rule trong `10-generalizable-rules.md`, chốt `code | protocol | skill`, kèm lý do một dòng. Chỉ rõ rule nào nên **xoá** hoặc gộp.
2. **Tiêu chí phân loại**: 3 test trong `10` (failure mode phổ quát / predicate độc lập ngôn ngữ / chỉ extraction khác) có chỗ nào sai hoặc thiếu case? Đề xuất tiêu chí thay thế nếu tốt hơn.
3. **CLI**: chỗ nào trong `30-cli-design.md` sẽ vỡ đầu tiên khi thêm ngôn ngữ thứ 5? Finding schema thiếu gì? Có nên tách `check`/`fix`?
4. **Rủi ro**: 3 rủi ro lớn nhất, mỗi cái kèm **early signal đo được** (không phải "cần theo dõi").
5. **Ship order**: cái gì chứng minh thesis trong 1 ngày, trong 1 tuần; cái gì phải chờ.
6. **Bất đồng**: chỗ nào advisor cho là Main đang sai, nói thẳng.

## Ràng buộc output

- Không code, không tạo file. Trả lời trong message cuối.
- Mỗi khuyến nghị phải actionable: tên rule/ID/lệnh cụ thể.
- Đánh dấu `[assumption]` khi phải giả định; không bịa số liệu.
- Không lặp lại nội dung memo; chỉ thêm quyết định, phản biện, hoặc tradeoff.

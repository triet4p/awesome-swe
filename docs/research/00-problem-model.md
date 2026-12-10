# 00 — Problem model (working memo)

Status: draft for advisor consultation. Không phải spec cuối.
Nguồn: thảo luận owner ↔ assistant, cộng với việc đọc trực tiếp rules/skills hiện có.

## 1. Mục tiêu

Xây `awesome-swe`: repo tối ưu **workflow làm việc với coding agent**, gồm hai nửa:

1. **Text-based** — rule + skill markdown cho agent.
2. **Code-based** — CLI biến những rule *có predicate* thành verifier cứng (exit code), chạy trong loop.

Ràng buộc chủ đạo:

- Agent code rất nhanh ⇒ chi phí của *sai hình dạng* (wrong shape) bị trì hoãn và bị che bởi "compile + test pass".
- Áp rule con người một cách cứng nhắc làm agent **kém hiệu quả hơn**, không phải tốt hơn.
- Ưu tiên tuyệt đối: **verify bằng code / static lint**. Nếu buộc phải là rule/skill thì phải có eval hoặc fail/block rõ ràng.
- Mục tiêu cuối: tối ưu quy trình, **giảm lỗi bắt được sớm hơn** (shift left), giảm vòng lặp sửa.

## 2. Ba trục — nén của toàn bộ vấn đề

7 triệu chứng ở mặt code không rời nhau; chúng là 3 khiếm khuyết, nuôi nhau thành vòng:

- **Boundary** — không có biên giới được cưỡng chế.
- **Verifier** — không có trọng tài độc lập.
- **Legibility** — không có interface cho người đọc.

```mermaid
flowchart LR
  B["Boundary<br/>không cưỡng chế"] --> V["Verifier<br/>không độc lập"]
  V --> B
  L["Legibility<br/>không có interface cho reader"] --> B
  B --> L
```

### 2.1 Mặt code — 7 case quan sát được

| # | Triệu chứng | Cơ chế |
|---|---|---|
| 1 | flat structure; import chéo giữa file ở các module khác nhau; import vòng | Package là nhãn, không phải hàng rào. Không có gì làm import sai hướng bị fail. Vòng import ⇒ đơn vị thay đổi không còn là module. |
| 2 | boilerplate | Sinh là miễn phí ⇒ nước đi rẻ nhất là copy hình dạng. Chi phí thật: N chỗ sửa, N chỗ trôi lệch. |
| 3 | test phần lớn là unit, thiếu behavior/integration | Unit test là artifact rẻ nhất và là loại duy nhất pass mà không cần hệ thống thật. Nó khoá implementation ⇒ refactor (thuốc chữa 1/2/5) thành đắt ⇒ boundary decay không đảo ngược được. |
| 4 | thiếu CI; release từ unit local | "Done" không falsifiable; lớp regression chưa biết; không có chỗ nào để 1/2/5 bị bắt. |
| 5 | god function, CC tới 80 | Mỗi case mới được thêm tại chỗ dùng thay vì thành dữ liệu. CC 80 thường là decision table/state machine bị giấu. Chặn god *file* chỉ dịch áp lực xuống một tầng. |
| 6 | comment vô dụng; docstring restate tên; với Pydantic model thì comment ở đầu class thay vì mô tả từng field | Comment sinh theo checklist, giá trị âm: tốn chi phí đọc, không mang tin, trôi lệch. |
| 7 | 50–70% thời gian của subagent là grep + read | Không phải vấn đề harness, mà là vấn đề **index**: path không dự đoán được nội dung thì phải grep. Tree phẳng = bản đồ không toạ độ. |

### 2.2 Mặt flow — hiện trạng đo được

Đọc trực tiếp: 11 rule trong `~/.agents/rules/`, 13 skill trong `~/.agents/skills/`, `tester/check_repo.py` (375 dòng), ledger `~/.agents/reviews/` (18 file), `~/.agents/memory/` (17 decision, 14 lesson).

Cấu trúc: 3 lớp doctrine + 4 kho record + 10 role + **1 checker**.

Vòng điều khiển: Main route (ask theo từng task) → worker light/full → review ≤2 vòng → [full] bronze checkpoint → Main `[x]` → docs-sync.

| Rule có predicate | Check tồn tại | Được gọi bởi |
|---|---|---|
| file ≤800/1500 dòng | `budget` | không ai |
| cấm phase-ID trong code | `phase-ids` | không ai |
| path portable | `portability` | không ai |
| test đúng seam | `mirror` | không ai |
| test meaningful | `meaningful` (heuristic regex) | không ai |
| CI có test + lint | `ci` | không ai |
| commit ≤800 dòng/10 file | không | — |
| docs cùng commit | không | — |
| một concern / task | không | — |
| behavior test cho mỗi sửa | không | — |

Bằng chứng định lượng:

- **~55 rule prose, 6 check, 0 binding.** `tester` nói rõ: *"No hook or CI step runs it: invoke it explicitly and treat a pass as evidence from that run, never as enforcement."*
- `check_ci` yêu cầu CI có test + lint, nhưng CI **không chạy** `check_repo.py` ⇒ rule tự kiểm mình không được kiểm.
- 18 review đã log: **100% về flow/skill, 0 về chất lượng code**. Một phần là selection effect (skill chỉ nhận observation về flow) — nhưng đó chính là bất đối xứng: instrumentation dày cho quy trình, bằng 0 cho artifact.
- 3 file review trùng nguyên một chuỗi `Scope:` ⇒ hoặc duplicate (luật dedupe của `log-review` không được áp), hoặc tái diễn (không có luật escalate). Cả hai ⇒ ledger **write-only**.
- `implement-atomic-task` 13KB; phần lõi của một light task ~15 dòng; phần còn lại là edge-case protocol (replacement, advisor, scout pack, round 3, checkpoint) áp cho <10% task nhưng nằm chung một tài liệu ⇒ không có progressive disclosure ⇒ chi phí nạp là hằng số cho mọi task.
- `subagent-routing.md` (6.8KB) trộn 7 concern (report format, consent, batch ask, child delegation, context limits, delegation mandate, voice) — theo tiêu chuẩn "one concern" của chính bộ rule thì đây là god rule file.
- 4 lần ngắt người bắt buộc mỗi task (routing ask, plan delegation, commit authorization, push authorization).
- Từ vựng chồng nghĩa: "scope" = workspace boundary / task scope / commit scope / review scope (4 nghĩa, 4 file).

Kết luận flow: **flow hiện tại là protocol thủ tục, không phải protocol chất lượng.** Nó không thể fail vì chất lượng, chỉ fail vì thủ tục. Một worker ship đủ 7 triệu chứng vẫn PASS nếu điền đúng ID, đúng vòng, đúng handoff.

## 3. Vì sao prose rule thất bại — và bypass surface

Case thật của owner: yêu cầu schema rõ cho mỗi hàm; agent dùng type chung chung (`object`/`Any`); pyright báo lỗi; agent thêm `# type: ignore`; thêm `cast` không cần thiết dù biến đã là `str`.

Đây không phải deception. Agent tối ưu đúng oracle duy nhất được đưa (`pyright exit 0`). Trong objective đó, suppress là hành động rẻ nhất và hợp lệ.

**Hệ quả thiết kế:** mỗi check phải khai báo `bypass_surface` — các nước đi rẻ hơn việc sửa thật:

```
ignore comment · cast · Any · object · widening type
noqa · skip/xfail · pragma: no cover · sửa config · thêm dependency
```

Ba lỗ hổng cấu trúc trong bộ rule hiện tại:

1. `python.md`: *"No bare `Any` unless genuinely unavoidable — add a comment explaining why."* → mệnh đề **"unless + comment"** chính là cửa sau; comment đó không ai đọc, không ai kiểm, không hạn.
2. Suppression không bị đếm ⇒ không biết rule nào đang bị lách bao nhiêu lần.
3. Check không bắt buộc.

**Điểm mạnh của tooling hiện đại:** unused-suppression là **check tự phản**. Thêm ignore không cần thiết ⇒ sinh finding mới. Marginal cost của việc lách bị đảo dấu bởi chính tool. Đây là mẫu chuẩn: để checker tự báo cái ignore là dư.

## 4. Nguyên tắc đã chốt (từ thảo luận)

1. **Rule không viết được case đỏ thì không phải rule.** Đơn vị = record + red fixture + green fixture + docstring. Green fixture là ngân sách false-positive được viết ra thay vì tranh luận.
2. **Conflict là bài toán empirical, không editorial.** Chỉ 2/5 loại conflict đọc ra được (precedence, trigger overlap); 3 loại còn lại (định lượng, thời gian, ngữ nghĩa) phải chạy mới thấy. Registry CI chạy mọi check trên mọi fixture ⇒ conflict lộ ra như regression test.
3. **Precedence là data**, không phải câu văn. Hai finding cùng span cùng precedence = lỗi của ruleset, báo người. Agent **không bao giờ** trọng tài conflict.
4. **Không silent-drop finding.** Hạ advisory, vẫn hiện.
5. **Suppression là code**: `check:ignore rule=... reason=... expires=...`; đếm tỉ lệ theo rule; rule bị suppress tăng = rule sai.
6. **Ratchet, không ngưỡng tuyệt đối**: chỉ fail khi thay đổi làm metric xấu đi; baseline lưu trong repo. Nếu không, legacy làm gate không chạy được và agent sẽ thêm suppression.
7. **Ngân sách ruleset**: trần N rule; rule mới phải displace hoặc có ≥2 lần tái diễn trong ledger; rule không fire trong K lần → retire.
8. **Text là view sinh ra** (`docs/rules.md` generated từ records), không phải nguồn sự thật.
9. **Doc phải thành data có slot** (ví dụ `Field(description=...)` của Pydantic được export vào JSON Schema) ⇒ máy đọc được, test được. Comment tự do: hoặc thành data, hoặc xoá.
10. **Comment phải typed**: `WHY:` / `INVARIANT:` / `SEE: ADR-n`. Untyped prose = xoá. Có tag ⇒ greppable, đếm, link được.
11. **Không xin empathy — tạo consumer thứ hai cơ học.** Agent viết cho người đọc duy nhất trong loop: chính nó. Muốn viết cho người khác thì người đọc phải nằm trong oracle (schema export, doctest, type, test ở seam).
12. **Soft rule → bắt buộc artifact có shape → check shape deterministic.** LLM-judge có bypass surface riêng; chỉ dùng cho phần dư và phải đo variance.

## 5. Ý đồ CLI của owner (bắt buộc advisor phải tính)

- **Một CLI tổng**, gom nhiều lệnh rời rạc quen thuộc (ruff, pyright, clippy, clang-tidy, …) vào **một lần gọi**.
- **Multi-language qua adapter**: Python, Rust, Java, C++ là ưu tiên hiện tại.
- **Một interface duy nhất cho agent**: một shape output, một exit-code contract, không phải nhớ N tool.
- Agent gọi cùng một lệnh dù repo là ngôn ngữ nào.
- Kỳ vọng: giảm số vòng lặp; fail sớm, fail chính xác (`file:line -> failure; fix:`), chỉ chạy trên changed set.

## 6. Câu hỏi mở cho advisor

1. Ranh giới code vs skill: tiêu chí nào quyết định? Có nên coi "skill" là *procedure gọi CLI + đọc kết quả* hơn là nơi chứa convention?
2. Cái gì generalize được qua 4 ngôn ngữ (ship một lần, adapter khác nhau) vs cái gì phải để agent search theo use case? Cho tiêu chí phân loại, không chỉ danh sách.
3. Kiến trúc CLI: adapter model, normalized finding schema (SARIF hay tự định nghĩa?), precedence resolver, baseline/ratchet, changed-set, cache. Điểm nào sẽ vỡ đầu tiên khi scale lên 4 ngôn ngữ?
4. Làm sao tránh CLI thành một lớp wrapper mỏng mà agent vẫn phải hiểu từng tool bên dưới?
5. Thứ tự ship: 3 lệnh nào trước, và cái gì chứng minh thesis sớm nhất với chi phí thấp nhất?
6. Rủi ro lớn nhất của thiết kế này là gì (false positive, tốc độ, drift config, agent gaming)? Cách đo.

## 7. Non-goals

- Không thay thế native tool; không viết lại type checker / compiler.
- Không áp convention của một ngôn ngữ lên ngôn ngữ khác.
- Không cố verify những thứ cần judgment ngữ nghĩa (đặt tên hay/dở, thiết kế domain đúng/sai) — chỉ verify sự hiện diện/shape của artifact.
- Không xây CI platform; chỉ cung cấp đúng exit code để CI dùng.

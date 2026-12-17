# awesome-swe — research notes

Repo: rule/skill text + CLI verifier cho workflow coding-agent.
Đây là bộ tài liệu nghiên cứu ban đầu, **chưa phải spec triển khai**.

## Đọc theo thứ tự

| File | Nội dung | Trạng thái |
|---|---|---|
| `00-problem-model.md` | Vấn đề, 7 triệu chứng code, hiện trạng flow (đo được), nguyên tắc đã chốt, câu hỏi mở | nguồn |
| `10-generalizable-rules.md` | Catalog rule + tiêu chí generalize vs specific (bản đề xuất ban đầu) | bị `50` thay thế khi mâu thuẫn |
| `20-lang-adapters.md` | Toolchain Python / Rust / Java / C++, suppression + stale detection | nguồn |
| `30-cli-design.md` | Candidate CLI (bản của Main) | **superseded** bởi `50`/`70` |
| `40-code-vs-skill.md` | Tiêu chí code / protocol / skill | nguồn |
| `50-decisions.md` | **Decision record v1: rule set chốt, advisor nói gì / Main nhận gì, CLI contract, owner ruling** | **accepted** |
| `55-scope-and-registry.md` | Thiết kế chi tiết 2 cơ chế mới: scope manifest (SCP-001) và rule registry (vòng đời, doctor, counters) | **accepted** |
| `60-advisor-memo.md` | Advisor memo nguyên văn (ASW-R1/A1/C1) | record |
| `70-architecture.md` | **Rust + monorepo + plugin protocol; crate layout; plugin ≠ test script** | **accepted** |
| `75-plugin-case.md` | Worked example: khi nào plugin xuất hiện, core vs plugin, tích hợp 7 bước | **accepted** |
| `86-cli-connector-skills-decision.md` | Phân chia sở hữu aw-swe (CLI + connector skills) / CAS (workflow + drawio); thay một phần `85` | **accepted** |
| `90-advisor-brief.md` | Brief đã gửi advisor | record |

Raw evidence:

- `artifacts/research/python-rust-research.md` — ruff/pyright/mypy/clippy/cargo/unsafe, SARIF, prior art, link primary source.
- `artifacts/research/java-cpp-static-analysis-research.md` — Error Prone/SpotBugs/PMD/ArchUnit, clang-tidy/cppcheck/IWYU, suppression matrix, link primary source.

## Điều đã chốt, một dòng

Thiếu không phải rule mà là **binding** (rule ↔ check ↔ gate) + **vòng promote**; mọi thứ có predicate trên artifact phải thành code; soft rule chỉ tồn tại khi có consumer + shape check, hoặc bị xoá.

## Việc tiếp theo

Chưa lập kế hoạch triển khai (`50` §9). Kiến trúc: `70`; ca plugin cụ thể: `75`.

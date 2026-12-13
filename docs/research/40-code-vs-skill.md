# 40 — Code vs protocol vs skill

## 1. Tiêu chí quyết định

**Chốt ở `50` §1** (4 bước: code → protocol → skill → drop). Bản 3-test ban đầu đã bỏ vì hỏi
"có portable không" thay vì "có cưỡng chế được không".

Luật bổ sung: **không tồn tại rule chỉ có prose mà có thể là check.** Nếu phát hiện, đó là bug của repo.

## 2. Ví dụ áp dụng

| Quy ước | Loại | Vì sao |
|---|---|---|
| import cycle / layer direction | CODE | graph predicate |
| file/function budget, complexity | CODE | số đo |
| test stage ↔ CI job, import boundary | CODE | path/job predicate |
| regression proof (base/head + command + expected red) | PROTOCOL | máy check shape; reviewer phán ý định |
| suppression naming + reason + stale | CODE | parse comment + tool |
| config không được làm yếu | PROTOCOL | diff normalized config; approval do người |
| scope manifest, commit budget | CODE | tập path / số dòng |
| release-note disposition | PROTOCOL | chỉ khi có release consumer |
| commented-out code (mức note) | CODE | parse comment + tham chiếu identifier cùng file |
| schema field description | CODE | `model_json_schema()` / `missing_docs` |
| "chọn pattern cho UC này" (repository vs service, table vs dispatch) | PROTOCOL | decision record 4 field + path cụ thể |
| "test này nên ở stage nào" | PROTOCOL + bảng | bảng trong skill, record ngắn trong task |
| "layer map của repo" | PROTOCOL (config) | dữ liệu, không phải văn |
| thứ tự refactor, cách tách module | SKILL | judgment |
| đặt tên, domain vocabulary | SKILL | judgment |
| "viết comment cho dễ hiểu" | **XOÁ** | không kiểm được; thay bằng DOC-005 + skill guidance |

## 2.1 Ví dụ chuẩn: cùng một ý người, hai số phận

Ý định của con người: *"đừng lan ra ngoài việc đang làm."* Nó tách làm hai:

- **SCP-001** — `diff paths ⊆ approved paths`. Có observable (tập path) ⇒ **CODE**.
- **SCP-003** — "thay đổi này chỉ có một concern". Không observable ⇒ **DROP**.

Bài học: rule không trở nên hard vì được viết chặt hơn, mà vì **claim được phát biểu lại
trên một observable**. Khi không tìm được observable, đừng hạ chuẩn xuống "record tồn tại";
hãy xoá rule và giữ phần observable của nó.

Hệ quả đặt tên: tên rule phải khớp **đúng** thứ verifier đo. Nếu tên nói "có nghĩa" mà
verifier đo "được gọi", rule đã sai trước khi viết code.



## 3. Hình dạng skill sau khi cắt

Mỗi skill phải có:

```yaml
---
name: <slug>
description: <trigger cụ thể: khi nào dùng>
---
```

và thân ≤ 60 dòng, gồm:
1. Khi nào (trigger, không phải mô tả chung).
2. Bảng quyết định (nếu có) — dạng `tình huống | hành động | kiểm chứng`.
3. Lệnh verify cuối: `aw-swe check --changed "$base"` — dòng non-blank cuối trong fenced block cuối, kèm preamble bảo người đọc đặt `base` thành commit/ref đích và chạy từ target repo (không mặc định `main`, `HEAD^` hay merge-base ngầm).
4. Trỏ tới cách dùng verifier bằng `For verifier usage, run aw-swe --help` thay vì chép lại rule; không trỏ tới lệnh `explain` không tồn tại, không tạo binding/catalog entry cho ID skill chỉ để có link.

Cấm: chép rule vào skill (drift), mô tả quy trình dài, edge-case protocol nằm chung base procedure.

## 4. Ngân sách

- Tổng số rule: có trần. Rule mới phải displace hoặc chứng minh ≥2 lần tái diễn trong `reviews/`+`lessons`.
- Tổng số skill: có trần; skill không được trigger trong 3 tháng ⇒ merge hoặc xoá.
- Rule `proposed` (chưa có fixture) không được vào `docs/rules.md`.

## 5. Điều không làm

- Không viết eval LLM-judge cho thứ đã là predicate.
- Không dùng skill để mô tả thứ `aw-swe --help` đã nêu cho verifier.
- Không biến "judgment" thành gate giả: nếu cần người đọc, ghi rõ `judgment: human` trong record.

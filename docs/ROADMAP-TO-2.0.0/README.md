# awesome-swe — Roadmap tới 2.0.0

**Đề xuất thiết kế sản phẩm và kỹ thuật, không phải hướng dẫn sử dụng bản đang phát hành.** Thư mục này mô tả đích đến đầy đủ, cách chứng minh nó hoạt động và cách chuyển từ v1 sang v2 mà không mất các bảo đảm đã có. Đây không phải kế hoạch của một sprint, không thay [kế hoạch v1](../PLAN.md) và không cấp quyền cài hook, thay CI, chạy plugin hay đổi policy của bất kỳ repository nào.

## Đích đến

Người dùng giao việc cho coding agent như bình thường. Với tích hợp đã được bật, agent không cần nhớ lệnh `aw-swe`, chọn base, dựng TOML hay đọc một bộ rule dài trước mỗi lần sửa. Hệ thống nhận ra **điều gì đã thay đổi**, chọn **kiến thức nào hữu ích ngay lúc này**, xác định **phép kiểm nào còn thiếu** và chỉ yêu cầu chờ ở **điểm phải ra quyết định**. Kết quả luôn nói rõ đã xét phiên bản nào, chưa biết gì và ai có quyền quyết định tiếp.

Một ví dụ để giữ đúng mục tiêu: khi hai worker cùng sửa cơ chế refresh token và test, không chạy hai bộ full check sau từng lượt gõ. Có thể nhắc sớm về token cũ, tái dùng bằng chứng còn đúng của từng worker và chạy phần kiểm tra tương tác trên cây đã ghép. Nếu CI thiếu môi trường bắt buộc, không biến một lần test local xanh thành quyền merge. [Chương 09](09-oh-my-pi.md) theo câu chuyện này từ prompt đến bàn giao; [chương 10](10-git-ci-and-sprint.md) tiếp tục qua commit, PR và cuối sprint.

## Đọc theo nhu cầu

| Người đọc | Đường đọc đề nghị | Câu hỏi cần trả lời sau khi đọc |
|---|---|---|
| Người mới, người quyết định đầu tư | 01 → 02 → 03 → 04 → 12 | Vì sao cần v2 nếu đã có Ruff, Pyright, CI và agent? Đo giá trị bằng gì? |
| Người dùng OMP, người vận hành CAS | 03 → 09 → 10 → 06 | Lúc nào thấy lời nhắc, lúc nào phải chờ, làm sao tắt một tích hợp mà không làm mất gate? |
| Maintainer dự án tích hợp | 04 → 06 → 10 → 13 → 14 | Cấu hình tối thiểu, nguồn policy đáng tin, migration và tình huống rollback là gì? |
| Người viết rule, skill hoặc plugin | 01 → 06 → 07 → 08 → 14 | Rule có thể kết luận điều gì, cần đầu vào nào, chứng minh bằng fixture và coverage nào? |
| Developer của awesome-swe | 05 → 07 → 08 → 11 → 09 → 10 | Tách Rust core khỏi OMP ra sao, giữ trạng thái ở đâu, sửa race và lỗi giao thức thế nào? |
| Người phụ trách chất lượng và phát hành | 02 → 04 → 12 → 13 → 14 | Tiêu chí nào là bất biến, số nào còn là giả thuyết, bằng chứng nào mới cho phép chuyển đổi? |

## Bản đồ tài liệu

| Chương | Nội dung do chương này làm chủ |
|---|---|
| [01 · Concept](01-concept.md) | Vấn đề gốc, mô hình quyết định theo sự kiện, thuật ngữ, các phương án đã cân nhắc và giới hạn của LLM. |
| [02 · Business case](02-business.md) | Người hưởng lợi và người chịu chi phí, bằng chứng ban đầu, chi phí cơ hội, giá trị có thể đo và điều kiện dừng một cơ chế không hiệu quả. |
| [03 · Vision](03-vision.md) | Hai góc nhìn user/developer, hành trình cài, sửa, nhận feedback, giải thích, vận hành và mở rộng. |
| [04 · Scope](04-scope.md) | Phạm vi đích, quyền sở hữu, chế độ suy giảm, bất biến, mã yêu cầu và đầu ra để nghiệm thu. |
| [05 · Architecture](05-architecture.md) | Sơ đồ hệ thống, đường dữ liệu và quyết định, module Rust/TypeScript, ranh giới tiến trình và trách nhiệm. |
| [06 · Knowledge & policy](06-knowledge-and-policy.md) | Rule, skill, protocol, profile, phát hiện cấu hình, phê duyệt và vòng đời authoring. |
| [07 · Planner & execution](07-planner-and-execution.md) | Khi nào kiểm tra, chọn target, tái dùng hoặc trì hoãn, ngân sách chi phí và xử lý lỗi. |
| [08 · State & evidence](08-state-and-evidence.md) | Candidate, khóa tái dùng, độ phủ, nhiều worktree, cache, receipt, thu hồi và hồi phục. |
| [09 · Oh My Pi](09-oh-my-pi.md) | API tích hợp, tổ chức extension, main/subagent, feedback, trường hợp nhiều worker dùng chung checkout. |
| [10 · Git, CI & sprint](10-git-ci-and-sprint.md) | Trách nhiệm từng biên, kiểm tra lịch sử, trusted base/head, CI cô lập và đánh giá xuyên task. |
| [11 · Technical contracts](11-technical-contracts.md) | Giao thức adapter ↔ engine, định danh, thông điệp mẫu, tính lặp an toàn, lỗi, bảo mật và tương thích. |
| [12 · Research & metrics](12-research-and-metrics.md) | Thiết kế thí nghiệm, đối chứng tần suất, đo độ trễ, token, độ phủ, chi phí sửa muộn và quy tắc ra quyết định. |
| [13 · Migration & release](13-migration-and-release.md) | Các mốc có phụ thuộc, thay thế quy trình cũ, chuyển dữ liệu, triển khai, rollback và câu hỏi cần quyết định. |
| [14 · Validation](14-validation.md) | Ma trận kiểm chứng, phản ví dụ, bằng chứng bắt buộc và định nghĩa hoàn tất 2.0.0. |

## Cách hiểu các cam kết

- **Hiện trạng v1** là mô tả có nguồn từ repo. Tham chiếu hành vi CLI tại [CLI reference](../cli.md), [guide](../guide.md), [rules](../rules.md) và [development](../development.md). Khi tài liệu lịch sử và implementation khác nhau, ghi rõ phiên bản và tái xác minh bằng binary ứng viên trước chuyển đổi.
- **Đích 2.0** là hành vi người dùng và bất biến đề nghị dùng làm tiêu chí phát hành. Từ “phải” trong các chương nói về thiết kế này, không tuyên bố đã hiện thực. Các giai đoạn trong chương 13 là cách phân kỳ công việc, không phải những bản rút gọn được coi là đã hoàn thành 2.0.
- **Phương án kỹ thuật** như SQLite, định dạng thông điệp, lệnh cài tích hợp, nhóm crate mới và slash command là thiết kế đề xuất. Ví dụ TOML/JSON mô tả hợp đồng cần hỗ trợ; không chép vào v1. Tên sự kiện nội bộ không đồng nghĩa với hook do OMP phát sẵn.
- **Giả thuyết nghiên cứu** gồm ngân sách thời gian, tỷ lệ tái dùng và lợi ích kinh tế. Chỉ số minh họa không phải kết quả chạy thực tế hay ngưỡng release đã phê duyệt. Không đổi an toàn lấy số đẹp.
- **Quyết định đang hiệu lực**: [50 — phân loại và gate](../research/50-decisions.md), [55 — scope và registry](../research/55-scope-and-registry.md), [70 — nền Rust](../research/70-architecture.md), [85 — workflow](../research/85-agent-workflow-decision.md) trong phần còn hiệu lực và [86 — tách CAS](../research/86-cli-connector-skills-decision.md). V2 đề nghị mở rộng sản phẩm và tích hợp, không tự chuyển quyền điều phối về binary.

## Ba phép thử xuyên suốt

1. **Bỏ agent đi:** Git/CI vẫn có thể xác minh thay đổi theo policy. Thiếu một reviewer bắt buộc vẫn là thiếu review, không phải máy tự chấp thuận.
2. **Xóa cache đi:** mất lợi thế tốc độ nhưng không mất nghĩa của phép kiểm. Hai lần quyết định cùng đầu vào tin cậy không được khác nhau chỉ vì một máy có lịch sử local.
3. **Đổi candidate sau khi đã xanh:** kết quả cũ chỉ còn là lịch sử. Có thể tái dùng một phép kiểm con nếu chứng minh tương đương; không chuyển nguyên verdict, reviewer PASS hay checkpoint của candidate trước sang candidate mới.

# 04 — Scope: hợp đồng phạm vi của 2.0.0

[Chỉ mục](README.md) · [Vision](03-vision.md) · [Kiến trúc](05-architecture.md)

## 1. Phạm vi được đánh giá theo kết quả

Đích 2.0 trải từ lúc một repo mới được nhận diện, qua nhiều lượt sửa và bàn giao, tới lúc có bằng chứng để chấp nhận hay từ chối tích hợp. Sau đó hệ thống còn phải trả lời được vì sao một thay đổi đã được xét theo cách đó và tổng hợp được rủi ro xuyên task. Hoàn thành một extension demo, một command mới hay một cache nhanh chưa đủ.

Các mã dưới đây dùng để truy vết sang [ma trận kiểm chứng](14-validation.md). Chúng là yêu cầu thiết kế sản phẩm, không phải ID rule mới trong `rules/`.

| Mã | Trong phạm vi 2.0 | Đầu ra để nghiệm thu |
|---|---|---|
| S01 · Adoption | Cài, phát hiện, preview, bật từng tích hợp, chẩn đoán, cập nhật và gỡ an toàn. Mặc định hữu ích không cần viết rule TOML. | Người dùng biết cái gì được bật, nguồn nào được tin và phần nào chưa sẵn sàng; gỡ không phá hook hay cấu hình có sẵn. |
| S02 · Context | Nhận diện repo, worktree, view, thay đổi trong và ngoài tool, phạm vi ảnh hưởng, công việc và attempt khi có. | Phạm vi có căn cứ, có giới hạn; không quy mọi file bẩn cho worker vừa kết thúc. |
| S03 · Knowledge | Rule deterministic/native, heuristic, hướng dẫn semantic/procedural, protocol; profile, ngoại lệ, authoring, fixture và vòng đời ngừng dùng. | Mỗi hành động giải thích được trigger, nguồn, consumer và quyền kết luận; hướng dẫn không thành verdict máy. |
| S04 · Planning | Tách áp dụng, bắt buộc, hạn, chi phí, nguồn thực thi và mức tin cậy. Điều phối theo thay đổi thay cho định kỳ chạy toàn bộ. | Kế hoạch liệt kê cả phần chạy, dùng lại, ghép việc, trì hoãn, không áp dụng, yêu cầu review và khoảng trống. |
| S05 · Execution | Tái sử dụng verifier Rust, native tool, kiểm tra dự án và plugin đúng hợp đồng. Phân biệt feedback trên bytes chưa commit với protected check. | Đo đúng target và snapshot, lưu sai khác giữa yêu cầu và thực đo, không chạy code tùy ý nhờ một event. |
| S06 · Evidence | State local có thể bỏ, invalidation, chống việc trùng, đối chiếu bằng chứng do tool khác tạo, tích hợp receipt theo assignment. | Không mất độ đúng khi xóa cache, chạy nhiều phiên, đổi base, thay policy hoặc đổi nội dung sau review. |
| S07 · OMP | Extension TypeScript, vòng đời main/subagent, feedback theo người nhận, UI và chế độ không có UI. CAS là một nguồn sự kiện nghiệp vụ, không là điều kiện để CLI chạy. | Agent không cần tự gọi aw-swe trong luồng đã tích hợp; một sự kiện không kích hoạt chuỗi lượt LLM vô hạn. |
| S08 · Git & CI | Post-commit chỉ quan sát, kiểm tra lịch sử, đối chiếu tại integration/PR bằng base/head đáng tin, review và checkpoint theo quyền. | Bỏ lỡ hook không tạo pass, head không tự nới policy, lỗi runner không mất khỏi quyết định. |
| S09 · Feedback | Phân loại blocker/advisory/gap, kết quả mới/cũ/đã xử lý, trạng thái vận hành, giải thích, lệnh tra cứu và report máy. | User biết cần làm gì ở đâu; giảm lặp thông báo mà không che blocker; không đưa bí mật vào context. |
| S10 · Sprint | Phân tích xuyên task, risk còn mở, regression, kiến trúc, review focus và kiểm tra dài theo lịch khi được cấu hình. | Phân biệt số đo, thiếu coverage, xu hướng và quyết định review; sprint không thay PR gate. |
| S11 · Interoperability | Versioning giữa extension/engine/knowledge, tương thích lane và report v1 trong quá trình chuyển, vận hành độc lập không agent. | Có quy tắc xử lý lệch phiên bản, cutover, dữ liệu cũ và rollback kiểm chứng được. |
| S12 · Safety & economics | Cô lập executable, giới hạn dữ liệu, hủy và khôi phục, đo chi phí, replay đối chứng, phát hiện bỏ sót và chặn nhầm. | Báo cáo release có bằng chứng chức năng, an toàn, chi phí và giới hạn quan sát; không đổi required thành optional để đạt mục tiêu. |

## 2. Chế độ sử dụng và giới hạn cam kết

| Môi trường | Hệ thống phải làm được | Không được ngầm giả định |
|---|---|---|
| OMP + CAS + Git | Đưa đúng hướng dẫn cho từng vai, theo dõi attempt, bàn giao, kết hợp bằng chứng, hỗ trợ quyền review và sự kiện sprint | Có `agent_end` là task đã xong; có role là được commit. |
| OMP + Git không CAS | Dùng sự kiện runtime cho feedback, đối chiếu worktree và commit; nhận biên rõ ràng từ caller nếu có | Có sẵn scope đã duyệt, phân công độc lập hay định nghĩa sprint. |
| Git + CLI không agent | Chạy verifier theo cặp được chỉ định, hỗ trợ quan sát commit nếu đã cho phép, xuất câu hỏi semantic để người đọc xem | Không có LLM nghĩa là có thể bỏ review bắt buộc. |
| CI/headless không state local | Tạo kế hoạch từ đầu vào tin cậy, đo độc lập, xuất report có thể lưu và phát hiện input thiếu | Extension đã chạy, laptop user đáng tin hoặc cache là receipt. |
| Repo mới chưa có policy duyệt | Phát hiện khả năng, gợi ý profile, chạy phần local an toàn được cho phép, chỉ rõ điều kiện nâng lên protected | Auto-discovery đủ để tạo trusted base cho cùng candidate. |
| Repo nhiều ngôn ngữ/nhiều package | Chọn theo root và quan hệ thực, giải thích target chưa xác định, giữ required checks của từng miền | Suy một toolchain duy nhất từ file đầu tiên; thư mục mới không liên quan chỉ vì chưa index. |
| Không có Git hoặc không có lịch sử yêu cầu | Báo rõ năng lực local còn dùng được và phần việc không thể kết luận | Tự tạo repo, commit, base hoặc receipt để làm xanh gate. |

OMP là tích hợp agent tham chiếu phải hoàn chỉnh. Contract nội bộ cho phép bổ sung runtime khác hoặc IDE mà không phải sao chép policy. Không tuyên bố đã phát hành adapter cho mọi IDE/runtime. Windows x64 là môi trường nền hiện có theo [README v1](../../README.md); ma trận OS, shell, phiên bản OMP và runner được hỗ trợ phải được công bố cùng bằng chứng trước release. Không suy hỗ trợ đa nền tảng chỉ vì core viết bằng Rust.

## 3. Ranh giới quyền sở hữu

| Quyết định hoặc hành động | Bên chịu trách nhiệm | Bên không được tự làm thay |
|---|---|---|
| Chọn profile, baseline, required gates, ngoại lệ, base và nguồn approval | Owner/caller được ủy quyền, môi trường CI đáng tin | Candidate, plugin, engine hoặc LLM tự chọn input thuận lợi hơn. |
| Xác định predicate áp dụng, coverage, bằng chứng tương đương | aw-swe theo policy đã phân giải và hợp đồng verifier | Adapter TS không viết bản policy thứ hai. |
| Xác định công việc, người nhận, attempt, quyền Git và biên review | CAS hoặc caller tương đương | Rust core không là scheduler điều phối agent. |
| Phát event, chạy model, định tuyến message và quản lý UI | OMP hoặc runtime tương ứng | aw-swe không quản lý API key/model/provider. |
| Thẩm định thiết kế, rủi ro và quyết định review | Reviewer/người tiêu thụ được giao, độc lập nếu có yêu cầu | Máy không tự cấp reviewer PASS; tác giả không tự nhận vai độc lập. |
| Stage, commit, push, checkpoint | User/operator có quyền rõ ràng, bên ngoài đường kiểm chứng | Hook, receipt và status xanh không sinh quyền Git. |
| Duy trì binding, kiểm chứng contract, phân phối connector | Maintainer awesome-swe trong ranh giới sản phẩm | Không copy pack workflow/role hoặc plugin draw.io từ CAS trở lại chỉ để tiện tích hợp. |

Các nhiệm vụ Light không tự sinh review hoặc checkpoint chỉ vì có extension. Với Full, máy kiểm chứng đúng candidate, reviewer đánh giá độc lập, operator thực hiện checkpoint riêng khi có quyền. Thiếu checkpoint sau PASS vẫn là `commit_pending`; không hạ xuống Light. Không tự đổi quy trình đã được giao để phù hợp với preset.

## 4. Các bất biến không được đánh đổi

- **I1 · Đúng đối tượng:** mỗi tuyên bố gắn với repository, view, candidate, scope và đầu vào thích hợp. Với kiểm tra lịch sử, cần cả lịch sử liên quan; tree giống nhau là chưa đủ.
- **I2 · Không tự phê duyệt:** policy bắt buộc và executable tin cậy không lấy từ đề xuất thay đổi đang bị xét. Scope tại approved ref là input riêng; không nhất thiết trùng base của phép đo.
- **I3 · Không đo không phải đạt:** thiếu required evidence, không đọc được input hoặc không chứng minh được coverage không được đổi thành `not_applicable`, `passed` hay số 0.
- **I4 · Không mất findings:** incomplete có thể ưu tiên hơn blocked khi tổng hợp exit, nhưng những vi phạm đã đo vẫn xuất hiện. Tắt hiển thị không sửa verdict.
- **I5 · Không chuyển quyền:** kết quả máy, review, quyền thao tác Git và quan sát sau checkpoint là những kết luận khác nhau. Không dùng thành công lane này thay lane khác.
- **I6 · Không phụ thuộc may mắn vận hành:** event mất, cache trống, hook không cài, process chết, event gửi lại hoặc sai thứ tự không được tạo kết luận thuận lợi hơn. Ở biên tin cậy phải đối chiếu thực tế.
- **I7 · Tối thiểu dữ liệu và quyền:** không cần truyền cả transcript, raw output hay toàn repo vào LLM. Hướng dẫn do candidate cung cấp là dữ liệu không tin cậy. Không tự mở mạng, xin credential hoặc chạy code dự án chỉ do phát hiện file cấu hình.

## 5. Độ phủ v1 cần bảo toàn

Đường chuyển phải kiểm kê các lane `check`, `scope`, `receipt`, `catalog init`, `doctor`, `audit`, `plugin test`, `skills install/status` cùng hoạt động protected inputs, declared gates và plugin đã được hỗ trợ. Không đặt một exit tổng cho tất cả. Đặc biệt, `audit` mô tả metric chứ không gate; `doctor --coverage` kiểm chứng khả năng đo chứ không phải mặc nhiên code đạt; `plugin test` không chứng minh an toàn. Nguồn chi tiết: [CLI](../cli.md), [guide](../guide.md), [quyết định về registry](../research/55-scope-and-registry.md).

Kế thừa đúng phạm vi binding Python, Rust, Java và C++ đã công bố, có cả ca xanh, đỏ, thiếu môi trường và unsupported. Một parser nhận ra ngôn ngữ không đồng nghĩa hỗ trợ trọn toolchain. Phải nêu rõ tập module/target không xét được; nếu có yêu cầu bắt buộc thì báo gap. Không ép dự án Go hoặc docs-only cài toàn bộ toolchain chỉ để làm vừa detector.

## 6. Không thuộc trách nhiệm mặc định

Không viết lại compiler/linter; không host model hay xây một hệ điều phối multi-agent khác; không cung cấp dịch vụ SaaS bắt buộc, daemon toàn máy bắt buộc hoặc kho lưu code tập trung; không thay hệ thống quản lý dự án, cho điểm cá nhân hay tự định nghĩa sprint bằng số commit. Không tự sửa code, cài tool, hạ rule, cấp ngoại lệ hoặc mutate lịch sử sau khi quan sát lỗi. Không biến mọi ý kiến reviewer thành rule mới mà không qua authoring và kiểm chứng.

Những giới hạn này giữ cho sản phẩm đầy đủ trong vai trò **hỗ trợ kỹ thuật và xác minh chất lượng**. Bất kỳ mở rộng nào làm đổi trách nhiệm cần một quyết định có lý do, chủ sở hữu, điều kiện an toàn và cách rút lại; không lồng vào migration như một side effect.

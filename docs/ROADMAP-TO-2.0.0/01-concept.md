# 01 — Concept: từ gọi một lệnh sang kiểm soát chất lượng theo thay đổi

[Chỉ mục](README.md) · Tiếp theo: [Business case](02-business.md)

## 1. Vấn đề cần giải

Một coding agent có thể biết cách gọi Ruff và Pyright, nhưng vẫn phải tự trả lời: thay đổi vừa rồi ảnh hưởng đến đâu, áp dụng policy nào, kết quả trước còn đúng không, cần review gì, ai được quyết định xong việc? Nếu thêm aw-swe mà agent vẫn phải nhớ từng câu hỏi ấy, ta đã thêm một giao diện vận hành chứ chưa loại bỏ gánh nặng điều phối kiểm tra. [Nghiên cứu vấn đề ban đầu](../research/00-problem-model.md) đã đặt chính câu hỏi này.

V1 không chỉ là wrapper về mặt năng lực. Ví dụ một `# noqa` quá rộng có thể khiến Ruff không báo unused import nhưng `SUP-001` vẫn phát hiện suppression. Protected check lấy binding ở base, không cho head tự miễn kiểm tra. Receipt liên kết bằng chứng với đúng candidate. Đây là những giá trị phải giữ. Điểm yếu nằm ở **đường sử dụng**: caller phải chủ động gọi đúng lane, chuẩn bị đúng đầu vào và hiểu sự khác nhau giữa không áp dụng, chưa đo và có lỗi thật.

Gắn nguyên lệnh `check` vào mọi hook không giải quyết được vấn đề. `check --changed` của v1 so sánh hai commit, không đo bytes đang gõ trong worktree. Mười lần `turn_end` trước commit có thể xét cùng lịch sử cũ mười lần. Một task sửa README không có Python còn có thể nhận `2` ở plain check không kèm scope. Trong khi đó, thay đổi chính sách rất nhỏ lại có thể ảnh hưởng toàn bộ kết luận. Số dòng, số lượt hay số commit đều không đại diện đủ cho rủi ro.

## 2. Đơn vị trung tâm: một nghĩa vụ kiểm chứng

Một **nghĩa vụ** trả lời cùng lúc năm câu hỏi: cần chứng minh mệnh đề nào, trên đối tượng nào, bằng nguồn quyền nào, trước thời điểm nào và bằng loại bằng chứng nào? Tách nó khỏi lần chạy tool là chìa khóa để không lặp việc.

Ví dụ: trước khi tích hợp thay đổi public API, cần biết các consumer thuộc phạm vi đã duyệt còn vượt qua kiểm tra kiểu hay không. Một lượt Pyright trên file định nghĩa chưa chắc đủ. Một lượt trước đó trên toàn bộ tập consumer với dependency, cấu hình, môi trường và snapshot tương đương có thể đủ cho phần kiểm kiểu. Nó không chứng minh API vẫn có cùng ngữ nghĩa; phần đó cần test hành vi hoặc reviewer có ngữ cảnh.

| Khái niệm | Nghĩa trong roadmap | Nhầm lẫn cần tránh |
|---|---|---|
| Event | Quan sát có nguồn và định danh: sửa file, nhận kết quả, bàn giao, yêu cầu tích hợp | Event không phải lệnh chạy full check, cũng không tự sinh quyền. |
| Work / attempt | Công việc và lần thực hiện hiện hành theo caller | Cùng tên worker không có nghĩa là cùng lần giao việc. |
| Candidate | Một phiên bản cụ thể của thay đổi, gắn với view và bối cảnh so sánh | `HEAD`, index và worktree có thể là ba ứng viên khác nhau. |
| Knowledge unit | Đơn vị kiến thức có điều kiện áp dụng, người nhận, cách sử dụng | Không phải mọi unit đều thực thi được hay được phép chặn. |
| Predicate | Mệnh đề máy có thể đánh giá trên dữ liệu quan sát được | “Có gọi hàm” không đồng nghĩa “test có ý nghĩa”. |
| Boundary | Điểm cần quyết định: bàn giao, chấp thuận review, tích hợp, đóng sprint | Kết thúc agent loop không tự động là một boundary nghiệp vụ. |
| Evidence | Bằng chứng có xuất xứ, phạm vi, đầu vào, kết quả và mức tin cậy | Một câu “tests passed” hoặc exit 0 không đủ mô tả phạm vi. |
| Finding | Quan sát cụ thể cần trình bày hoặc xử lý | Không hiện lại warning cũ không có nghĩa warning đã được sửa. |
| Disposition | Kết luận của đúng người hoặc hệ thống có thẩm quyền | Không suy reviewer PASS từ machine pass. |

Một nghĩa vụ có thể được thỏa bởi nhiều lượt kiểm chứng có phạm vi bổ sung **chỉ khi hợp đồng của verifier cho phép hợp thành**. Hai lượt test đơn vị riêng không chứng minh test tích hợp; hai diff khác base không ghép thành verdict cho toàn khoảng. Một lần chạy cũng có thể cung cấp bằng chứng cho nhiều rule có cùng đầu vào, nhưng mỗi rule vẫn cần ánh xạ coverage riêng.

## 3. Vòng đời của một thay đổi

```mermaid
flowchart TD
    A[Nhận tín hiệu] --> B[Đối chiếu thay đổi và policy]
    B --> C{Cần hành động gì?}
    C -->|Chưa đến hạn| D[Ghi phần cần xét lại]
    C -->|Cần suy luận| E[Gửi hướng dẫn hoặc câu hỏi review]
    C -->|Có phép kiểm| F{Đã có bằng chứng phù hợp?}
    F -->|Có| G[Đối chiếu phạm vi và độ tin cậy]
    F -->|Không| H[Chạy phần còn thiếu]
    G --> I[Xét nghĩa vụ tại biên]
    H --> I
    D -->|Biên tiếp theo| B
    E -->|Phản hồi của đúng bên| I
    I --> J[Báo điều mới hoặc quyết định còn thiếu]
```

Các nhánh có thể đồng thời áp dụng. Một thay đổi vừa sinh lời nhắc về tương thích, vừa làm cũ kết quả typecheck, vừa cần review độc lập ở biên sau. Không có nhánh nào được xóa nghĩa vụ của nhánh khác.

### Quan sát không đồng nghĩa với thực thi

Adapter ghi tín hiệu rẻ và gom các thay đổi liên tiếp. Core xác định phạm vi ảnh hưởng trên snapshot đủ ổn định. Khi có bằng chứng tương đương thì dùng lại; nếu một phép kiểm cùng đầu vào đang chạy thì ghép người chờ; nếu chưa đến hạn thì giữ nghĩa vụ chờ, không báo xanh. Khi không thể suy ra phạm vi một cách an toàn, mở rộng phép đo hoặc nêu rõ khoảng trống.

### Phản hồi không đồng nghĩa với cưỡng chế

Một gợi ý hợp lý trong lúc làm việc có thể không đủ chắc để chặn. Ngược lại một lỗi môi trường đã thông báo đầu phiên không cần tiêu tốn thêm context ở mỗi lượt, nhưng nếu phép đo đó bắt buộc ở PR thì vẫn phải ngăn kết luận đạt. Độ ồn giao diện và tính nghiêm của policy là hai thuộc tính riêng.

### Kết thúc một hoạt động không đồng nghĩa với hoàn thành công việc

Agent có thể dừng để hỏi user, bị hủy, chuyển giao, nghỉ chờ hoặc hoàn thành một phần. Runtime biết agent đã dừng; workflow biết assignment còn hiệu lực không; engine biết đã có bằng chứng gì. Không bên nào tự thay thế hai bên còn lại. Khi không có workflow, chỉ suy ra những biên quan sát được như một commit hoặc một PR, không dựng task hay sprint tưởng tượng.

## 4. Sáu nguyên tắc thiết kế

1. **Không phụ thuộc việc agent nhớ gọi lệnh.** Sau khi người dùng cho phép tích hợp, đường phát triển thông thường không có bước “nhớ chạy aw-swe”. CLI vẫn phải dùng được để chẩn đoán, tái hiện và chạy headless.
2. **Khởi đầu không cần viết schema.** Phát hiện cấu trúc dự án và đề xuất mặc định hữu ích. Không biến auto-discovery thành cơ chế tự cấp quyền cho chương trình nằm trong checkout.
3. **Không lặp việc đã chứng minh.** Tối ưu theo đơn vị bằng chứng còn hiệu lực, không theo câu lệnh trông giống nhau. Chứng minh tương đương là trách nhiệm của verifier và planner, không phải phỏng đoán của LLM.
4. **Cấp ngữ cảnh khi cần.** Chọn đoạn hướng dẫn ngắn đúng nhiệm vụ và đúng người nhận; giữ phần giải thích dài có thể truy xuất. Không đổ cả catalog vào system prompt.
5. **Đo bằng code, suy luận bằng người hoặc agent.** Nếu phát biểu kiểm chứng được, dùng verifier. Nếu chỉ có dấu hiệu, nói đúng mức dấu hiệu. Nếu cần quyết định nghiệp vụ, chuyển cho consumer đã được giao.
6. **Quan sát liên tục, chỉ bắt chờ tại biên có lý do.** Phát hiện ở thời điểm sửa rẻ nhất; bắt buộc kết quả trước lúc rủi ro vượt giới hạn mà owner đã chấp thuận.

## 5. Có cần một LLM bên trong aw-swe?

Không. Rust core không quản lý provider, API key, prompt hội thoại, lựa chọn model, retry inference hay ngân sách thuê agent. Nó xuất câu hỏi có căn cứ: thay đổi nào, vì sao liên quan, cần xem bằng chứng nào, ai nên trả lời. OMP chuyển thông tin vào đúng context; CAS hoặc caller quyết định có cần reviewer độc lập không.

| Tình huống | Sự thật máy có thể nói | Việc còn lại |
|---|---|---|
| Thêm `BaseRepository` và tìm thấy một consumer trong graph đã trích xuất | Có một consumer quan sát được, kèm phạm vi và giới hạn graph | Agent xem abstraction có phục vụ contract có thật không; không mặc định đó là overengineering. |
| Test kiểm tra số lần gọi mock | Có assertion trên số lần gọi | Xem count có chính là contract retry không. Không biến `TST-003` thành cấm mock. |
| Thêm cạnh làm xuất hiện chu trình mới | Nếu đồ thị đầy đủ theo binding, chỉ ra đường đi và cạnh mới | Verifier có thể chặn theo policy; reviewer vẫn xét cách sửa. |
| Yêu cầu review độc lập, chỉ có tự đánh giá của tác giả | Chưa có disposition của reviewer được chỉ định | Chờ đúng reviewer; không yêu cầu chính tác giả tự ghi PASS. |

Không có LLM vẫn chạy được phần deterministic và xuất danh sách câu hỏi cho người đọc. Không có người nhận thì guidance tùy chọn được giữ để tra cứu; review bắt buộc còn thiếu không biến thành chấp thuận. Không cần một lượt suy luận mới chỉ để thông báo “không có vấn đề”.

## 6. Những phương án không chọn làm mặc định

| Phương án | Lợi thế | Vì sao không đủ |
|---|---|---|
| Thêm một skill nhắc agent chạy check | Ít thay đổi implementation | Agent vẫn chịu trách nhiệm chọn lệnh, thời điểm và chống chạy trùng. |
| Full check sau mọi turn | Phát hiện sớm trên lý thuyết | Nhiều turn chỉ đọc; cây đang sửa dở; kiểm tra theo commit có thể hoàn toàn không thấy thay đổi. |
| Full check sau mọi commit | Có snapshot Git ổn định | Commit không nhất thiết khép một hành vi, có thể quá sớm hoặc quá muộn; post-commit không từ chối được commit đã tạo. |
| Chỉ kiểm cuối sprint | Ít lần chạy | Phát hiện trễ khi nhiều task đã phụ thuộc lỗi; có dự án không hề có sprint. |
| Một LLM thứ hai đọc mọi diff | Có thể nhận xét ngữ nghĩa | Đọc trùng, tốn context, thêm rủi ro dữ liệu; không tạo được quyền phán xét bằng cách đổi model. |
| Daemon bắt buộc hoặc dịch vụ tập trung | Giữ nóng graph, thuận lợi khi nhiều client | Thêm vòng đời, IPC, phân quyền, crash recovery và chi phí cài. Chỉ xét sau khi đo phương án không daemon. |

Chọn mô hình lai: **extension mỏng, engine Rust dùng chung, trạng thái local có thể tái tạo, CI có nguồn tin cậy riêng**. Phần nào cần chứng minh hiệu quả chứ chưa nên cố định được nêu ở [nghiên cứu và số đo](12-research-and-metrics.md).

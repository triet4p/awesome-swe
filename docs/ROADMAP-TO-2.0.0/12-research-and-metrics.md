# 12 — Chương trình nghiên cứu và cách đo hiệu quả

[Chỉ mục](README.md) · [Business case](02-business.md) · [Migration](13-migration-and-release.md)

## 1. Các câu hỏi cần trả lời bằng dữ liệu

1. Phần chậm nằm ở đâu: agent nhớ và chọn lệnh, khởi động binary, thao tác Git, tạo snapshot, probe tool, thực thi, parse, retry hay đọc lại output?
2. Bao nhiêu lượt thật sự trùng? Nếu trùng về tên lệnh nhưng khác coverage, config, base hoặc trust thì không tính là công việc có thể bỏ.
3. Mỗi loại lỗi phát hiện ở turn, bàn giao, commit, integration hay cuối sprint thì phải sửa lại bao nhiêu phần đã làm? Khi nào phản hồi sớm thực sự giảm chi phí?
4. Exit `2` nào là thiếu bằng chứng chính đáng, cái nào là cấu hình khó sử dụng, chẩn đoán lặp hoặc chọn sai phép kiểm? Có làm giảm gián đoạn mà vẫn giữ nguyên nghĩa vụ không?
5. Guidance theo ngữ cảnh có làm agent đưa ra quyết định tốt hơn không? Tốn bao nhiêu token và lượt suy luận, kể cả phần review hoặc sửa lại do gợi ý sai?
6. Có cần process sống theo session hoặc daemon nhiều client? Chi phí có thật nằm ở việc khởi tạo lặp hay ở chính tool mà daemon không giải quyết được?

Chưa thể trả lời những câu hỏi này chỉ từ [pilot lịch sử](02-business.md). Không cam kết số phần trăm cải thiện trước khi có phép đo đại diện. Mọi thử nghiệm giữ gate đang dùng cho công việc thực.

## 2. R&D 1 — Đo baseline đúng đơn vị

### 2.1. Chọn workload

Dùng cả fixture có ground truth và task có thật được cho phép ghi nhận. Chia cohort theo ngôn ngữ, kích thước vùng phụ thuộc, single/multi-package, user dev hay CI, số agent, worktree chia sẻ hay tách, runner và độ nóng cache. Ghi số mẫu mỗi cohort, phiên bản release/debug, compiler, OS, toolchain, cấu hình, chính sách và điều kiện phần cứng/ổ đĩa. Không so sánh debug Windows trên fixture nhỏ với release trên Linux runner rồi quy khác biệt cho planner.

Tập ca cần có: phiên chỉ hỏi/đọc; sửa typo docs; nhiều lần sửa cùng file; rename và delete; thêm loại file đầu tiên; API có consumer không đổi; thay dependency hoặc tool config; thay workflow/lock; plugin không có target; graph không đầy đủ; hai worker chạm cùng file; đổi ref giữa run; commit lớn rồi revert; thiếu tool, timeout và lỗi cấu hình bắt buộc. Cần một ca thực sự có lỗi tương tác chỉ xuất hiện sau khi ghép.

### 2.2. Ghi nhận ở đâu?

| Điểm đo | Dữ liệu tối thiểu | Không thu mặc định |
|---|---|---|
| Adapter | Loại event, số event gom, thời gian handler, số lần wake, capability, quan hệ generation | Raw prompt, nội dung file, tên cá nhân và conversation transcript. |
| Context và planner | Loại thay đổi, số target, độ đầy đủ graph, lý do action, số fingerprint phải tính | Cả cây mã nguồn hoặc mọi tham số nhạy cảm. |
| Execution | Hàng đợi, probe, snapshot, native wall/CPU, byte đọc/ghi, số process, timeout/cancel | Toàn bộ stdout/stderr, dump env và secret. |
| Evidence | Candidate giả danh trong trace, coverage thực, reuse/reject reason, stale/duplicate, cache cold/warm | Dùng trace nghiên cứu làm receipt hay nguồn approval. |
| Agent và reviewer | Số lượt thêm, token tăng thêm nếu đo được, thời điểm thấy/sửa, disposition, phần phải làm lại | Chấm điểm năng suất cá nhân; gửi trace ra ngoài khi chưa được phép. |
| Integration và sprint | Required set, nhóm finding, lần phát hiện đầu, khoảng chưa đo, task/commit phụ thuộc, phút runner | Gộp các verdict khác nhau thành một số xanh duy nhất. |

Ghi thời lượng bằng đồng hồ đơn điệu trong cùng process. Với nhiều process, nối bằng correlation và quan hệ bắt đầu/kết thúc, không giả định wall clock máy khác nhau đồng bộ. Ghi riêng thời gian đã có thể tiếp tục công việc và thời gian thật sự phải chờ. Nếu không thể đo một dữ kiện như token cộng thêm từ provider, đánh dấu không quan sát được, đừng thay bằng 0.

### 2.3. Phân loại nguyên nhân exit 2

Tách theo lane trước, rồi theo stage: sai cách gọi/không có report; ref hoặc lịch sử thiếu; base trước catalog; lock/binding hỏng; scope stale; thiếu tool; tool không thỏa pin; collection không hỗ trợ; timeout; report không hợp lệ; lỗi snapshot/permission; `no changed Python` theo contract plain v1. Mỗi incident có fingerprint theo nguồn và nguyên nhân, có thời điểm bắt đầu, lần lặp, biên bị ảnh hưởng và lúc thực sự khôi phục.

Ví dụ một Pyright bị thiếu tạo 25 lượt lỗi trên 5 task. Cần báo cả **1 nguyên nhân môi trường**, **25 lượt gián đoạn tiềm năng** và **5 task bị ảnh hưởng**, không chọn một cách đếm để làm đẹp chỉ số. Khi không lặp 24 lần probe, nghĩa vụ của 5 task vẫn phải phản ánh đúng tình trạng chưa đo.

## 3. R&D 2 — Shadow mode và đối chứng tần suất

### 3.1. Thử nghiệm trong bóng

Bật thu sự kiện và lập kế hoạch khi đã có consent; không thay prompt, không đánh thức agent, không thay gate có hiệu lực và không chạy executable mới ngoài quyền. Ghi action v2 đề xuất và kết quả quy trình hiện tại. Sau đó replay trên snapshot được phép giữ hoặc fixture tái tạo trong môi trường tách biệt. **Trace chỉ có path và timestamp không đủ để replay nội dung**; ca thiếu snapshot cần ghi không so được.

Có thể kiểm logic chọn target bằng shadow. Không thể chứng minh lời nhắc giúp sửa nhanh hơn nếu chưa ai nhận lời nhắc. Đánh giá tác động giao diện và hành vi người dùng ở thử nghiệm riêng có kiểm soát, sau khi đường an toàn đã qua ca âm.

### 3.2. Các nhánh so sánh

Baseline là flow thực tế v1, bao gồm tool gọi trực tiếp, lệnh aw-swe, thời gian đọc hướng dẫn và retry. Đối chiếu thêm năm chiến lược trên cùng chuỗi thay đổi. Đây là mô phỏng/replay trong môi trường nghiên cứu, không phải bật năm pipeline thực trong phiên user.

| Nhánh | Lúc yêu cầu đánh giá | Điều cần quan sát |
|---|---|---|
| T · mỗi turn | Sau mỗi lượt đủ điều kiện | Phí cố định, số lần gặp code dở, độ trễ phát hiện tốt nhất có thể đạt với view hợp lệ. |
| C · mỗi commit | Khi có commit mới | Khoảng lỗi tồn tại trước commit, số lần chạy lặp ở commit chỉnh nhỏ, độ phủ lịch sử. |
| W · mỗi bàn giao | Khi có candidate worker/task xác định | Phản hồi có đúng người không, chi phí lúc fan-in, lỗi tương tác giữa các phần. |
| S · cuối sprint | Chạy phần được phép trì hoãn vào cuối chu kỳ | Số công việc phải xem lại, lỗi biết muộn, mức độ dồn tải và tình huống không có sprint. |
| A · thích ứng | Event ghi nhận → hành động theo input, chi phí, risk và deadline | Tổng chờ, độ phủ, overhead của chính planner và lỗi do quyết định sai. |

Giữ policy, đối tượng cần có kết luận, toolchain và baseline approval như nhau. Nếu so sánh check committed với worktree thì phải ghi rõ khác view, không lấy việc committed check không thấy bytes chưa commit làm “nhanh hơn”. Khi không thể trì hoãn một yêu cầu bắt buộc, mọi nhánh trong môi trường thật vẫn chạy nó đúng hạn; phần phản thực “chỉ cuối sprint” chỉ được đánh giá offline.

### 3.3. Kiểm soát nhiễu

- Xen kẽ thứ tự nhánh hoặc hoán đổi thứ tự theo block. Dùng checkout cô lập đã xác nhận đúng candidate; không reset checkout của người dùng. Tách warm/cold cho engine, cache tool và filesystem khi có thể.
- Tách phép so sánh **tần suất** khỏi **tối ưu thực thi**. Đo A khi tắt/bật từng cơ chế: coalescing, applicability, reuse, join, graph incremental, guidance. Không quy toàn bộ cải thiện cho daemon nếu thay cả lịch chạy.
- Với ca không deterministic, lặp có kiểm soát, ghi phân tán và nguyên nhân; không chọn lượt đẹp nhất. Giữ cả lượt fail, timeout, cancel. Báo số mẫu `n`, median và p95 khi đủ dữ liệu; mẫu nhỏ báo raw timings cùng điều kiện thay vì suy rộng tail latency.
- Đối chứng lạnh dùng cùng verifier/policy nhưng không chọn lọc theo cache. Ground truth về ngữ nghĩa cần fixture, consumer và reviewer độc lập phù hợp; quy trình v1 cũng có thể bỏ sót. Mọi sai khác verdict phải có phân loại, chủ thể xử lý và ca tái hiện.

## 4. Sổ chỉ số và mẫu số

| Chỉ số | Cách tính / ghi nhận | Điều cần tránh |
|---|---|---|
| Chi phí quan sát | Thời gian handler đồng bộ mỗi event, theo loại event; số flush, số process được tạo | Gộp thời gian subprocess nền vào handler hoặc giấu nó hoàn toàn. |
| Time to useful feedback | Từ lần đầu thay đổi có lỗi quan sát được tới thông báo đúng, có thể hành động | Đếm hint mơ hồ hoặc finding của snapshot cũ. |
| Thời gian chờ trên đường phát triển | Hợp các khoảng thực tế không thể tiếp tục vì chờ kiểm tra; báo thêm thời gian từ giao việc tới chấp nhận | Cộng đôi những khoảng chờ song song. |
| Công lặp có thể tránh | Lượt thực thi mà trước đó đã có evidence hợp lệ hoặc có thể join, chia cho tổng run đủ thông tin đối chiếu | Đồng nhất tên command với tương đương đầu vào. |
| Tỷ lệ reuse và join | Đếm riêng số yêu cầu được đáp ứng bằng evidence trước, số ghép vào run đang chạy, số cuối cùng có kết quả hợp lệ | `join` chưa hoàn tất không tính như pass; không cộng `skip` vào cache hit. |
| Coverage bắt buộc | Số nghĩa vụ đến hạn và áp dụng đã đo đủ / tổng nghĩa vụ đến hạn và áp dụng. Báo riêng phần chưa phân loại được | Không lấy `runs[]` làm mẫu số hoặc chấm 100% khi không có nghĩa vụ. |
| Incomplete | Số assessment chưa đủ / số assessment cần kết luận, kèm lane, nguyên nhân và số incident duy nhất | Nhầm `not_applicable` đã chứng minh với chưa đo. |
| False positive / miss | Ca hợp lệ bị chặn sai / ca hợp lệ đã xét; ca lỗi có đủ đầu vào bị bỏ sót / ca lỗi có đủ đầu vào | Không đếm thiếu tool như true negative. Chỉ ra riêng trường hợp chưa có ground truth. |
| Lỗi do reuse sai | Số case reuse cho kết luận thuận lợi sai hoặc che mất finding so với reference hợp lệ | Không cho tỷ lệ trung bình tốt xóa một counterexample về trust. |
| Chi phí sửa muộn | Thời gian và số task/commit đã phụ thuộc vào lỗi trước khi phát hiện, lần đưa đi review lại | Không giả định mọi phát hiện cuối sprint đều do planner. |
| Chất lượng guidance | Tỷ lệ có hành động được reviewer xác nhận hữu ích; hint không liên quan; số lượt wake, token tăng thêm và phản hồi trùng | Im lặng của user không phải bằng chứng hint hữu ích. |
| Chi phí hạ tầng | CPU/I/O, bytes snapshot, phút CI, kích thước và thời gian dọn state, thời gian upgrade tool và sửa adapter | Đẩy công từ foreground sang background rồi tuyên bố đã loại bỏ chi phí. |

Mẫu số bằng 0 hoặc thiếu quan sát ⇒ `undefined` với lý do. Không cấu hình `audit` thành gate chỉ vì dashboard có số. Không dùng tần suất issue để hạ độ nghiêm của policy mà owner chưa duyệt.

## 5. R&D 3 — Kiểm chứng trải nghiệm và chọn cấu hình đích

### 5.1. Thử can thiệp có kiểm soát

Thử Balanced trên nhóm repo tự nguyện, so với flow hiện tại cho tác vụ tương đương. Tách nhóm có kinh nghiệm với aw-swe khỏi người mới chưa đọc schema. Quan sát khả năng hoàn thành cài đặt, hiểu lý do không kiểm tra, sửa một pin lỗi, nhận guidance, xử lý conflict hook, kiểm tra kết quả thật và gỡ tích hợp. Đánh giá bằng việc người dùng xử lý được tình huống, không bằng số lần họ bấm xem status.

Đối với guidance mềm, đối chứng ba cách: không inject (vẫn có tài liệu tra cứu), nạp nguyên bộ từ đầu, và chọn đoạn theo event/scope. Giữ cùng tiêu chí review. Ghi nhận khi hướng dẫn khiến người dùng sửa code xấu đi để thỏa proxy, khi nhận xét có ích nhưng gửi sai người, khi hint đến sau lúc đã sửa hoặc khi agent tự khởi động lại không cần thiết. Một rule mềm không có tác dụng có thể cần thu hẹp, viết lại hoặc bỏ.

### 5.2. Ngân sách nghiên cứu, không phải cớ bỏ input

Mốc khởi điểm ở [chương 07](07-planner-and-execution.md): handler Observe ấm dưới 50 ms, feedback nhẹ từ batch ổn định dưới 500 ms, Verify targeted khoảng 1–5 giây trên workload đã ghi, Assure có lịch riêng. Đối chiếu với **mục tiêu lịch sử** fast-tier warm p95 3 giây ở [quyết định 50](../research/50-decisions.md). Hai cách chia tầng khác nhau nên phải chỉ ra workload chung trước khi so. Chốt percentile, máy, ngưỡng, dung sai và minimum sample trước khi biến chỉ số nào thành gate. Không thay đổi tiêu chí sau khi thấy kết quả để làm pass.

### 5.3. Quy tắc chọn sau thử nghiệm

| Quan sát | Quyết định có thể đưa ra |
|---|---|
| Cùng verdict và coverage, ít chờ và feedback đúng thời điểm hơn | Dùng lịch thích ứng cho loại thay đổi đã chứng minh, ghi rõ phạm vi còn chưa biết. |
| Giảm số run nhưng tăng độ trễ sửa hoặc chi phí review | Đưa predicate liên quan gần điểm bàn giao hơn; không bật full check mọi lượt. |
| Chi phí tạo graph hoặc fingerprint cao hơn phép đo rẻ | Bỏ cache granularity đó, chạy trực tiếp phép đo rẻ sau khi gom batch. |
| Startup lặp giữa nhiều session chiếm phần đáng kể | So sánh binary batch với session child trước khi cân nhắc daemon; đo thêm lifetime, IPC, memory và chi phí gỡ. |
| Mất coverage, reuse sai, lộ dữ liệu hoặc candidate tự giảm nghĩa vụ | Dừng chuyển đổi của cơ chế liên quan, giữ đường xác minh tin cậy và tạo regression case. Không bù bằng tiết kiệm thời gian. |
| Dữ liệu chưa đủ | Công bố giới hạn, giữ giả thuyết mở. Không biến “chưa thấy lỗi” thành “đã chứng minh”. |

Đầu ra nghiên cứu phải có mô tả cohort, manifest phiên bản, thuật toán lấy mẫu, trace đã lọc, cặp kết quả có thể đối chiếu, sai khác chưa giải quyết, chi phí từng tầng, quyết định và lý do. Một biểu đồ p95 đơn lẻ không đủ để chọn kiến trúc hoặc phê duyệt chuyển gate.

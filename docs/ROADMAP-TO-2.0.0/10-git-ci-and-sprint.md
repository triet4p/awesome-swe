# 10 — Commit, tích hợp, CI và cuối sprint

[Chỉ mục](README.md) · [Oh My Pi](09-oh-my-pi.md) · [Hợp đồng kỹ thuật](11-technical-contracts.md)

## 1. Chọn thời điểm theo câu hỏi cần trả lời

Một trong các câu hỏi gốc là nên chạy sau mỗi commit hay chỉ khi đóng sprint. Đích thiết kế không đồng nhất hai thời điểm này. **Commit** cho một danh tính bất biến trong lịch sử. **Integration** cho một phiên bản mà những thay đổi riêng lẻ phải cùng hoạt động được. **Sprint** cho phạm vi đánh giá tác động tích lũy và bài học cho chu kỳ sau. Một dự án có thể tích hợp hằng ngày mà không có sprint; dự án khác có thể tạo hàng chục commit nháp trước một lần bàn giao.

| Câu hỏi | Điểm phát hiện có ích | Chậm nhất phải có kết luận |
|---|---|---|
| Dòng mới vừa che lint quá rộng? | Khi có worktree ổn định hoặc bàn giao | Gate code theo policy, không để đến buổi tổng kết. |
| Commit có vượt budget theo lịch sử? | Ngay sau commit có thể nhắc sớm | Khi xét đủ khoảng commit tại gate bắt buộc. |
| Hai phần service và test có khớp? | Khi có snapshot ghép | Trước chấp nhận tích hợp. |
| Thay đổi có tự sửa gate hoặc workflow đánh giá nó? | Ngay khi phát hiện path bảo vệ thay đổi | Trước khi dùng kết quả protected check để quyết định. |
| Nhiều task riêng lẻ có làm coupling tăng, lặp logic hoặc tích tụ ngoại lệ? | Khi có graph và dữ liệu đủ so sánh | Tại review kiến trúc/sprint nếu được giao; không tự nâng metric thành blocker. |
| Một phép phân tích rất đắt phát hiện drift gì trong nền? | Nightly hoặc lịch được chọn | Theo chính sách riêng; nếu là required trước merge thì phải có kết quả trước merge. |

## 2. Sau commit: tín hiệu, không phải cửa kiểm soát hồi tố

Theo [Git githooks](https://git-scm.com/docs/githooks#_post_commit), `post-commit` chạy sau khi commit đã tạo và không thể thay đổi kết quả của commit đó. Dù không chặn được commit, một hook đồng bộ chạy quá lâu vẫn làm người gọi đợi. Không nhét full check vào hook rồi gọi đó là “chạy nền”.

Đường đề xuất:

1. Cài theo consent, tôn trọng `core.hooksPath`, hook manager và hook có sẵn. Nếu không thể nối an toàn, báo rõ chưa bật tích hợp Git; không ghi đè script hay thay config toàn máy.
2. Thu định danh repo, worktree, commit OID đầy đủ, ref quan sát nếu có, nguồn tín hiệu. Giải quyết OID ngay theo context đang xét, không đợi batch sau rồi chỉ đọc `HEAD` lúc ấy. Nếu ref đã di chuyển và không bảo đảm quan sát đúng commit, đánh dấu cần đối chiếu lịch sử.
3. Ghi yêu cầu nhỏ hoặc chuyển cho client đang hoạt động. Nếu không có consumer sống, giữ dấu cần reconcile cho lần vào tiếp theo. Không giả định daemon. Không hứa thông báo tức thì khi không có tiến trình xử lý.
4. Đối chiếu cache theo tree, parent, view và policy. Có thể phát hiện sớm vi phạm per-commit; không chuyển nguyên PASS worktree sang commit. Hook không tự stage, amend, revert, push hoặc retry thao tác Git.
5. Tại integration, đọc lại tập commit thật cần xét. Không dựa vào số event đã nhận. Rebase, amend, cherry-pick, merge, checkout ngoài OMP, hook không cài hoặc ghi trạng thái thất bại đều không được tạo lỗ hổng.

Nếu muốn ngăn một thao tác trước khi nó xảy ra, phải chọn biên **trước** thao tác được owner cho phép, chẳng hạn pre-commit trên đúng index, hoặc required check bên hệ thống merge. Đây là quyết định triển khai riêng; post-commit không thể thay thế quyền này. Kiểm sớm các rủi ro như secret cần biên thích hợp trước khi chia sẻ, không đợi hết sprint.

### Ba ví dụ dễ đánh giá sai

- `SCP-002` của [catalog hiện hành](../../rules/SCP-002.toml) xét từng commit reachable từ H mà không từ B, so với first parent (root so với cây rỗng). Tới 800 dòng text thêm là sạch, 801–2000 advisory, trên 2000 là blocker khi kích hoạt đúng binding. Một commit thêm 2.100 dòng rồi commit sau xóa đi vẫn có vi phạm lịch sử; 5 commit độc lập mỗi commit 500 dòng không thành một vi phạm 2.500 dòng.
- [`HYG-004`](../../rules/HYG-004.toml) lại xét **đích mới được track** theo cây cuối và quy tắc deny/allow ở base. Rename tới đường dẫn bị cấm không được bỏ qua chỉ vì blob giống hệt. File chưa track ở worktree không phải bằng chứng đã thêm đích vào Git.
- Nếu branch được squash, PR head và commit cuối có thể khác OID, parent lẫn lịch sử. Công bố đang đánh giá đối tượng nào. Nếu hợp đồng yêu cầu kiểm trên merge result, phải lấy đúng candidate đó từ nguồn được ủy quyền và đối chiếu lại, không suy từ PR head xanh.

## 3. Xác minh task và integration trước khi phụ thuộc kết quả

Tiếp tục [ví dụ auth](09-oh-my-pi.md): A đã đổi dạng trả về, B đã viết test, C là reviewer nếu được giao. Workflow chọn điểm ghép và freeze; aw-swe không tự tạo commit để có `H`. Với công việc chưa commit, dùng bằng chứng trên view phù hợp hoặc receipt nếu được giao. Nếu cần protected check trên lịch sử mà chưa có `H`, nêu điều kiện đang thiếu, không đánh tráo worktree thành commit.

Tại candidate ghép, xác nhận:

- Scope và foreign delta có đúng assignment? Nếu thay đổi chứa file ngoài quyền, hiển thị rõ thay vì quy lỗi cho người cuối cùng dùng tool.
- Bằng chứng của A và B nói về phần nào? Typecheck của consumer, test với implementation cuối và invariant xuyên module đã được xét chung chưa?
- Việc nào là câu hỏi reviewer? Đã xác nhận contract rotation khi hai request đến cùng lúc chưa, hoặc đây là hành vi ngoài yêu cầu? Chưa có câu trả lời không đồng nghĩa code sai; thiếu một disposition bắt buộc thì chưa được chấp thuận.
- Có review/checkpoint gate trong assignment không? Với Full, review gắn đúng digest; operator riêng thực hiện checkpoint theo quyền. Nếu đổi bytes sau review, quay lại đánh giá candidate mới. Không sao chép verdict cũ chỉ vì tên branch giống nhau.

Nếu một task tích hợp ngay vào PR, không tự sinh hai lần chạy trùng chỉ vì có hai event. Có thể tham chiếu cùng report khi policy và mọi điều kiện trùng khớp; vẫn ghi hai quyết định có phạm vi rõ ràng. Khi môi trường CI bắt buộc độc lập, phải đo trên CI dù local đã xanh.

## 4. Đường kiểm soát tại CI/PR

### 4.1. Phân biệt hiện trạng repo và mục tiêu downstream

[Development v1](../development.md) mô tả job `aw-swe-gate` của chính repo chạy formatting, Clippy và release check. Job được yêu cầu trên `main` nhưng vẫn dùng một số input từ PR head; không đồng nghĩa đã chạy `check --protected-inputs` với nguồn base/head độc lập. Roadmap không tuyên bố downstream đã có CI an toàn chỉ vì cài CLI hoặc extension.

Đích là caller tin cậy bên ngoài candidate chọn B, H, policy, approved ref nếu có, môi trường và cách lấy review. Binary và phần điều khiển gate phải có nguồn được tin cậy; không build verifier từ PR chưa duyệt rồi coi chính nó là bên phán quyết đáng tin cho PR. Nếu muốn kiểm thử bản binary mới từ PR, chạy ở đường test riêng và ghi rõ mức tin cậy khác.

### 4.2. Trình tự ra quyết định

```mermaid
flowchart TD
    A[Caller chọn B, H và policy] --> B{Đủ đối tượng và nguồn quyền?}
    B -->|Không| C[Chưa thể xác minh]
    B -->|Có| D[Đọc binding và executable được duyệt]
    D --> E[Chốt target, runner và coverage]
    E --> F[Chạy hoặc xác minh evidence hợp lệ]
    F --> G{Đủ mọi phép đo bắt buộc?}
    G -->|Không| C
    G -->|Có| H{Có blocker?}
    H -->|Có| I[Chặn vì vi phạm]
    H -->|Không| J[Máy xác minh đạt]
    J --> K[Caller xét review và điều kiện merge riêng]
```

Sơ đồ chỉ mô tả nhánh machine check. Dù kết luận incomplete vẫn phải lưu findings của phần đã đo. Không cộng một lane `audit` thành công vào để làm xanh `check`.

1. **Lấy input.** Xác nhận hai full OID do caller cấp và object có mặt. So sánh đúng hai cây, không tự tìm merge-base. Shallow checkout thiếu object/lịch sử ⇒ caller provision đúng refs từ nguồn tin cậy hoặc báo gap. Không chọn một base gần hơn để thuận tiện.
2. **Đọc policy.** Catalog, lock/pin, plugin và `gates.toml` được sử dụng theo hợp đồng tại B; scope đọc tại approved ref do caller chỉ định. Đánh giá drift của đường dẫn protected, kể cả khi phần code thay đổi không có Python.
3. **Chọn phép đo.** Gắn tập `requested` với policy và khả năng runner. Không rút required set theo tool hiện có. Chỉ nhập evidence có provenance, đối tượng và độ phủ phù hợp. Local cache của người gửi PR không phải nguồn phê duyệt.
4. **Chạy cô lập.** Tách verifier và workspace candidate. `--gates` v1 là opt-in đi kèm `--protected-inputs`; manifest ở B nhưng script/test có thể thực thi code từ H. Dùng runner dùng một lần, không credential hay network, executable tin cậy, env allowlist, timeout, giới hạn output và quyền ghi. Plugin test, thư mục tạm, offline mode hoặc argv không qua shell **không** tự tạo sandbox.
5. **Đối chiếu protected review.** Ở v1, `--protected-review-stdin` nhận record do caller tin cậy đưa từ ngoài sau khi xác minh reviewer và review thực. B/H, tập protected paths, review ID, reviewer và disposition phải khớp chính xác. Approved hợp lệ làm riêng `CFG-001` còn hiển thị advisory; không xóa violation khác, không thay policy đang dùng. Thiếu approval hợp lệ vẫn là blocker cho drift đã đo; input record không đọc/parse được là trường hợp incomplete khác biệt.
6. **Xuất báo cáo.** Hiển thị lane, input, run, coverage, findings, gaps và link artifact. Verdict máy chỉ nói liệu predicate đã đạt. Reviewer/owner và hệ thống branch protection quyết định phần còn lại. Khi H đổi do push tiếp, đánh giá lại trước merge.

### 4.3. Catalog xuất hiện giữa khoảng thay đổi

Giả sử mốc bắt đầu sprint B chưa có catalog cần thiết. Sau vài commit C mới vendor rule, H là đầu nhánh hiện tại. Protected check B..H thiếu record bắt buộc ở B vẫn incomplete. Không quét lịch sử do candidate kiểm soát để tự chọn C, không mượn `rules/` từ H hoặc binary, không ghép hai report khác cặp thành một PASS.

Nếu cần giải thích, owner độc lập có thể phê duyệt C làm mốc chẩn đoán; chạy riêng C..H và lưu hai report, cùng ghi chú phần (B,C] chưa được đo. `BASE_PRE_CATALOG` trong [guide](../guide.md) là ghi chú thủ công, không phải flag hay trường JSON. Để có một verdict toàn khoảng đạt cần lựa chọn lịch sử/đầu vào được phê duyệt đáp ứng hợp đồng; aw-swe không rewrite lịch sử để đạt việc đó.

## 5. Cuối sprint là một câu hỏi khác

Chỉ khởi tạo khi CAS hoặc caller cung cấp biên: danh sách work/attempt được nhận, khoảng thay đổi có nghĩa, phiên bản chính sách và tiêu chí. Nếu thiếu dữ liệu, nêu rõ “theo khoảng commit được cung cấp”, không gắn tên sprint hoặc suy task từ commit message. Phân biệt các task trên nhiều nhánh, commit bị thay, task không tạo commit, thay đổi chung và phần không gán được. Một commit xuất hiện trong nhiều task không được đếm chi phí nhiều lần.

### 5.1. Nội dung phải tổng hợp

- **Ảnh hưởng kiến trúc:** chu trình mới trên graph đủ phạm vi, fan-out tăng từng bước, phụ thuộc cắt qua boundary và module bị nhiều task cùng sửa. Phân biệt coupling chưa tính được với bằng 0. Dùng metric làm căn cứ chọn nơi review, không đổi `audit` thành hard gate.
- **Regression và giao điểm:** thay đổi auth có ảnh hưởng client, cache token, middleware hoặc migration không? Test chỉ kiểm happy path hay cả trường hợp revoke? Nêu bằng chứng tìm được và điều chưa xác minh; không khẳng định code sai chỉ vì không tìm tên test.
- **Tình trạng bằng chứng:** phép đo hợp lệ, stale, unsupported, phần trước catalog và ngoại lệ đến hạn. Không cộng số lần chạy thành số nghĩa vụ đã thỏa.
- **Chi phí vận hành:** chờ, chạy trùng, invalidation, tool chậm, token guidance và tín hiệu nhiễu. Tách số liệu đủ mẫu khỏi nhận xét. Không dùng dữ liệu này chấm điểm agent/cá nhân.
- **Việc cần quyết định:** ai xem xét, snapshot nào và tiêu chí gì. Deep review là hoạt động được giao khi có rủi ro xuyên task, không gọi model cho mọi sprint hoặc bắt đọc lại toàn bộ phần reviewer đã xác nhận.

Ví dụ báo cáo giả định, không phải kết quả đo của repo:

```text
Sprint auth · 3 task đã nhận · 1 task chưa ghép, không tính trong coverage
Phạm vi: hai module service/client, graph thiếu resolver của plugin ngoài repo

Máy: 0 cycle mới trên phần graph đã đo; 1 stage integration chưa hoàn tất
Khu vực cần xem: token cache có thêm consumer ở hai task khác nhau
Không xác định: coupling ngoài hai module vì chưa có boundary được duyệt
Bằng chứng cũ: test rotation chạy trước lần đổi implementation cuối
Hành động: đo lại stage trên cây tích hợp; reviewer xem contract invalidation
Kết luận: chưa đủ bằng chứng để đóng tiêu chí integration được giao
```

### 5.2. Dùng kết quả để cải thiện chu kỳ sau

Nếu một lỗi chỉ lộ khi ghép ba task, phân tích liệu có tín hiệu sớm hơn ở thay đổi API, dependency hay test selection. Đề xuất điều chỉnh trigger kèm ca replay tái hiện lỗi, đo chi phí mới và được owner duyệt. Nếu chỉ có nhận xét định tính, cập nhật hướng dẫn thay vì gắn nhãn hard rule. Nếu một check chưa từng có target nhưng vẫn tốn nhiều thời gian, kiểm lại hợp đồng applicability trước khi bỏ spawn. Không để engine tự học rồi tự đổi policy bắt buộc.

## 6. Nightly và vận hành ngoài OMP

Một job định kỳ có thể chạy phân tích chậm, replay catalog, đo drift, xác minh lại subset cache bằng đối chứng lạnh hoặc chạy mutation nếu dự án có cấu hình. Mỗi job phải nêu thời điểm, đối tượng và policy. Kết quả sau merge có thể mở điều tra hoặc đề xuất remediation nhưng không được ghi ngược “đã kiểm trước merge”. Không có CAS thì caller vẫn dùng CLI và CI với refs rõ ràng; không có agent thì câu hỏi review được gửi cho người phụ trách, không tự biến thành kết quả máy.

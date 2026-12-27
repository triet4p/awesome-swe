# 07 — Decision engine, planner và thực thi thích ứng

[Chỉ mục](README.md) · [Knowledge](06-knowledge-and-policy.md) · [State & evidence](08-state-and-evidence.md)

## 1. Tại sao không chọn duy nhất một hook?

Một agent có thể đọc 20 file mà không viết dòng nào. Một lần sửa `pyproject.toml` có thể làm cũ toàn bộ typecheck. Hai commit liên tiếp có thể chỉ là hai nửa của một refactor. Một reviewer có thể kết thúc lượt vì chờ dữ kiện. Số event không phải số lần cần đo, và chi phí đo không quyết định nghĩa vụ có tồn tại không.

**Decision engine xác định phải biết điều gì trước khi trả lời. Planner xác định cách rẻ nhất được phép để biết điều đó.** Planner được tối ưu thời điểm và chia sẻ công việc, không có quyền đổi câu hỏi. Nếu không đủ căn cứ để bỏ qua một phép kiểm thì không bỏ qua chỉ vì nó chậm.

## 2. Bốn mức chi phí và hai đồng hồ

Các con số sau là **giả thuyết thiết kế** để chạy đối chứng theo [chương 12](12-research-and-metrics.md), không phải benchmark, timeout của tool hay yêu cầu release đã ký.

| Mức | Ngân sách đề xuất ban đầu | Việc thường phù hợp | Không nên nằm ở đây |
|---|---|---|---|
| Observe | < 50 ms chi phí đồng bộ của handler ấm | Ghi identity, thêm đường dẫn gợi ý, tăng generation, đánh dấu stale | Clone repo, dựng toàn graph, gọi hàng loạt process. |
| Feedback | < 500 ms từ batch ổn định đến tín hiệu nhẹ | Suppression trên dòng mới, đường dẫn, budget file, hint về scope khi đủ dữ kiện | Giữ turn của agent để chờ integration suite. |
| Verify | Khoảng 1–5 giây cho workload targeted đã định nghĩa | Native lint, typecheck incremental khi tool hỗ trợ, test chịu ảnh hưởng, kiểm tra phạm vi worker | Cắt target bắt buộc hay biến timeout thành pass để vừa 5 giây. |
| Assure | Ngoài vòng tương tác, deadline theo gate | Kiểm tra đồ thị liên module, full typecheck, integration, quét an toàn, replay, kiểm tra dài | Để tất cả trôi tới nightly dù PR cần kết quả ngay. |

Đồng hồ thứ nhất là **thời điểm feedback còn hữu ích**. Sửa `# noqa` diện rộng khi đang ở function đó rẻ hơn tìm lại sau một sprint. Đồng hồ thứ hai là **hạn cần kết luận**. Một kết quả có thể chạy nền từ lúc bàn giao nhưng bắt buộc có trước merge. Hết ngân sách feedback chỉ thay cách lên lịch; đến hạn gate mà thiếu kết quả thì báo chưa đo đủ.

## 3. Ma trận sự kiện và hành động mặc định

Tên dưới đây là event nội bộ đề xuất. [OMP](09-oh-my-pi.md) và [Git/CI](10-git-ci-and-sprint.md) mô tả nguồn và giới hạn của chúng.

| Tín hiệu | Việc làm ngay | Công việc có thể được lập kế hoạch | Khi nào được giữ tiến trình |
|---|---|---|---|
| `SessionStarted` | Nhận diện context và khả năng tích hợp | Đọc state, preflight nhẹ, chẩn đoán readiness | Không bắt đầu bằng full check; thiếu engine phải hiện trạng thái thật. |
| `WorkReceived` | Lấy assignment, scope nếu có, chọn knowledge phù hợp | Cung cấp đoạn hướng dẫn và rủi ro biết trước | Chỉ với điều kiện đầu vào đã giao rõ cho workflow. |
| `FilesChanged` | Đánh dấu dirty, gộp cả path cũ/mới | Predicate rẻ cần phản hồi sớm trên bytes ổn định | Không phải hard gate hàng phím. |
| `ToolObserved` | Thu metadata và refs an toàn | Đối chiếu bằng chứng native tương đương | Không lặp tool chỉ vì vừa thấy tool chạy. |
| `TurnEnded` | Flush batch cần thiết, so freshness | Feedback ưu tiên cao, tránh lặp | Không chờ Verify/Assure mặc định. |
| `SubagentCompleted` | Xác thực binding và trạng thái terminal thuộc attempt đang xét | Đo phần được bàn giao, review focus, gửi Main nếu worker đã đóng | Chỉ khi có gate tại biên nhận bàn giao; worker nghiên cứu không tự tạo test. |
| `TaskCompleted` | Xác định candidate của task, đối chiếu tiêu chí trước khi caller chấp nhận | Đo mục tiêu và tương tác giữa các phần, kiểm tra evidence thiếu | Theo nghĩa vụ của task. Tên event là tín hiệu yêu cầu xét hoàn thành, không phải chấp thuận. |
| `CommitCreated` | Ghi identity commit, đối chiếu view và ref | Rule lịch sử, bổ sung việc còn thiếu, ghi snapshot | Post-commit không thể từ chối commit đã tồn tại. |
| `IntegrationRequested` | Chốt cặp và chính sách từ nguồn đáng tin | Coverage bắt buộc của snapshot kết hợp và lịch sử, kiểm tra trên runner thích hợp | Chặn quyết định tích hợp nếu còn blocker hoặc thiếu required. |
| `SprintCompleted` | Nhận mốc và tập công việc từ caller | Xem thay đổi xuyên task, xu hướng, regression, review sâu khi được giao | Chỉ giữ quyết định đóng sprint nếu policy yêu cầu. |
| `SessionStopping` | So nghĩa vụ đến hạn của phiên chính | Báo phần còn thiếu, giao lại việc dang dở | Không suy đây là task, commit hay sprint hoàn tất. |
| Lịch nightly do bên vận hành kích hoạt | Chọn kỳ và input rõ ràng | Drift, phân tích sâu, mutation hoặc phép đo đắt được khai báo | Không thay bằng chứng vốn phải có trước integration. |

Một hook có thể chỉ thêm dữ kiện rồi kết thúc. Nếu không có delta mới nhưng có nghĩa vụ đến hạn, vẫn phải xét lại nghĩa vụ. Nếu không có delta code nhưng policy, toolchain, scope, quyền hoặc ngày hết hạn thay đổi, không dùng đường tắt “không có file đổi”.

## 4. Quyết định theo từng nghĩa vụ

Đầu vào gồm fact đã quan sát và độ đầy đủ của chúng, đơn vị tri thức đã chọn, nguồn policy, biên hiện tại, candidate, danh sách evidence có thể đối chiếu, quyền runner và ngân sách. Đầu ra là đồ thị action với reason, scope, hạn và quan hệ phụ thuộc, không phải một boolean `should_run`.

```text
đối chiếu snapshot, nguồn policy và công việc hiện hành
lấy cả nghĩa vụ tồn từ trước lẫn ứng viên mới theo event
với từng nghĩa vụ:
    nếu chứng minh được ngoài phạm vi → skip, nêu bằng chứng không áp dụng
    nếu thiếu facts để quyết định → thu thêm facts, mở rộng phép đo an toàn
        nếu vẫn không biết → report_gap, không tự miễn
    nếu cần hướng dẫn hoặc review → guide / request_review theo đúng consumer
    nếu cần phép đo:
        có kết quả tương đương, còn tin được → reuse
        có lượt chạy tương thích đối tượng và thời hạn → join
        chưa đến hạn, không có lợi ích phản hồi sớm → defer kèm biên đánh thức
        runner đủ quyền và có input → run
        còn lại → report_gap, chỉ ra nơi có thể đo
khi nhận kết quả: đối chiếu lại freshness, coverage và quyền
khi quyết định tại một biên: xét mọi nghĩa vụ đến hạn, kể cả phần không được lập lịch thành công
```

`skip` chỉ dành cho không áp dụng có chứng minh; không dùng cho lỗi, thiếu executable hay user không muốn nghe. `join` chưa phải coverage. `defer` cần một điểm đánh thức cụ thể và owner; không có lịch đáng tin thì phải hiện phần việc tồn đọng, không giả vờ sẽ được chạy. `guide` không hoàn tất nghĩa vụ `request_review`. Một run `failed` đủ bằng chứng có thể tái sử dụng để báo lại vi phạm còn tồn tại; cache không chỉ dành cho màu xanh.

### 4.1. Chọn phạm vi theo loại hợp đồng

| Hợp đồng | Thay đổi làm cũ kết quả | Đường tối ưu hợp lệ | Sai lầm dễ gặp |
|---|---|---|---|
| Dòng thay đổi | Bytes ở hai đầu, path, rule và ranh giới diff | Xét hunk theo đúng base, dùng parser cần thiết để phân biệt comment | Dùng hash file H nhưng bỏ B khi predicate chỉ xét dòng mới. |
| File-local | Nội dung, path/mode liên quan, config và tool | Chỉ đo file chưa có evidence khi verifier cho phép phân tách | Cho rằng mọi rule linter đều độc lập từng file. |
| Typecheck | Dependent sources, graph, resolver, stubs, flags, tool và môi trường | Dùng incremental state chính thức hoặc kiểm root bao phủ đủ | Chạy một file implementation rồi tuyên bố public API không làm hỏng consumer. |
| Cấu trúc kiến trúc | Cạnh mới/mất, mapping module, boundary và graph của cả hai đầu | Phân tích vùng ảnh hưởng với bằng chứng graph đầy đủ | Chỉ đọc các file đổi nên bỏ sót chu trình qua file không đổi. |
| Test | Source, test, fixture, shared setup, data, feature, môi trường | Chọn target dựa trên quan hệ có căn cứ; xét riêng collection và hành vi | Chạy collection thành công và trình bày như tất cả test đã pass. |
| Lịch sử | Commit OID, parent, topology, range, chỉ số đo | Memoize kết quả từng commit độc lập đúng thuật toán và kiểm đủ tập | Dùng net diff để miễn commit từng vi phạm rồi bị revert. |
| Review/receipt | Toàn candidate và context, attempt, assessment và approval | Đối chiếu record cùng identity theo phase | Ghép hai PASS trên hai phần thành PASS trên cây đã merge. |

### 4.2. Ví dụ ra quyết định cụ thể

**Chỉ sửa README.** Nếu policy file-local Python không áp dụng và đã biết đủ changed set, ghi `skip` cho chân đó, không probe Pyright. Vẫn kiểm rule tài liệu, đường dẫn hoặc liên kết workflow có liên quan. Nếu README chính là vùng plan có digest do scope sử dụng, cần xét staleness. Không có shortcut toàn cục theo đuôi `.md`.

**Đổi kiểu trả về.** `auth/service.py` thay contract trả token. `handlers.py` không đổi nhưng dùng trường cũ. Phép kiểm format file đó có thể còn hợp lệ; phép kiểm kiểu cho consumer không còn hợp lệ. Nếu resolver thiếu thông tin dynamic import, kiểm type root đủ rộng theo policy. Nếu không thể đo đủ, ghi rõ phần không kết luận được.

**Sửa cấu hình lint.** Head thay selection và version tool. Cảnh báo local về config mới chỉ là preview; protected check vẫn phân giải theo B. Lượt Ruff do agent chạy với selection mới chưa bảo đảm evidence cho invocation cũ. Nếu policy coi config là protected input thì đánh giá drift riêng, không chờ có lỗi lint mới báo.

**Có plugin cho diagram nhưng không đổi diagram.** Được tránh tạo snapshot và spawn khi nguồn tin cậy khẳng định rule chỉ áp dụng trên matched target, cả hai phía rename đã được xét, không có nghĩa vụ toàn cây hoặc bắt buộc báo phiên chạy rỗng và không có lỗi lập tập. Nếu hợp đồng cũ yêu cầu một run bất kể target thì vẫn phải chạy cho tới khi hợp đồng được thay có kiểm chứng. `offered=[]` do lỗi đọc không phải “không áp dụng”.

## 5. Thực thi và điều phối tài nguyên

### 5.1. Gom việc mà không mất biên

Adapter giữ tập đường dẫn có thể bẩn theo repo/worktree và một số thế hệ tăng dần. Nhiều edit sát nhau gộp thành một batch có giới hạn chờ tối đa; khi có bàn giao hoặc integration, chốt candidate và flush ngay phần cần thiết. Sự kiện thay đổi giữa lúc chốt tạo thế hệ kế tiếp. Không gộp qua chuyển branch, thay worktree, hủy assignment hay đổi nguồn policy. Nếu queue tràn, đặt cờ phải đối chiếu lại thay vì bỏ im lặng.

Đường ưu tiên là phản hồi rẻ có ích và nghĩa vụ đang tới hạn. Công việc nền không được chiếm hết CPU, I/O hay slot runner của tác vụ đến hạn. Chia sẻ một phép đo chỉ khi identity, nguồn, điều kiện cô lập, deadline và quyền chia sẻ cho phép. Nếu runner có giới hạn, lập lịch rõ phần đang đợi, không dựng process cho mọi verifier cùng lúc. Kiểm tra có trạng thái ghi hoặc gây side effect phải tách workspace và không tự động nhập chung chỉ vì argv giống nhau.

### 5.2. Thực thi nội bộ, external và delegated

- Predicate nội bộ đọc snapshot đã ràng buộc; thu target, phát hiện thiếu dữ liệu và trả về quan sát, không làm thay đổi cây đang xét.
- Adapter external chọn executable được phép, argv cấu trúc thay vì ghép shell từ input, cwd, env allowlist, timeout, watchdog và giới hạn output. Ghi nhận code thoát, lỗi start, signal, parse, coverage riêng. Mọi command có thể chạy code dự án phải theo chính sách cô lập tương ứng. Chế độ offline không tự tạo sandbox.
- Đường delegated không chạy model. Gửi phần tóm tắt, căn cứ và consumer, sau đó chờ kết quả từ workflow nếu có nghĩa vụ. Nếu agent đang idle, một advisory không phải lý do đánh thức nó tự động.

### 5.3. Hủy, lỗi và kết quả đến muộn

Một worker bị hủy rời khỏi danh sách chờ. Chỉ hủy lượt dùng chung nếu không còn consumer hợp lệ và có thể dừng an toàn. Không giết process của người dùng mà engine chỉ quan sát. Nếu kết quả trả về sau khi candidate đổi, lưu nó theo input cũ khi phù hợp, đối chiếu lại cho input mới rồi mới hiển thị. Không ghi đè kết quả mới bằng kết quả cũ đến sau.

Timeout giao tiếp không chứng minh tool đã kết thúc; cần đối chiếu request/run trước khi cấp một lượt mới. Không lặp vô hạn khi thiếu pin, policy sai hoặc không có runner. Chỉ thử lại khi nguyên nhân có thể thay đổi và còn ngân sách. Khi lỗi bắt buộc chưa được giải quyết, trả lý do, evidence từng phần và hành động khắc phục; không đổi `required`.

## 6. Trace đánh giá một lần bàn giao

Giả sử A sửa `auth/service.py`, B sửa `tests/test_rotation.py`, trước đó đã có một lượt test cho implementation cũ. Bàn giao của A không mặc nhiên bao gồm B. Khi Main có snapshot kết hợp, planner có thể lập bảng sau **nếu** hợp đồng của các verifier cho phép:

| Nghĩa vụ | Quyết định | Căn cứ |
|---|---|---|
| Lint file service | `reuse` | Nội dung, path, tool/config, target, trust và điều kiện phân tách khớp. |
| Kiểm kiểu root auth | `join` | Runner đang xử lý đúng dependency closure có thể chia sẻ. Cần đợi report thật. |
| Test rotation | `run` | Lượt trước dùng implementation cũ, dù file test không đổi. |
| Hành vi revoke token cũ | `request_review` | Policy giao reviewer xác nhận contract nghiệp vụ; chưa nhận disposition. |
| Kiểm tra tương thích toàn hệ thống | `defer` | Không phải gate của bàn giao hiện tại, phải đánh thức lúc `IntegrationRequested`. |
| Plugin diagram file-local | `skip` | Không có target phù hợp và hợp đồng đã xác minh empty scope. |

Nếu Main được yêu cầu xác nhận ngay compatibility toàn hệ thống thì dòng `defer` không còn hợp lệ. Nếu CI đòi isolated runner thì không được suy từ `reuse` local sang `reuse` trong CI. Quyết định luôn có ngữ cảnh và lý do, không được sao chép một bảng hành động làm mặc định cho mọi repo.

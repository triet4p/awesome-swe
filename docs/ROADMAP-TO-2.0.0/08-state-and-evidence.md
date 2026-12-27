# 08 — Trạng thái, bằng chứng và khả năng tái sử dụng

[Chỉ mục](README.md) · [Planner](07-planner-and-execution.md) · [Oh My Pi](09-oh-my-pi.md)

## 1. Hệ thống cần nhớ gì, vì sao phải nhớ?

Một worker đã lint file A, worker khác bổ sung test B và Main chuẩn bị ghép hai phần. Chỉ lưu “Ruff pass lúc 10:30” không giúp Main quyết định gì. Cần biết Ruff nào đã chạy, trên nội dung nào, với config nào, kết quả nói được điều gì, có dùng được cho cây ghép hay không và ai chấp nhận loại bằng chứng đó. Mặt khác, lưu toàn bộ hội thoại, nội dung repo và stdout vô thời hạn là không cần thiết.

Tách bốn kho theo vai trò, ngay cả khi một implementation dùng chung hạ tầng:

| Kho | Dữ liệu | Vòng đời và thẩm quyền |
|---|---|---|
| Bộ nhớ phiên | Batch dirty, người nhận, tác vụ đang đợi, dấu vết dedup ngắn hạn | Mất được. Khôi phục bằng đối chiếu lại, không suy mọi thứ đã sạch. |
| Cache cục bộ | Fingerprint, phạm vi graph, run có thể tái dùng, trạng thái hiển thị, chi phí quan sát | Xóa hoặc rebuild được. Không phải nguồn policy, chứng thư độc lập hay nơi duy nhất chứa approval. |
| Evidence bền vững | Report bất biến, receipt, input refs, review và checkpoint records cần lưu theo quy trình | Địa chỉ và digest do caller/CI kiểm soát; có chính sách giữ và quyền đọc riêng. |
| Nguồn sự thật | Git objects, approved manifest, context được cấp, policy ở base, environment thực thi đáng tin | Được đọc lại khi cần. Bản sao trong cache hoặc candidate không tạo ra trust. |

**Phép thử thiết kế:** xóa cache trước khi đánh giá cùng candidate trên cùng môi trường hợp lệ chỉ có thể làm phát sinh công việc đo lại; nó không được thay đổi rule nào phải đo, tự tạo PASS, xóa một waiver đã bị thu hồi hay làm mất record cần kiểm toán.

## 2. Ba lớp định danh và một lớp tương đương

### 2.1. Repository và worktree

Không dùng `cwd`, tên branch hoặc remote URL làm identity duy nhất. Repo có thể có nhiều checkout, linked worktree, submodule và ref di chuyển. Phân biệt repository được caller tin cậy với định danh local dùng để khóa ghi; phân biệt Git common directory với worktree và index cụ thể. Một repo vừa checkout lại cùng đường dẫn không được thừa hưởng quyền của repo trước. Chuẩn hóa đường dẫn theo filesystem thực, nhưng không làm mất tên case-sensitive trong cây Git; chặn traversal, đường dẫn tuyệt đối ngoài root và symlink escape theo hợp đồng input.

### 2.2. Work và candidate

`work_id` xác định việc, `attempt_id` xác định lần giao hiện hành. `assessment_id` hoặc vòng review phân biệt hai đánh giá. Runtime giữ mapping sang session và agent handle; không nhét ID runtime vào receipt portable. Khi work A bị thay, event cho A cũ không được nhận như câu trả lời của A mới.

| View | Bytes được nói đến | Khi nào không được đổi view |
|---|---|---|
| Worktree | Nội dung làm việc thực tế, gồm file mới trong phạm vi nếu hợp đồng cho phép | Có staged-only, CRLF/filter hoặc file đang sửa dở; không giả làm blob Git. |
| Index | Bytes đã stage trong index của đúng worktree | Stage từng phần khác working copy hoặc commit vừa tạo. |
| Head | Blob và mode trong cây commit đã giải quyết ra OID | Ref có thể đổi sau khi lập kế hoạch; không resolve `HEAD` lần nữa rồi gắn vào lượt cũ. |
| Protected pair | Hai OID B, H và dữ liệu phạm vi/lịch sử theo predicate | Không thay B bằng parent gần nhất, merge-base tự đoán, hay phiên bản mới hơn có sẵn rule. |

Bắt đầu đo trên view đã chốt. Với worktree có writer đồng thời, dùng snapshot ổn định nếu verifier cần toàn cây; với predicate chỉ đọc tập nhỏ, có thể lấy bytes một lần cùng fingerprint và đối chiếu lại input liên quan trước publish. Nếu phát hiện lệch và không thể dựng trạng thái nhất quán, báo stale/gap; không tạo receipt giả cho một tập bytes chưa bao giờ cùng tồn tại.

### 2.3. Evidence của phép đo khác với quyết định trên candidate

Một **run** trả lời câu hỏi hẹp về tập input đã đo. Một **assessment** kết hợp các run theo nghĩa vụ của một candidate, tại một biên, trong một trust domain. Một **review** hoặc **checkpoint** là bản ghi của bên có thẩm quyền trên chính candidate đó. V2 tối ưu trước hết ở lớp run; không copy nguyên ba lớp còn lại vì một file có cùng hash.

Ví dụ commit chỉ thêm README làm digest toàn candidate đổi. Nếu contract thực sự file-local và policy cho phép, bằng chứng format của một file Python nguyên vẹn có thể được tham chiếu trong assessment mới sau khi đối chiếu. Một PASS đánh giá toàn bộ candidate cũ không tự áp sang commit mới. Nếu gate quy định đo lại đúng commit hoặc đúng runner, việc nội dung tương đương không miễn được quy định đó.

## 3. Hợp đồng tái sử dụng

Mỗi verifier công bố phần đầu vào ảnh hưởng đến kết quả, phần nào phân tách hoặc hợp thành được, độ mới tối đa nếu cần, và điều kiện không được cache. Mặc định khi chưa có hợp đồng là **không tái dùng để thỏa gate**. Khóa tra cứu nhanh chỉ tìm ứng viên; khi đọc phải kiểm lại metadata, nguồn và coverage.

| Thành phần | Ví dụ phải xét |
|---|---|
| Phép đo và nghĩa | Rule/predicate ID, binding, version verifier, adapter/parser, chế độ thực thi và quy tắc severity. |
| Dữ liệu | Nội dung, path, mode, thêm/xóa/rename, base khi xét delta, parent graph khi xét lịch sử, dependency closure, generated inputs và test fixtures. |
| Công cụ | Executable đã giải quyết, danh tính/nội dung tin cậy, version thực chạy, argv có ngữ nghĩa, target, feature và config đã resolve. Hai bản cùng thỏa minimum chưa chắc tương đương. |
| Môi trường | OS, architecture, runtime, resolver, biến ảnh hưởng đã được phép, phụ thuộc và isolation class. Không lưu giá trị bí mật để “hoàn thiện” khóa. |
| Coverage | Mục tiêu `requested`, phần `targets` thực đo, `unsupported`, ngoại lệ, kết quả collection, điều kiện ghép. |
| Nguồn và quyền | Repository, policy digest và approval áp dụng, runner/trust domain, quyền đọc, yêu cầu freshness, nguồn bằng chứng, tình trạng thu hồi. |

Quá trình xét một record:

1. Tìm theo fingerprint có version, định dạng canonical có phân tách kiểu/độ dài; không ghép chuỗi đường dẫn mơ hồ. Không lấy timestamp hay tên lệnh làm identity.
2. Đọc record và artifact được tham chiếu. Kiểm integrity, provenance, quyền truy cập và hiệu lực. Digest trùng chỉ chứng minh nội dung khớp với digest; không chứng minh người viết đáng tin.
3. Đối chiếu hợp đồng verifier với input hiện tại. Tập lớn bao phủ tập nhỏ chỉ khi tính chất kết quả cho phép chiếu xuống; nhiều tập con chỉ ghép được nếu không có tương tác bị bỏ qua. `pytest -k` không chứng minh full suite, graph module thiếu không chứng minh không có chu trình.
4. Xét yêu cầu tại biên. Nếu policy đòi đo trên runner độc lập, local record có thể giúp chẩn đoán nhưng không làm giảm required set. Nếu hiện tại không xác nhận được một input, đo lại an toàn hoặc `report_gap`.
5. Ghi `reuse` với link tới run gốc, lý do và phạm vi dùng được. Không phát sinh timestamp “đã chạy tool mới” và không tăng số native run thực tế.

Không giữ kết quả `unavailable` như bằng chứng pass. Có thể giữ **trạng thái lỗi môi trường** để tránh probe liên tục đến khi PATH, tool, config, runner hoặc lịch tái kiểm tra thay đổi. Đến biên bắt buộc phải đánh giá lại khả năng đo. Không cache một kết quả flaky có phụ thuộc thời gian, mạng hoặc state bên ngoài như một predicate thuần nếu chưa kiểm soát được yếu tố đó.

## 4. Thu bằng chứng từ tool mà agent đã chạy

| Bằng chứng quan sát | Được sử dụng như thế nào |
|---|---|
| Agent viết “Ruff xanh” | Thông tin bàn giao, không phải machine evidence. |
| Hook thấy chuỗi shell `ruff check ...` và process exit 0 | Có tín hiệu đã chạy một lệnh; chưa biết alias, pipeline, version, target, snapshot trước/sau hay output có bị xử lý không. |
| Adapter đã biết executable, argv, cwd, môi trường, report máy hợp lệ, input cố định và coverage khớp | Ứng viên dùng lại theo predicate và trust domain tương thích; lưu provenance của invocation thật. |
| Report do runner được policy chấp nhận, có identity và artifact ràng buộc đúng candidate | Có thể đáp ứng nghĩa vụ tại biên đó sau khi verify; review/chốt commit vẫn là kết quả khác. |

Không bắt agent nhập thêm manifest mỗi lần chạy chỉ để hệ thống có cache hit. Tận dụng tích hợp có cấu trúc khi khả dụng. Nếu không đủ, ghi rõ thiếu thuộc tính nào. Đừng lặp ngay một lệnh không thể tin chỉ để tăng tỷ lệ xác minh local; lập lịch phép đo có thẩm quyền đúng hạn.

## 5. Mô hình lưu trữ local và đồng thời

Phương án đầu là SQLite local, ví dụ `.swe/cache/state.db` nếu đường dẫn được bỏ qua an toàn và không đưa cache vào snapshot. Nếu không đáp ứng điều đó, dùng vùng dữ liệu local tách theo repo/worktree của caller. Không tự sửa `.gitignore`, không nạp DB, migration script hay file thực thi do candidate commit. Không suy DB an toàn vì nằm trong thư mục ẩn. Cần kiểm tra đường dẫn, chủ sở hữu, permission, symlink và các sidecar trước khi sử dụng.

| Tập dữ liệu logic | Nội dung chính | Quy tắc cập nhật |
|---|---|---|
| `contexts` | Repo/worktree, generation, ref quan sát, dirty roots, thế hệ policy | Tăng generation khi input thay đổi; ghi cờ cần reconcile nếu bỏ lỡ event. |
| `graphs` | Root, version extractor, phạm vi, cạnh, tập chưa phân giải | Không dùng graph của một cấu hình cho target/feature khác. |
| `runs` và `coverage` | Input key, artifact ref, result, target thực đo, provenance | Tách record đã hoàn tất khỏi run đang chạy; không lưu state nửa chừng như kết quả hợp lệ. |
| `leases` | Work key, owner, generation của lease, hạn và trạng thái chủ thể | Cấp/chuyển với thao tác nguyên tử, không giữ transaction suốt thời gian subprocess chạy. |
| `assessments` | Candidate, policy, boundary, evidence refs, phần thiếu và lý do | Mỗi decision có phiên bản riêng; không sửa một quyết định cũ thành kết luận của candidate mới. |
| `delivery` | Fingerprint vấn đề, recipient, attempt, lần gửi và trạng thái mới nhất | Không dùng cờ đã gửi cho A để giấu vấn đề cần báo cho Main/CI. |

Đây là mô hình logic, chưa phải schema SQL đóng băng. Chọn journal, timeout và chiến lược migrate sau khi thử concurrent readers/writers, Windows file lock, checkout chỉ đọc và lỗi đầy đĩa. Cache không bắt buộc phải hiện hữu mới được verify.

### 5.1. Hai worker cùng một checkout

1. A ghi `auth/service.py`, B ghi test. Event của A đến sau B. Adapter ghi cả hai path, không coi timestamp mới hơn là tác giả của mọi thay đổi.
2. A và B cùng yêu cầu typecheck. Nếu phép đo cùng input ổn định, quyền và mức cô lập, chỉ một owner nhận lease. B tham gia chờ kết quả. Không chia sẻ raw output có phạm vi nhạy cảm ngoài quyền B.
3. Khi phép đo đang chạy, A sửa tiếp kiểu trả về. Generation tăng. Kết quả đầu vẫn có thể hợp lệ với snapshot cũ, không được công bố xanh cho cây mới. Nếu chỉ một tập con không bị ảnh hưởng, xét lại theo hợp đồng chứ không tái dùng cả report.
4. B bị hủy. Gỡ B khỏi danh sách đợi; không hủy việc A vẫn cần. Nếu owner chết, client còn lại xác định tình trạng và nhận lease mới theo điều kiện phục hồi. Dùng token thế hệ để chặn owner cũ ghi đè khi quay lại. Không tự chạy lại tác vụ có side effect chưa rõ kết cục.
5. Main nhận kết quả tích hợp. Nếu cả hai cùng sửa một file và không đủ bằng chứng ownership, chỉ gắn finding cho candidate chung, đề nghị Main phân định. Không phát hành hai receipt cá nhân từ một diff chung.

Ở hai linked worktree khác nhau, tách generation, index, ref và delivery. Chỉ chia sẻ phép đo immutable đã chứng minh được phép chia sẻ cả dữ liệu lẫn quyền. Hủy session không tự hủy nghĩa vụ đã giao cho CI.

### 5.2. Phục hồi, làm sạch và dữ liệu cá nhân

- Crash trước khi commit record hoàn tất ⇒ record đang chạy không thành evidence. Event có thể phát lại; đối chiếu với trạng thái thật trước khi quyết định.
- DB lỗi, migration không hỗ trợ, đang khóa lâu hoặc hết dung lượng ⇒ báo suy giảm, cô lập cache lỗi, đo độc lập khi có thể. Không tự xóa source hay ledger audit. Nếu không thể giữ evidence bắt buộc, báo incomplete.
- Đặt ngân sách dung lượng và retention theo loại record. Thu hồi references hết hạn, dọn graph/snapshot tạm và lease bỏ dở; không dọn artifact bền vững do bên khác sở hữu. Thao tác xóa cache hiển thị phạm vi trước khi thực hiện.
- Mặc định không lưu source, prompt, access token, env dump, đường dẫn home, raw stdout hay nội dung secret. Finding an toàn có thể lưu rule, vị trí tương đối và thông báo sau redaction. Nếu không thể định danh input nhạy cảm một cách an toàn, tắt reuse cho phép đo đó. Không gửi telemetry ra ngoài theo mặc định.

## 6. Receipt và các biên cần mức tin cậy cao

Đường hiện có của v1 dùng context do caller cấp và `receipt capture` trên `worktree`, `index` hoặc `head`; giữ riêng delta thuộc phạm vi và foreign delta. `receipt verify` đối chiếu candidate → review → pre-checkpoint → post-checkpoint. Tham khảo [CLI](../cli.md) và [receipt schema](../../skills/aw-swe-schema/references/receipt.md). Không có phase nào tự stage, commit, tạo record reviewer hoặc cấp quyền operator.

Trong v2, cache hỗ trợ tìm artifact để trình, không sản xuất retroactive approval. Ở mỗi phase phải đối chiếu identity, scope, base, tip dự kiến, candidate digest, evidence refs và các điều kiện riêng. Nếu một byte có ý nghĩa thay đổi sau PASS thì tạo candidate mới, cần assessment hiện hành. Nếu đúng PASS nhưng checkpoint chưa diễn ra hoặc không khớp, tình trạng là `commit_pending` theo workflow Full; không coi task đã qua toàn bộ biên. Tách rõ `machine`, `review`, `checkpoint` ngay cả khi giao diện chỉ đủ chỗ hiển thị một dòng.

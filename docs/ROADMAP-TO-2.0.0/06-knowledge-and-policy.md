# 06 — Knowledge và policy: dùng được mà không phải học cách viết rule

[Chỉ mục](README.md) · [Kiến trúc](05-architecture.md) · [Planner](07-planner-and-execution.md)

## 1. Vấn đề của cách dùng cũ

Để bật một Python floor đáng tin không chỉ cần biết “dự án này dùng Python”. [Guide v1](../guide.md) yêu cầu import root, type root, workflow/job/step, đường dẫn stage, tool pin và các binding tương ứng ở base. Thêm `rules/*.toml` không tự tạo implementation; bật `gates.toml` không đồng nghĩa gate được chạy; cài skills không đồng nghĩa agent đã nạp chúng. Một người dùng có thể làm đúng một bước và vẫn gặp `2` ở bước kế tiếp vì nhầm các lớp này.

Mục tiêu là đưa độ phức tạp về nơi hiểu nó nhất. **Developer sử dụng** cần biết lỗi, phạm vi, cách xử lý. **Maintainer dự án** cần biết nguồn policy, lựa chọn áp dụng và giới hạn quyền. **Tác giả rule** cần hiểu verifier, dữ liệu, fixture và lifecycle. Giao diện mặc định không buộc ba nhóm học cùng một schema.

## 2. Ba mặt khác nhau của cấu hình

| Mặt | Ví dụ nguồn | Ý nghĩa | Điều không được suy ra |
|---|---|---|---|
| Thực tế quan sát | `pyproject.toml`, `ruff.toml`, `Cargo.toml`, `package.json`, build files, lock, workflow CI, executable đã xác nhận | Project có thể sử dụng tool và package nào, target có thể ở đâu | File xuất hiện không phải lệnh cho phép thực thi, package script không tự thành gate. |
| Ý định | Profile, automation, mức hướng dẫn theo chủ đề, lựa chọn UI | User muốn mức trợ giúp nào, maintainer muốn đề nghị chuẩn nào | Chọn `lightweight` không được tắt protected policy. |
| Hợp đồng bắt buộc | Catalog, binding, pin, manifest, lock, gate, scope và approved context tại nguồn được ủy quyền | Mệnh đề nào phải đo, input nào được tin, ai có quyền nhận kết quả | Candidate tự thêm file cùng tên không tạo authority. |

Bộ phân giải xuất **effective policy**: một bản nhìn có thể giải thích, không phải một file TOML thứ tư mà người dùng phải cập nhật bằng tay. Mỗi quyết định giữ `source`, `revision`, giá trị hiệu lực, lý do ưu tiên và những khai báo bị bác. Snapshot này gắn với lần lập kế hoạch. Khi policy đổi, hiển thị diff hiệu lực, không chỉ diff văn bản.

### 2.1. Profile và cấu hình tối thiểu

Ví dụ `.swe/config.toml` **đề xuất cho giao diện v2**. Không phải schema `.swe/policy.toml` hiện hành. Không cần file nếu mặc định cục bộ là đủ.

```toml
profile = "balanced"

[automation]
agent = true
git = true

[quality]
architecture = "strict"
testing = "balanced"
documentation = "advisory"
```

`automation` mô tả tích hợp mong muốn. Extension hoặc hook chỉ được ghi sau bước cho phép; file không tự cài executable. `quality` mô tả hành vi theo chủ đề, ví dụ kiến trúc có thể yêu cầu phân tích ảnh hưởng sâu hơn trong khi tài liệu chỉ gợi ý. Việc nâng thành bắt buộc phải qua phê duyệt và có verifier/consumer hợp lệ. `strict` không làm thay đổi tính chất của heuristic.

| Profile | Trước bàn giao | Tại bàn giao và integration | Cùng giữ |
|---|---|---|---|
| `lightweight` | Chỉ tín hiệu có độ chắc cao, ưu tiên check file rẻ, gợi ý dài chỉ khi hỏi | Kiểm phần thay đổi quan trọng và các nghĩa vụ đã giao | Mọi floor đã duyệt, bảo vệ input và yêu cầu review. |
| `balanced` | Gợi ý đúng lúc, gom file, vô hiệu hóa bằng chứng, tránh nhắc lặp | Targeted verification, mở rộng khi đổi contract, xét phần tương tác | Không trì hoãn quá biên được giao. |
| `strict` | Preflight rộng hơn, nêu khoảng trống sớm, theo dõi nguồn evidence chặt | Đề nghị coverage sâu và review theo risk policy, đòi bằng chứng theo chuẩn được phê duyệt | Không chạy mã không tin cậy, không tự cấp quyền review/commit. |

### 2.2. Khởi tạo trên một repo chưa dùng aw-swe

1. Xác định root, worktree, môi trường và nguồn executable được phép. Đọc metadata như dữ liệu. Không chạy `npm` scripts, build, import module hay plugin để “xem có dùng được không”.
2. Nhóm theo package/root. Một repo có Python ở `services/` và Rust ở `tools/` không tự có type root tại repo root. Ghi candidate root và lý do; khi có nhiều lựa chọn không phân biệt được, trình maintainer chọn thay vì tự lấy lựa chọn đầu tiên.
3. Tách `detected`, `ready`, `needs_configuration`, `unavailable` ở tầng cài đặt. Biết đường dẫn tới Pyright chưa đủ biết invocation và version hợp lệ. Một gate có thể đủ cấu hình nhưng cần runner khác.
4. Đề xuất profile và **preview**: sẽ kiểm gì, khi nào, có thể chạy code nào, cần đọc/ghi đường dẫn nào, phần chưa đo, lý do. Có thể chỉ sử dụng local guidance mà không ghi file vào repo.
5. Với nhu cầu kiểm soát chính thức, dựng đề xuất catalog/binding, pin, policy và wiring CI; cho xem diff và nhánh xung đột. Maintainer duyệt qua quy trình dự án. Chỉ từ một base đã chứa input được duyệt mới dùng chúng cho protected check. Không để thay đổi được phê duyệt bởi chính cấu hình nó vừa sinh.
6. Kiểm lại qua đường chạy thật: extension đã handshake, tool đúng ngữ cảnh, fixture có thể replay và một thay đổi mẫu cho kết quả có căn cứ. Lưu inventory để cập nhật/gỡ; không tự xóa file cũ user sửa.

### 2.3. Khi nguồn xung đột

Không dùng một phép `last write wins` cho mọi field. Phân quyền theo từng loại dữ liệu trước, rồi mới chọn giá trị trong cùng nguồn hợp lệ.

- Required predicate và mức tối thiểu đọc theo nguồn được duyệt. Trong catalog có tầng `floor > project > default` theo [quy ước v1](../research/50-decisions.md); chỉ dùng cho đúng record cùng miền, không biến nó thành quy tắc ủy quyền Git.
- Scope/seam đọc tại approved ref riêng. `scope init` và `scope seam derive` tạo bản để xem xét, không phải approval. Manifest stale, digest section sai hoặc thiếu seam bắt buộc phải được giải quyết tại nguồn.
- Cấu hình native quyết định hành vi đúng của lần chạy native theo hợp đồng. Ví dụ Ruff theo repo config và Ruff được gọi isolated với selection riêng không mặc nhiên cung cấp cùng evidence dù cùng executable.
- User tùy chỉnh tiếng ồn và nhịp local trong giới hạn. Nếu hạ profile ở head, phần thay đổi đó là đề xuất cho tương lai; không nới chuẩn đang dùng để xét head. Nếu hai nguồn cùng thẩm quyền xung đột mà không có quy tắc phân giải, báo rõ khóa và cả hai nguồn, không lấy giá trị tiện nhất.
- Một subsection không khai khác với subsection khai sai. Đừng biến typo trong một phần bắt buộc thành “tính năng chưa bật”. Preview phải khoanh đúng đường dẫn, key, kỳ vọng, giá trị quan sát đã che dữ liệu nhạy cảm và hành động tiếp theo.

Ví dụ giải thích: *“Không chạy kiểm tra documentation nâng cao vì profile local chỉ đề nghị advisory và không đổi tài liệu. Vẫn kiểm protected input vì workflow đã thay đổi; profile local không có quyền bỏ `CFG-001`. Không nhận kết quả Ruff trước vì selection khác.”*

## 3. Một cách chọn kiến thức, nhiều cách thực thi

`Knowledge unit` là mô hình chung để tìm **đúng thứ cần dùng**, không ép tất cả vào cùng một kiểu verdict. Các loại sau là vai trò logic của v2, không phải giá trị enum `kind` mới được phép đặt vào record v1.

| Loại | Dữ liệu cần | Kết quả hợp lệ | Ví dụ và giới hạn |
|---|---|---|---|
| Deterministic | Artifact ổn định, phạm vi và predicate | Finding/coverage do máy ghi | `SUP-001` xét token suppression; không nói rằng toàn bộ lint đã sạch. |
| Native | Tool identity, target, config, môi trường, parser | Run có exit gốc, coverage và diagnostic chuẩn hóa | Ruff/Pyright/Clippy. Tool trả `0` không chứng minh đủ target. |
| Heuristic | Dấu hiệu trích được và giới hạn quan sát | Gợi ý có căn cứ, thường không chặn | Một abstraction chỉ có một consumer quan sát được; chưa chứng minh là thừa. |
| Semantic | Câu hỏi kỹ thuật, phạm vi và consumer | Nhận xét hoặc disposition bên ngoài nếu đã giao review | `TST-003`: assertion có bắt đúng hành vi không? Count có thể là contract retry. |
| Procedural skill | Trigger nghiệp vụ và bước làm phù hợp | Hướng dẫn lựa chọn/thứ tự, không tự có verdict | Khi sửa public API, tìm consumer trước khi thay signature và kiểm tương thích. |
| Protocol | Artifact, ref, người nhận, thời điểm và quyết định cần đưa ra | Máy kiểm shape, nguồn, digest; consumer quyết định nội dung | Receipt và reviewer disposition không thay thế nhau. |

`DEP-006`, `TST-003` ở đây minh họa hướng dẫn lịch sử. [Quyết định 86](../research/86-cli-connector-skills-decision.md) đã đưa các file phẳng đó ra khỏi payload mặc định. V2 muốn hỗ trợ activation theo ngữ cảnh phải quản trị phiên bản và nguồn nội dung thực, không giả định file đó vẫn được cài sẵn. Hướng dẫn gọi CLI, kiến thức kỹ thuật và quy trình phối hợp CAS là ba loại nội dung khác nhau.

### 3.1. Hợp đồng tác giả cần khai báo

| Nhóm | Câu hỏi phải trả lời |
|---|---|
| Identity và ownership | ID ổn định, namespace, phiên bản, người chịu trách nhiệm, lifecycle, record được thay thế? |
| Trigger | Event nào có thể làm unit liên quan? Điều kiện nào chỉ là tín hiệu, điều kiện nào là bằng chứng? |
| Applicability | Include/exclude, loại artifact, trạng thái trước/sau, graph và thông tin bắt buộc. Nếu đầu vào rỗng hoặc không biết thì sao? |
| Context | Dữ kiện tối thiểu, provenance, mức nhạy cảm, giới hạn chiều dài, cách tra cứu chi tiết? |
| Execution | Predicate, tool adapter hoặc consumer nào, phạm vi thực thi, quyền, chi phí, deadline, điều kiện reuse? |
| Feedback | Điều quan sát, vị trí, mức chắc chắn, cách sửa/đặt câu hỏi, ai nhận, trường hợp không nhắc lại? |
| Enforcement | Có required không, biên nào, bằng chứng cần gì, ai có quyền disposition và thời hạn ngoại lệ? |
| Verification | Red, green gần red, không áp dụng, thiếu dữ liệu, bypass và sai attribution được phát hiện thế nào? |

Ví dụ **bản phác metadata v2**, tách phần Markdown để tác giả viết như hướng dẫn kỹ thuật. Đây không phải TOML hợp lệ cho loader record v1; khi triển khai cần schema và kiểm tương thích riêng.

```toml
id = "TST-003"
version = 2
kind = "semantic"
owner = "testing"

[trigger]
events = ["FilesChanged", "TaskCompleted"]
files = ["tests/**/*.py"]

[execution]
strategy = "agent_review"
consumer = "author"
cost = "low"

[feedback]
severity = "advisory"
content = "TST-003.md"
```

Nội dung ngắn mẫu: *“Test ở vị trí đã chỉ ra ràng buộc số lần gọi. Đây có phải giới hạn retry theo contract không? Nếu không, điều gì người dùng thực sự quan sát được khi token hết hạn?”* Phần mở rộng có ví dụ positive/negative, cách kiểm tra contract và ngoại lệ hợp lệ. `cost = low` ở đây mô tả việc chọn và cung cấp guidance, không cấp quyền spawn model hoặc đảm bảo chi phí review thấp.

Một bước match đường dẫn chỉ chọn unit ứng viên. Không đưa ra thông báo “test dùng call count” chỉ vì đường dẫn là `tests/`. Cần detector thực sự quan sát assertion. Nếu không có detector, chỉ đưa hướng dẫn trung tính vào lúc review test hoặc để tra cứu khi cần.

### 3.2. Từ một nhu cầu tới rule loại nào?

Giả sử yêu cầu “không che lỗi lint để qua gate”. Một phần quan sát được là comment suppression diện rộng trên dòng mới. Tạo predicate nội bộ với red là `# noqa`, green gần đó là suppression có mã cụ thể hợp lệ cho lỗi đang có, cộng ca chuỗi văn bản chứa `# noqa` chứ không phải comment. Đường native kiểm tra unused import và stale suppression là lượt bằng chứng khác. Một trường hợp nên được đặc cách có lý do lại thuộc quyết định của consumer, không gán cho parser.

Ngược lại, “không overengineer” không có predicate chỉ dựa trên số lớp. Trích tín hiệu `BaseRepository` mới có ít consumer trong graph biết được, kèm giới hạn graph; hỏi tác giả có contract nào đang thật sự cần nó. Nếu có consumer ngoài repo, một adapter bắt buộc hoặc lý do triển khai độc lập, đó có thể là thiết kế hợp lệ. Không tối ưu bằng cách bắt developer xóa abstraction để tắt một warning.

## 4. Quản trị catalog, lock, plugin và ngoại lệ

**Kế thừa đúng sự thật v1.** `catalog init` có thể vendor tập con và ghi `aw-swe.lock` khi không xung đột, không tự commit và không mang theo mọi fixture replay. `doctor` kiểm lock và replay; `doctor --coverage` xét trục được khai báo trên cặp cụ thể. Có record không đồng nghĩa predicate đã chạy. Khi có lock ở base, không quay về `tools/ruff.lock` nếu lock hỏng; nếu không có lock mới dùng đường legacy tương ứng. Yêu cầu Ruff trong nguồn hiện hành là mức tối thiểu, nhưng cache cần phiên bản thực chạy. Xem [guide](../guide.md) và [lock reference](../../skills/aw-swe-schema/references/aw-swe-lock.md).

**Đường phát hành knowledge.** Từ incident xác định claim hẹp, chủ sở hữu và consumer. Viết fixture hợp lệ gần giống vi phạm, ca thiếu tool/input, ca lách và ca scope rỗng; chạy replay cùng binding sẽ dùng thật. Đưa vào shadow để đo chặn nhầm và giá trị. Chỉ nâng thành hard gate khi có mệnh đề cưỡng chế được, bằng chứng bao phủ, quyết định owner và cách rollback. Khi thay semantics hoặc thay trigger ảnh hưởng coverage, thay phiên bản và vô hiệu hóa reuse liên quan. Khi bỏ, khai quan hệ thay thế, chuyển consumer, ngừng tạo evidence mới trước khi gỡ đường đọc cũ theo lịch tương thích.

**Plugin.** `plugin test` kiểm contract tác giả, không phải sandbox. Chỉ plugin được tin cậy từ nguồn có thẩm quyền mới được nạp. Tên rule có namespace, contract phải mô tả cách tính tập offered/expected, có kiểm toàn cây không và khi nào tập rỗng cho phép bỏ spawn. Không dùng timeout làm ranh giới bảo mật. Một plugin trả kết quả cho một phần target không thể hoàn thành phần còn lại bằng cách trả `exit 0`.

**Ngoại lệ.** Trong v1, `doctor` có thể xác minh dữ liệu grant và ref; `grant-data-valid` không chấp nhận ngoại lệ và `check` không đọc grants để tự bỏ finding. Nếu v2 hỗ trợ tiêu thụ disposition, cần nguồn phê duyệt độc lập, đúng rule/target, lý do, hạn, phiên bản và auditing. Giữ cả finding gốc lẫn quyết định xử lý. Hết hạn, sai target, đổi phạm vi hoặc thiếu approval không cho reuse một lần miễn cũ. Không coi mute trên UI là waiver.

## 5. Chẩn đoán thay vì buộc user giải mã exit 2

| Tình huống | Phân loại đích | Phản hồi và chủ thể sửa |
|---|---|---|
| Docs-only, không có target Python theo hợp đồng file-local | `not_applicable` cho riêng chân Python | Nêu lý do nếu user hỏi, tiếp tục xét rule tài liệu/đường dẫn/protected khác. Không đổi exit của lệnh plain v1 đã chạy. |
| Chưa cấu hình capability tùy chọn | `not_configured` | Hiển thị cách bật ở trang trạng thái, không chặn việc không phụ thuộc nó. |
| Thiếu binding bắt buộc ở B | `not_configured` với nghĩa vụ chưa thỏa | Nêu record, nguồn, biên bị ảnh hưởng. Maintainer sửa adoption trên base được duyệt, không mượn record từ H. |
| Ruff không có hoặc thấp hơn mức yêu cầu | `unavailable` với lý do cụ thể | Nêu expected/observed, môi trường; probe lại khi thay đổi. Giữ finding pin nếu đã đo mismatch. |
| Adapter chưa hỗ trợ layout | `unsupported` | Chỉ rõ tập target thiếu và giới hạn adapter. Không ngầm thu nhỏ tập yêu cầu. |
| Nội dung hoặc tool đổi sau lần đo | `stale` | Planner xét lại; không đẩy lỗi kỹ thuật cho user nếu đo lại được. |
| Cấu hình đã khai sai schema, tool lỗi hay output không hợp lệ | `error` với stage và mã nguyên nhân | Chỉ rõ lỗi đọc, lỗi thực thi hay lỗi parse; chỉ đưa remediation phù hợp. |
| Predicate đo đầy đủ | `passed` hoặc `failed` | Giữ kết luận, severity và coverage; advisory không tự trở thành hard blocker. |

Để kết luận tại biên, ngoài trạng thái còn cần `required`, hạn, thẩm quyền và độ phủ. Giữ ngữ nghĩa lane `check`: còn thiếu phép đo bắt buộc đến hạn ⇒ `incomplete`/`2`; đã đo đủ và có blocker ⇒ `blocked`/`1`; đủ và không blocker ⇒ `pass`/`0`. Lỗi sử dụng CLI có thể không có report; adapter phải phân biệt với kết quả nghiệp vụ. Không trộn quy tắc này vào `audit`, quy trình review hay mọi thông báo local. [Hợp đồng kỹ thuật](11-technical-contracts.md) giải thích chi tiết hơn.

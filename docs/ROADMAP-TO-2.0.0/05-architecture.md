# 05 — Kiến trúc hệ thống

[Chỉ mục](README.md) · [Phạm vi](04-scope.md) · [Knowledge và policy](06-knowledge-and-policy.md)

## 1. Luận điểm thiết kế

Một lõi Rust dùng chung nhận **yêu cầu quyết định trên một thay đổi**. Adapter cung cấp bối cảnh theo khả năng của từng môi trường; lõi không đoán đặc quyền từ tên runtime. Cùng một engine có thể phục vụ extension OMP giữa hai lượt sửa và CI chạy một lần trong môi trường sạch. Điểm khác biệt nằm ở snapshot, thẩm quyền, chính sách, biên cần kết luận và bằng chứng sẵn có, không phải hai implementation của rule.

```mermaid
flowchart TB
    subgraph Sources[Điểm tích hợp]
      O[OMP extension]
      G[Git hook]
      C[CI hoặc CLI]
    end
    subgraph Core[Lõi quyết định Rust]
      I[Chuẩn hóa yêu cầu]
      X[Đối chiếu snapshot và phạm vi]
      D[Chọn nghĩa vụ theo policy]
      P[Lập kế hoạch thực thi]
      V[Đánh giá bằng chứng tại biên]
      F[Định tuyến báo cáo]
    end
    subgraph Inputs[Đầu vào có nguồn]
      K[Knowledge và policy được chọn]
      S[Graph và bằng chứng đã lưu]
    end
    subgraph Consumers[Bên thực hiện hoặc nhận kết quả]
      T[Verifier và native tools]
      R[Runtime hoặc reviewer]
      U[UI và hệ thống CI]
    end
    O --> I
    G --> I
    C --> I
    I --> X
    X --> D
    K --> D
    D --> P
    S --> P
    P -->|Kế hoạch đo| T
    T -->|Kết quả có phạm vi| V
    P -->|Reuse hoặc khoảng trống| V
    P -->|Hướng dẫn hoặc yêu cầu review| R
    V --> F
    F --> U
    classDef engine fill:#e5effa,stroke:#345375
    classDef data fill:#e5f1e8,stroke:#456b51
    class I,X,D,P,V,F engine
    class K,S data
```

Sơ đồ mô tả một lần ra quyết định. Kết quả được lưu theo phạm vi và nguồn cho lần kế tiếp. Khi reviewer trả lời, đó là bản ghi bên ngoài được tiếp nhận và đối chiếu ở một yêu cầu mới, không có mũi tên tắt từ “đã gửi câu hỏi” sang PASS. Cấu trúc chạy cụ thể xem [planner](07-planner-and-execution.md) và [giao thức](11-technical-contracts.md).

## 2. Sáu trách nhiệm không được trộn lẫn

### 2.1. Integration: chuyển tín hiệu, không phán xét

Extension OMP hiểu `ctx.agent`, vòng đời session, UI và khả năng đưa message vào context. Git hook hiểu repository và commit vừa tạo. CI biết đầu vào do môi trường tin cậy cung cấp. Mỗi adapter ánh xạ tín hiệu sang kiểu chung; không tự phân giải rule hay viết câu lệnh shell từ hướng dẫn trong diff. Adapter có thể gộp tín hiệu file liên tiếp; không được nuốt yêu cầu kiểm chứng bắt buộc.

Một sự kiện `FilesChanged` chỉ nói “phạm vi có thể đã thay đổi”. Đường dẫn từ tool là gợi ý để thu hẹp quan sát. Tại biên cần quyết định, engine tính lại thực tế từ nguồn được chỉ định để bao phủ thay đổi ngoài tool, rename, delete, tracked/untracked và thay đổi ref giữa chừng.

### 2.2. Context: sự thật về phiên bản được xét

Tách ba lớp định danh: **repository/worktree**, **work/attempt** và **snapshot/view**. Trong một checkout, worker A có thể sửa service còn B sửa test. Git chỉ cho thấy tổng thay đổi; mapping assignment do caller cung cấp mới giúp biết ai phụ trách đường dẫn nào. Không đủ thông tin để phân tách thì có thể xác minh cây chung với nhãn chung, không cấp evidence riêng cho A.

Context lấy facts rẻ trước: đường dẫn, loại thay đổi, root package, policy và toolchain inputs. Graph sâu chỉ dựng khi một nghĩa vụ thực sự cần. Mỗi graph có phạm vi và bằng chứng về độ đầy đủ; thiếu parser cho module động làm phạm vi có thể rộng hơn, không làm tập phụ thuộc tự động rỗng.

### 2.3. Knowledge và policy: điều gì có ý nghĩa ở đây?

Registry tra các unit theo sự kiện, ngôn ngữ, loại thay đổi và consumer. Policy xác định nguồn nào được áp dụng, nghĩa vụ nào đến hạn ở đâu, điều kiện ngoại lệ và loại evidence được chấp nhận. Phần hướng dẫn cho agent không cùng thẩm quyền với executable hoặc binding ở trusted base. Thông tin phát hiện từ candidate chỉ mô tả thay đổi hay đề xuất cấu hình, không tự cho phép chạy script.

Đầu ra phải phân biệt **có khả năng áp dụng**, **đã chứng minh không áp dụng**, **áp dụng nhưng chưa đến hạn**, **cần chứng minh ngay** và **chưa đủ thông tin để phân loại**. Làm phẳng thành `enabled: bool` sẽ tái tạo vấn đề exit 2 ở tầng khác.

### 2.4. Decision và planner: cần làm gì, thực hiện thế nào?

Decision xác định nghĩa vụ độc lập với tài nguyên. Planner xếp công việc theo hạn, mức ảnh hưởng, phạm vi, bằng chứng đã có và chi phí. Không dùng tốc độ máy để quyết định miễn một gate. Planner có thể ghép hai native run giống hệt, dùng lại một phép đo, hoàn thành từng phần, lên lịch kiểm sau hoặc yêu cầu giải thích. Mỗi hành động phải có lý do kiểm tra lại được.

Giới hạn **tổ chức công việc** trong Rust chỉ gồm đồ thị phụ thuộc giữa các phép đo, timeout, cancellation và chia sẻ kết quả trong một yêu cầu hoặc giữa client có cùng quyền. Rust không chọn agent, điều phối sprint, tăng số vòng review hay commit. Phần đó thuộc CAS/caller và runtime, theo ranh giới [85](../research/85-agent-workflow-decision.md) và [86](../research/86-cli-connector-skills-decision.md).

### 2.5. Execution và evidence: phép đo thực sự đã nói gì?

- **Internal:** predicate Rust đọc artifact ổn định. Ghi mệnh đề, target thực đo, lỗi trích xuất và finding.
- **External:** adapter kiểm tra tool, phiên bản, cấu hình, argv, môi trường và cách diễn giải exit. Native lint khác gate project chạy mã từ candidate. Chỉ khởi chạy ở môi trường đủ quyền và đủ cô lập.
- **Delegated:** chuyển guidance hoặc yêu cầu review cho đúng consumer. Đây là đường giao tiếp, không phải bằng chứng máy đã đo. Việc nhận feedback, phản hồi và disposition phải có trạng thái riêng.

Evidence store không quyết định sự tương đương một mình. Nó trả ứng viên bằng chứng; hợp đồng verifier cùng policy quyết định có được dùng. Mọi kết quả phải được đối chiếu lần cuối với snapshot và assignment hiện hành trước khi công bố. [Chương 08](08-state-and-evidence.md) mô tả cách xử lý khi nguồn thay đổi giữa lúc đo.

### 2.6. Feedback và reporting: cùng sự thật, nhiều cách tiêu thụ

Report chuẩn giữ input đã giải quyết, nghĩa vụ, run, coverage, lý do không đo, finding và evidence refs. Renderer của CLI, UI OMP và CI lấy thông tin từ đó. Feedback engine chọn delta hữu ích cho người nhận, không thay đổi report để rút gọn. Cùng một incident có thể chỉ là một dòng ở thanh trạng thái, một câu hỏi ngắn cho reviewer và một report đầy đủ cho CI.

## 3. Tổ chức codebase đích

Workspace gốc được khai báo ở [Cargo.toml](../../Cargo.toml). Bảng dưới mô tả **hướng tiến hóa**, không nói mọi crate đã có hành vi đích. Các tên mới là ranh giới trách nhiệm; chỉ tách package vật lý khi có ích cho dependency và test isolation.

| Thành phần | Trách nhiệm đích | Không được phụ thuộc trực tiếp vào |
|---|---|---|
| `swe-model` | Kiểu dữ liệu định danh, snapshot, predicate, action, coverage, finding, outcome | OMP, SQLite, subprocess |
| `swe-context` | Đọc và so sánh view, changed set, nhận diện root, facts và nguồn trích xuất graph | Lựa chọn reviewer, UI |
| `swe-registry` | Đọc record, kiểm tra vòng đời, index knowledge, liên kết với verifier | Session cụ thể, checkout dùng làm nguồn quyền ngầm |
| `swe-policy` | Phân giải nguồn cấu hình, scope, binding, exception và nghĩa vụ tại biên | Cache hit và trạng thái hiển thị |
| `swe-check` | Predicate nội bộ và logic miền hiện có | Phân phối integration, routing role |
| `swe-adapter` | Probe, chạy và parse native tool có giới hạn | Prompt và quyền duyệt |
| `swe-verifier` | Contract phép đo, expected/actual coverage, tương đương và giới hạn dùng lại | Chính sách hiển thị của từng client |
| `swe-decision` · mới | Từ facts + policy ra tập nghĩa vụ, trigger, consumer, lý do | IO ngầm hoặc LLM |
| `swe-planner` · mới | Từ nghĩa vụ + khả năng runner + evidence ra các action và quan hệ phụ thuộc | Gọi trực tiếp OMP hay tự cấp quyền |
| `swe-state` · mới | Index bằng chứng có thể tái tạo, lease, freshness, recovery, retention | Thẩm quyền review, tự sửa policy |
| `swe-feedback` · mới | Fingerprint finding, delta, khử trùng, phân phối theo đối tượng và mức nhạy cảm | Thay đổi verdict gốc |
| `swe-app` | Nối các port, kiểm soát vòng đời request, hủy và đối chiếu kết quả | Chứa một bản sao predicate của từng tool |
| `swe-report` | Report có phiên bản, biểu diễn text/JSON, tham chiếu bằng chứng | Chọn bộ gate bắt buộc |
| `swe-cli` | Frontend thủ công, headless, command compatibility và điểm vào cho adapter | Trở thành nơi duy nhất chứa logic lựa chọn kiểm tra |
| `xtask` | Fixture, replay, release evidence, kiểm tra schema và tài liệu đóng gói | Là dependency runtime của repo downstream |

Ngoài Cargo workspace, đích tổ chức có `integrations/omp/`, `integrations/git/`, `integrations/github-actions/` cho adapter; `knowledge/rules/`, `knowledge/skills/`, `knowledge/profiles/` là cách nhóm logic dự kiến; `plugins/` cho ví dụ và hợp đồng mở rộng. Không chuyển ngay `rules/` hoặc `skills/` đang được lock và phân phối. Mọi đổi layout phải có adapter đọc/migration có thời hạn, kiểm digest, cập nhật tác giả và cutover một nguồn chuẩn theo [chương 13](13-migration-and-release.md).

## 4. Vòng đời tiến trình và trạng thái

**Mặc định đề xuất:** extension TypeScript sống theo session; Rust chạy theo yêu cầu đã gom, có thể giữ một tiến trình con trong phạm vi session nếu phép đo cho thấy đáng giá. CLI và CI dùng được từ trạng thái lạnh. Không có service toàn máy cần được user săn tìm, nâng cấp hay kill mới làm việc được.

| Phương án | Khi có ích | Điều phải chứng minh trước khi chọn |
|---|---|---|
| Gọi binary theo batch | Ít request, dễ cô lập, dễ thay phiên bản | Startup + đọc index không lấn ngân sách; không spawn theo mỗi tool. |
| Tiến trình con theo session | Cần graph và parser ấm, nhiều lần hỏi sát nhau | Handshake version, giới hạn bộ nhớ, tắt cùng host, phục hồi khi child chết, không lẫn repo. |
| Daemon local nhiều client | Có chi phí dựng lại lớn giữa nhiều session/IDE mà cache file không giải quyết được | Lợi ích thực đo, phân quyền IPC, ownership, nâng cấp, crash recovery, quan sát và gỡ sạch. |
| Dịch vụ từ xa | Chỉ phù hợp với nhu cầu tổ chức cụ thể | Cần quyết định dữ liệu, vận hành và trust riêng; không phải dependency của 2.0. |

Tín hiệu chi tiết ngắn hạn nằm trong bộ nhớ adapter. Trạng thái tái tạo được đề xuất lưu local bằng SQLite. Policy đã duyệt, receipt, review và bằng chứng phải lưu theo quy định dự án nằm ngoài cache. Một CI runner mới phải tính ra đúng yêu cầu khi khởi động từ trạng thái rỗng.

## 5. Đường lỗi và phương án suy giảm

| Sự cố | Hành vi phải giữ |
|---|---|
| Extension bị vô hiệu hoặc OMP không có hook tương ứng | Mất tiện ích tại thời điểm đó; đối chiếu Git/CI độc lập, công bố capability thiếu. Không bịa event. |
| Không liên hệ được engine | Hiện trạng thái mất kết nối, gom phần cần đối chiếu lại; không giữ màu xanh cũ cho tree mới. |
| State lỗi hoặc tranh chấp writer | Bỏ đường tối ưu bị ảnh hưởng, đo lại có giới hạn hoặc báo gap. Không ghi đè evidence bền vững. |
| Tool chậm, timeout hoặc đổi executable | Ghi run thất bại chính xác; giữ phần đo được; chỉ thử lại khi có lý do, giới hạn deadline và quyền. |
| Reviewer vắng hoặc bị thay | Request cũ không được sử dụng cho attempt mới; trả yêu cầu về workflow quản lý. |
| Candidate khác lúc nhận kết quả | Lưu lịch sử cho đúng input nếu an toàn, đánh dấu cũ với view hiện tại, lập kế hoạch cho delta mới. |
| Policy không đọc được ở trusted base | Không lấy policy từ head hoặc mặc định nhẹ hơn. Chỉ rõ nguồn hỏng, không báo complete. |

## 6. Bài thử kiến trúc trước khi nhận một thay đổi

Thêm một adapter IDE không phải sửa logic coverage. Thay cách lưu SQLite không phải thay rule. Bỏ OMP không làm CI mất khả năng chạy. Một verifier mới không cần quyền Git hay truy cập prompt để trả về target đã đo. Một rule mềm mới không được thay đổi exit của code gate chỉ bằng việc thêm Markdown. Nếu thay đổi phá một trong những tính chất này, kiểm tra lại ranh giới module trước khi mở rộng API.

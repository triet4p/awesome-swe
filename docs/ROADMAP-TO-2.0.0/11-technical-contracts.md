# 11 — Hợp đồng kỹ thuật giữa adapter, engine và consumer

[Chỉ mục](README.md) · [Kiến trúc](05-architecture.md) · [Đo lường](12-research-and-metrics.md)

Chương này mô tả **giao thức logic đề xuất**. JSON minh họa một lần trao đổi giữa extension và engine, không phải schema `check --json`, receipt hay plugin v1. Tên operation, trường và cách đóng gói cần version hóa, kiểm qua compatibility fixtures trước khi công bố SDK. Không đưa event mới vào parser CLI v1 bằng cách đổi nghĩa cờ hiện hữu.

## 1. Yêu cầu khi chạy theo batch hoặc phiên

Một adapter nên dùng được cùng hợp đồng với ba cách gọi: CLI một lần, subprocess xử lý batch hoặc child process sống theo session. Không cần mở cổng mạng. Phương án ban đầu là thông điệp JSON có biên rõ ràng qua stdin/stdout; phiên nhiều request dùng framing đã thỏa thuận, ví dụ một object mỗi dòng UTF-8 với newline trong string được escape. Diagnostic tách khỏi kênh dữ liệu. Phải giới hạn kích thước frame, số event, độ sâu, lượng output và thời gian chờ. Report dài lưu trong artifact được phép, không chuyển mọi byte qua prompt.

| Operation logic | Đầu vào tối thiểu | Kết quả cần có |
|---|---|---|
| `hello` | Dải version, capability và mode của client | Version chung, chức năng hỗ trợ, hạn mức, identity engine và knowledge pack. |
| `open_context` | Root đã được caller cho phép, worktree/view, nguồn policy, identity và quyền nếu có | Handle ngắn hạn, phạm vi thực, cảnh báo readiness, generation ban đầu. |
| `observe` | Batch event và sequence theo producer | Sự kiện nhận, trùng, bị bác, vùng cần reconcile; xác nhận nhận event không phải xác nhận code. |
| `plan` | Context, candidate hoặc yêu cầu chốt view, boundary và tiêu chí được giao | `plan_id`, phiên bản input, obligations, actions, lý do và khoảng trống. Không tự chạy executable chưa được cho phép. |
| `execute` | Tham chiếu plan hiện hành, runner đủ quyền, deadline và cancellation token | Run IDs, kết quả từng phần, coverage và trạng thái còn đợi. Kế hoạch cũ bị từ chối hoặc lập lại với input mới. |
| `assess` | Candidate, policy, nghĩa vụ đến hạn, report/receipt refs hợp lệ | Quyết định theo lane và boundary, findings/gaps và điều cần consumer xử lý. |
| `explain` | Decision, rule, finding hoặc run ref | Tại sao áp dụng, tại sao chạy hoặc dùng lại, căn cứ, giới hạn và đường sửa. |
| `cancel` / `close_context` | Identity của chủ thể và request/handle | Trả quyền chờ, đóng tài nguyên thuộc quyền, không giả định thao tác ngoài engine đã đảo ngược. |

Đây là các trách nhiệm, không bắt adapter trả chi phí tám lần khởi động. Một batch có thể thực hiện nhiều bước trong một process với correlation tường minh. CLI headless có thể thực hiện cả chu trình khi có đầy đủ đầu vào; ở OMP, nhiều event chỉ kết thúc ở `observe` và không gọi `execute`.

### Thỏa thuận capability

- Hai phía thống nhất version tương thích trước khi gửi request có side effect. Từ chối major không hiểu thay vì diễn giải thiếu trường bắt buộc. Với thay đổi bổ sung, chỉ bỏ qua dữ liệu được schema đánh dấu tùy chọn; unknown action hoặc required capability không được coi là thành công.
- Phân biệt capability runtime (`main_stop`, `agent_identity`, `ui`, `structured_tool_result`), năng lực engine (`snapshot_views`, `coverage`, `planning`) và quyền của phiên. Có tính năng không nghĩa là được phép sử dụng nó cho repo này.
- Xác thực gói và executable từ nguồn operator chọn. Handle là tham chiếu vào context đã mở, không phải nơi truyền quyền tùy ý. Repo đầu vào không được tự bật quyền chạy hoặc tự khai “trusted CI”.
- Ghi rõ mode bị suy giảm: còn CLI local, thiếu khả năng định tuyến subagent, hoặc thiếu đường gate. Lỗi tích hợp không biến thành finding về code. Nếu đó là phương tiện duy nhất để có bằng chứng bắt buộc, báo chưa đo đủ.

## 2. Envelope và identity

Ví dụ một batch đã gộp nhiều lần sửa, không chứa source hoặc transcript:

```json
{
  "protocol": "aw-swe-events/1",
  "operation": "observe",
  "request_id": "req-154",
  "context_ref": "ctx-auth-local",
  "producer": "omp-session-a",
  "events": [
    {
      "event_id": "edit-42",
      "sequence": 42,
      "kind": "FilesChanged",
      "generation": 17,
      "work_id": "auth-rotation",
      "attempt_id": "implementation-2",
      "actor_ref": "worker-a",
      "view": "worktree",
      "paths": ["auth/service.py", "auth/models.py"],
      "completeness": "hints_only"
    }
  ]
}
```

`producer` và `actor_ref` là handle của adapter trong kênh runtime. `work_id` và `attempt_id` đến từ binding được caller xác nhận nếu có. Không đưa handle runtime vào manifest/receipt portable. Nếu không có work assignment, bỏ cặp work/attempt và đánh giá theo context đã biết, không tự phát sinh scope được duyệt. Thời gian có thể dùng để đo độ trễ, không dùng để sắp thứ tự tuyệt đối giữa hai máy hay thay sequence.

| Dữ liệu | Bên tạo và điều kiện sử dụng |
|---|---|
| `request_id` | Client định danh một thao tác logic. Sau timeout dùng ID để hỏi trạng thái hoặc gửi lại cùng payload khi operation lặp an toàn. |
| `event_id` + `producer` | Nhận diện sự kiện trong luồng. Gửi trùng cùng nội dung chỉ áp dụng một lần; trùng ID khác nội dung là xung đột cần điều tra. |
| `generation` | Đánh dấu thay đổi quan sát cục bộ. Không thay digest; không dùng generation của worktree này so sánh với worktree khác. |
| `context_ref` | Bên nhận resolve trong phiên và quyền đã mở. Mất context hoặc đổi root cần mở lại. |
| `candidate_ref` | Trỏ tới snapshot bất biến có view, digest, nguồn, base/head nếu cần và phạm vi. Không phải chuỗi tự khai từ agent. |
| `policy_ref` | Phiên bản effective policy cùng nguồn được ủy quyền. Dùng ref sai cặp hoặc stale scope phải bị phát hiện trước khi ghi nhận đạt. |
| `evidence_ref` | Vị trí/định danh ổn định, digest, loại artifact, provenance và quyền đọc. Đường dẫn do message cung cấp không phải giấy phép mở file tùy ý. |

Event rename có path trước và sau; delete phải giữ identity phía base. Nếu danh sách bị cắt vì kích thước, `completeness` phải phản ánh điều đó. Không chuyển danh sách bị cắt thành tập đầy đủ rỗng. Mất sequence, mất producer sau restart hay phát hiện branch đổi ⇒ đối chiếu lại nguồn thực. Tại integration luôn đối chiếu bất kể có phát hiện mất event hay không.

## 3. Ví dụ kế hoạch và kết quả khác nhau thế nào?

Sau khi resolve generation 17 và snapshot tương ứng, một plan tại bàn giao có thể có dạng sau. Tên ID là ví dụ để nối các record trong cùng ca.

```json
{
  "plan_id": "auth-plan-17",
  "candidate_ref": "snapshot-auth-17",
  "policy_ref": "approved-policy-a",
  "boundary": "task_handoff",
  "actions": [
    {
      "obligation": "lint-service",
      "action": "reuse",
      "evidence_ref": "ruff-run-91",
      "reason": "same_verified_inputs_and_coverage"
    },
    {
      "obligation": "rotation-tests",
      "action": "run",
      "targets": ["tests/test_rotation.py"],
      "reason": "implementation_changed_after_test"
    },
    {
      "obligation": "client-contract",
      "action": "defer",
      "due": "integration",
      "reason": "requires_combined_candidate"
    },
    {
      "obligation": "concurrent-refresh-semantics",
      "action": "request_review",
      "consumer": "assigned_reviewer",
      "reason": "requires_product_contract"
    }
  ]
}
```

Một plan không phải kết quả. Engine phải đối chiếu lại input và quyền khi `execute`, khi nhận run và trước `assess`. Nếu worker thay `auth/models.py` lần nữa, không gắn report vừa tới cho snapshot 18. Chỉ xét phép đo con nào còn tương đương theo [quy tắc evidence](08-state-and-evidence.md).

Ví dụ **fragment kết quả** nếu test runner không thu thập được stage bắt buộc và một predicate khác đã xác định có vi phạm:

```json
{
  "candidate_ref": "snapshot-auth-17",
  "boundary": "task_handoff",
  "machine": {
    "verdict": "incomplete",
    "findings": [
      {"rule": "SUP-001", "severity": "error", "path": "auth/service.py", "line": 84}
    ],
    "gaps": [
      {
        "obligation": "rotation-tests",
        "state": "unavailable",
        "reason": "missing_runner",
        "requested": ["tests/test_rotation.py"],
        "targets": [],
        "owner": "environment"
      }
    ]
  },
  "review": {"state": "requested"},
  "checkpoint": {"state": "not_requested"}
}
```

Đây là phần hiển thị của assessment v2, không phải JSON đầu ra một lượt `aw-swe check` trên worktree. Report đầy đủ phải liên kết được finding `SUP-001` với run riêng đã đo predicate, không suy từ Ruff. Nếu stage thu thập thành công nhưng đếm được 0 test và contract đòi ít nhất một, đó có thể là **vi phạm đã đo được**, khác với không khởi động được collector.

## 4. Mô hình trạng thái của bốn lớp

| Lớp | Câu hỏi | Ví dụ trạng thái |
|---|---|---|
| Vận chuyển | Request có tới đúng nơi và được hiểu không? | accepted, duplicate, rejected, incompatible, disconnected |
| Công việc | Đang có ai chạy hoặc chờ gì? | planned, queued, running, joined, deferred, cancelled, finished |
| Mệnh đề | Đã quan sát được điều gì? | passed, failed, not_applicable, not_configured, unavailable, unsupported, stale, error |
| Quyết định | Các nghĩa vụ ở biên này đã đủ chưa, còn ai phải phán xét? | Machine pass/blocked/incomplete; review và checkpoint tách riêng |

Một action `join` có thể được `accepted` nhưng chưa có kết quả. Một run `finished` có thể `failed`, `unsupported` hoặc chỉ đo được một phần. Một `failed` advisory có thể cùng tồn tại với machine pass khi tất cả required đã hoàn tất và không còn blocker. `not_applicable` đòi chứng minh điều kiện âm; thiếu dữ kiện không phải bằng chứng âm.

### Quy tắc tổng hợp và tương thích CLI

1. Chốt danh sách nghĩa vụ áp dụng đến hạn từ policy, không lấy danh sách các run thực sự trả về làm mẫu số. Nếu chưa thể phân giải một phần bắt buộc, đưa vào gaps có nguyên nhân.
2. Mỗi nghĩa vụ cần bằng chứng bao phủ đủ input đã yêu cầu. Thiếu required, stale chưa đo lại, task bị hủy hoặc output không phân loại được thì quyết định tương ứng chưa đủ. Giữ mọi finding đã đo, kể cả khi verdict chung chưa đủ.
3. Với hợp đồng `check`, `2` incomplete ưu tiên hơn `1` blocked, sau đó mới `0` pass. Nếu không có nghĩa vụ ở một event quan sát thì trả trạng thái không cần hành động, không phát sinh “full check passed”. Không đổi semantics v1 của trường hợp plain check không có Python, invalid usage không có report hoặc các lane khác.
4. `doctor`, `audit`, `scope`, `receipt`, `plugin test`, `skills` và `catalog init` có quy tắc riêng. Giữ stdout/report gốc theo cơ chế an toàn và exit riêng; không tổng hợp bằng `max(exit)` xuyên lane. `audit` có metric `undefined` vẫn có thể hoàn tất việc báo cáo. Review `requested` không phải reviewer PASS; không dùng machine `0` làm checkpoint.

## 5. Feedback contract

Đối tượng truyền ra nên chứa mã rule hoặc mã vận hành, loại thông tin, severity, vị trí/đối tượng, điều quan sát được, giới hạn, hành động đề nghị, recipient, candidate, trạng thái thay đổi và refs thêm. Không gửi cả output của compiler nếu có thể chỉ ra một diagnostic hữu ích. Một finding có thể phục vụ nhiều consumer nhưng mỗi người chỉ nhận phần được phép.

**Fingerprint hiển thị** không phải khóa reuse. Gộp theo repo, loại vấn đề, rule, đơn vị/đoạn code và nguyên nhân ổn định. Khi chỉ đổi số dòng, cập nhật vị trí nếu có bằng chứng cùng vấn đề; nếu định danh không chắc, ưu tiên không giấu finding mới. Bản ghi delivery tách người nhận, attempt và trạng thái. Một warning cũ có thể cần nhắc lại khi tăng severity, mở rộng phạm vi hoặc trở thành blocker đến hạn.

| Chuyển trạng thái | Phản hồi |
|---|---|
| Mới phát hiện | Gửi ngắn cho người có thể hành động, giữ chi tiết ở report. |
| Còn tồn tại, chưa thay đổi | Cập nhật trạng thái, không lặp nội dung vào mọi prompt. |
| Stale vì input đổi | Không khẳng định đã sửa. Chờ đối chiếu đúng target. |
| Đo lại đủ và không còn vi phạm | Đánh dấu resolved trên candidate mới. Nếu chỉ mất coverage thì vẫn là gap. |
| Tái xuất hiện hoặc đến hạn bắt buộc | Mở lại incident với căn cứ mới, chuyển đúng owner. |
| Không có consumer hiện hành | Lưu report có thể xem lại; thông báo caller nếu yêu cầu review/decision không thể thực hiện. |

Adapter cần giới hạn lượng context cho một lượt: ưu tiên blocker đúng scope, gap cản biên tiếp theo, sau đó mới đến hint. Tóm tắt số mục chưa hiển thị và cung cấp đường xem đủ, không làm mất dữ liệu. Không đưa chuyển động của chính UI hoặc message synthetic quay lại như yêu cầu làm việc mới.

## 6. An toàn, retry và lỗi vận hành

- **Input không tin cậy:** tên file, comment, output tool, nội dung prompt, report do candidate ghi và hướng dẫn trong Markdown chưa duyệt đều là dữ liệu. Không nối chúng thành shell code, chỉ dẫn system, đường dẫn vượt root hay approval. Mẫu guidance từ nguồn tin cậy trích dẫn dữ liệu theo ranh giới rõ ràng.
- **Dữ liệu nhạy cảm:** chỉ whitelist các trường cần truyền. Che secret trước khi persist, gửi UI hoặc model. Không dump biến môi trường, raw credentials, full diff và transcript vào hàng đợi. Từ chối thông điệp quá lớn/cấu trúc không hợp lệ và trả mã lỗi không lộ nội dung.
- **Quyền:** context chỉ cho phép đọc nguồn, chạy verifier và ghi artifact đã cấp. Không cho adapter gửi một argv tùy ý tới engine như remote shell. `request_review` chỉ là đề nghị cho workflow; không spawn agent nếu chưa được giao quyền. Không suy quyền Git từ `execute`.
- **Timeout và retry:** mất ack không chứng minh chưa chạy. Truy vấn request ID, đối chiếu trạng thái hoặc reconcile trước khi phát lại. Thử lại có giới hạn khi có khả năng phục hồi. Không lặp khi thiếu pin/approval; không retry mù command có side effect. Một thao tác không thể xác định kết cục thì báo `unknown_execution_state` ở lớp vận chuyển và chưa đủ bằng chứng ở lớp quyết định.
- **Hủy và thay thế:** client có thể hủy quyền chờ của mình. Không đụng process quan sát thụ động. Không nhận response thuộc context đã đóng, permission bị thu hồi hoặc attempt bị thay như bằng chứng mới của người khác.
- **Debug:** dùng trace IDs, thời lượng từng stage, action reason, coverage và artifact refs đã lọc để tái hiện. Dòng “không có lỗi” chỉ hợp lệ trong phạm vi có chứng cứ; phân biệt “không có file áp dụng”, “chưa thực thi” và “đã kiểm đạt”.

## 7. Khi nào hợp đồng đủ ổn định để publish?

Cần schema có version, khai báo required/optional và unknown-field policy; cặp ví dụ hợp lệ/không hợp lệ; consumer cũ đọc được trường bổ sung an toàn; required action lạ bị từ chối; test trao đổi thật giữa TS và Rust; fixture sự kiện trùng, sai thứ tự, process chết sau ghi kết quả trước ack, Unicode/path Windows, thiếu quyền, stream bị ngắt và report bị cắt. Tái hiện cùng input phải cho cùng nguyên nhân quyết định, không đòi message id hay elapsed time giống hệt. Chi tiết kiểm chứng và cách chuyển phiên bản ở [chương 13](13-migration-and-release.md) và [chương 14](14-validation.md).

# 85 — Quyết định tích hợp workflow agent vào aw-swe (post-v1, accepted)

> **Superseded partially by [86](86-cli-connector-skills-decision.md):**
> ownership, entry point, and distribution of the workflow inside
> aw-swe no longer hold — the workflow pack and drawio plugin moved
> to CAS (PR triet4p/coding-agent-stacks#1, merged `dfe9d22`), and
> aw-swe's embedded payload is now the seven CLI connector skills.
> The receipt, exact-snapshot, and machine/reviewer/operator
> separation decisions below are kept. Body otherwise untouched.

```text
status: accepted (owner ruling)
consultation: CONS-OMP-FLOW-1
authority: workflow agent first-party sau R6; không thay đổi quyết định hay exit của v1
```

## Quyết định của owner

Chọn **option A, direction `full`**: kết hợp khả năng kiểm deterministic của aw-swe với tầng skill điều phối first-party trong repo, thêm evidence receipt native và giữ reference OMP riêng, mỏng. Skill chọn **khi nào** chạy từng phép kiểm/gate theo Light/Full và quyền đã cấp; aw-swe xác minh các predicate máy có thể quan sát, thay vì bắt người vận hành nhập và so lại dữ liệu trong prose. `full` là chọn đủ hướng tích hợp, **không** phải ép mọi task đi route Full. Owner không ấn định số skill: cấu trúc phải có một lối vào điều phối dễ hiểu, disclosure theo vai và không lặp ceremony. Caller vẫn có thể phân việc cho các capability do các nhà cung cấp khác nhau thực hiện để phân tán chi phí; quyết định không phụ thuộc một runtime.

## Ba lớp và ranh giới

| Lớp | Trách nhiệm |
|---|---|
| **Hợp đồng portable trong repo** | Scope, criteria, identity và quyền rõ ràng, vai trò độc lập, chọn route/gate, điều kiện chuyển giao/hoàn thành. Entry điều phối là lối bắt đầu mặc định; nếu tách hướng dẫn worker thì entry giao đúng phần theo vai, không tạo workflow thứ hai. |
| **aw-swe native** | Tái dùng scope/protected check và kiểm bundle; thêm capture/verify receipt định phiên bản để liên kết candidate, evidence, review và checkpoint. Đọc source/index/ref, không stage, commit hay đổi ref; không scheduler, DB hay agent runtime. |
| **Adapter runtime** | OMP là reference cho role/discovery, async dispatch, message/completion, ID và con trỏ runtime, watchdog khi cần; quyền thực thi/Git vẫn do caller/operator quản lý. Không nhân bản policy hay format evidence. |

Ranh giới này nối tiếp [R6.S3 §Ranh giới](../plan/R6.S3.md#ranh-giới-và-ngoài-scope) và [quy tắc chọn code/protocol/skill của v1](50-decisions.md#1-tiêu-chí-phân-loại--bản-chốt-thay-3-test-cũ): xác minh cái quan sát được bằng code, để disposition cho đúng consumer và dùng skill chọn nhánh/check, không tự tạo verdict.

## Giữ, cắt, gộp

| Quyết định | Hệ quả |
|---|---|
| **Giữ** phân vai và Light/Full theo rủi ro, giữ gate đã giao | Không cần dispatch mọi capability cho mọi task. Full giữ review độc lập và checkpoint riêng sau PASS; Light không phát sinh review/checkpoint mặc định. |
| **Giữ** exact-snapshot, tách reviewer và operator; **gộp** dữ liệu freeze/manifest và evidence lặp vào receipt | Machine verdict, reviewer disposition và operator checkpoint là ba kết quả khác nhau. Chỉ thay thao tác nhập lại, không bỏ kiểm hay quyền phê duyệt; Markdown chỉ là cách trình bày. |
| **Cắt khỏi portable core** timer cadence, heartbeat, lifecycle bookkeeping, advisor offer và yêu cầu worker–reviewer luôn cùng sống | Ưu tiên event hoàn thành/blocker; watchdog tùy runtime, review trên candidate bất biến. Runtime/flow hiện hành giữ các quy tắc đang áp dụng cho đến cutover được phép. |
| **Gộp** progress thành chuyển trạng thái có ý nghĩa; lưu handoff khi pause, thay người hoặc đổi ownership | Giữ identity, evidence delta, blocker và bước kế tiếp. Vòng review đếm assessment chứ không đếm message hoặc reset vì thay người; các giới hạn là policy caller, không phải logic platform trong receipt. |
| **Giữ bên ngoài** Git authority/commit budget, consent advisor, skill chuyên ngành và lifecycle | Không suy quyền từ routing, không fallback sang vai rộng quyền hơn. Không sao chép nguyên bộ home skill/role chỉ để dùng workflow. |

## Native đã có và phần thiếu

| Đã có | Cần bổ sung / không được suy diễn |
|---|---|
| `scope init/check` và approved scope ref; `check --protected-inputs` xác minh cặp commit B/H bằng trusted inputs ở B và toàn bộ cây H | Chưa freeze candidate dirty chưa commit; chưa thấy trực tiếp raw bytes so với staged blob hay liên kết approved scope với freeze và thời điểm review. Không ép worker Full commit để lấy H. |
| Machine report/exit status; cơ chế review cho protected changes | Không phải reviewer PASS của task. Receipt cần bind candidate digest, tập criterion/evidence và assessment, phát hiện stale/missing/mismatched; hash không chứng minh danh tính hay cấp quyền. |
| Protected check chạy trên commit đã có; quyền Git nằm ngoài host | Thiếu so pre-stage/index/post-commit, chain/tip/cumulative delta và preservation của staging ngoại phạm vi cho đúng snapshot đã review. Operator thực thi, aw-swe chỉ đối chiếu. |
| Local `skills install/status` và các nhóm `xtask release-check` | Last-install marker không chứng minh nguồn pack dự kiến hoặc role đã được nạp. So inventory/version/hash với nguồn canonical và kiểm discovery thật riêng; chạy nhóm fixture liên quan, không sửa aggregate R6. |

Giả thuyết khó nhất là receipt đủ để thay manifest khi candidate chưa commit. [D1](../../artifacts/sprint-R6.S3/checkpoints/D1.md#L10-L16) ghi normalization có thể làm đổi bytes khi staging. Điều kiện trước cutover: fixture Git nhỏ bắt được content drift, CRLF staging normalization, file mới, đổi ngoài scope, sửa sau review và stale snapshot, với đối chứng hợp lệ; sau đó chứng minh binding review/checkpoint và parity pilot. Nếu không đạt, giữ manifest, không coi protected B/H là freeze pre-commit.

## Chống lock-in và phân phối

- `work_id`/`attempt_id`, criteria, scope, authority, outcome và evidence refs portable. Runtime ID/URI và các lựa chọn nhà cung cấp, thực thi, concurrency, retry, timeout thuộc caller/runtime; không nhét chúng vào skill, receipt hoặc `.swe` policy. Không tính routing là quyền Git/advisor/push.
- **Repo → bundle → installation** một chiều. Workflow mới first-party; snapshot CAS `b353150759d3599f0fd15052870a4ac7e2a27881` có provenance độc lập. [Khai báo quyền của snapshot](../../plugins/coding-agent-stacks/skills-omp/README.md#L102-L112) và [role pack](../../plugins/coding-agent-stacks/roles/README.md#L27-L34) chỉ xác nhận pilot; không đóng gói payload upstream khác nếu chưa xác nhận quyền cụ thể. Move entry point trong home thật là một cutover riêng cần owner cho phép.

## Lựa chọn đã bác và lý do

- **Chỉ rút gọn flow OMP:** đổi ít hơn nhưng giữ lock-in vào runtime/home, dữ liệu freeze thủ công và khoảng trống binding.
- **Đưa scheduler/agent runtime vào aw-swe:** dồn quyền điều phối/Git sai lớp, tăng coupling, phạm vi và chi phí bảo trì; trái ranh giới R6.
- **Chọn ba lớp:** dùng native cho predicate có thể xác minh, giữ reviewer/operator độc lập và dùng skill/adapter để chọn, kết nối các gate mà không khóa nền tảng.

Triển khai và gate theo [R7.S1](../plan/R7.S1.md). Quyết định này không cấp quyền cài live, phân phối upstream hay thực thi Git.

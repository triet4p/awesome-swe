# 86 — Quyết định connector skills cho CLI và phân chia sở hữu với CAS (post-v1, accepted)

```text
status: accepted (owner ruling)
supersedes: một phần của 85 (sở hữu/entry/phân phối của workflow trong aw-swe)
transfer: CAS PR triet4p/coding-agent-stacks#1, merged tại dfe9d22
authority: aw-swe sở hữu CLI và cách gọi CLI; CAS sở hữu điều phối workflow và plugin drawio
```

## Quyết định

Tách hai lớp sở hữu rõ ràng. **aw-swe** sở hữu binary CLI và cách gọi
nó: bảy connector skills dạng folder (`aw-swe-cli` router cộng sáu
domain skills `aw-swe-check`, `aw-swe-scope`, `aw-swe-receipt`,
`aw-swe-catalog`, `aw-swe-plugin`, `aw-swe-skills-distribution`)
được nhúng trong binary và cài offline bằng một lệnh bare
`aw-swe skills install`. **CAS** (`triet4p/coding-agent-stacks`)
sở hữu điều phối workflow và plugin drawio: pack `agent-workflow`,
bản sao drawio/roles/skills-pilot đã chuyển qua PR
triet4p/coding-agent-stacks#1 (merge commit `dfe9d22`) và từ đó
được bảo trì ở CAS, không còn bản sao trong aw-swe.

Quyết định này **thay thế một phần** `85`: các phần về sở hữu,
entry point và phân phối của workflow trong aw-swe không còn hiệu
lực (xem ghi chú superseded ở đầu `85`). Phần còn lại của `85`
được giữ nguyên (mục dưới).

## Phân chia sở hữu

| Lớp | Sở hữu | Không sở hữu |
|---|---|---|
| **aw-swe (repo + binary)** | CLI lanes và exit codes; connector skills dạy cách gọi đúng lane; embed payload mặc định; `receipt`/`scope`/`check` native | Điều phối agent/workflow, vai trò runtime, plugin drawio; không tự cấp quyền Git |
| **CAS (coding-agent-stacks)** | Workflow orchestration skills, role packs, plugin drawio và gate riêng của CAS | Định nghĩa lane/exit của aw-swe; verdict máy của aw-swe không thay review của CAS hay của caller |
| **Caller/operator** | Chọn base/head, approved ref, context và disposition; thực thi Git/checkpoint | Không suy quyền Git từ routing hay từ việc đã cài skills |

Connector skills là guidance không ràng buộc (non-binding): chúng
dạy chọn lane, thứ tự bước và cách giữ bằng chứng, còn quyền uy về
cú pháp vẫn là `aw-swe --help` và `docs/cli.md`. Router `aw-swe-cli`
chỉ chọn lane khi lane chưa rõ; nó không phải bước bắt buộc và
không chứa recipes. Mỗi domain skill đứng một mình được khi đã cài
từ payload nhúng, không cần checkout.

## Phần của 85 được giữ

- **Receipt native, có phiên bản.** `receipt capture/verify` vẫn là
  carrier freeze/verify qua các phase candidate → review →
  pre-checkpoint → post-checkpoint.
- **Exact-snapshot.** Mọi phase bind vào cùng một candidate digest;
  snapshot đã freeze không được thay bằng bản mới hơn khi review
  hay checkpoint.
- **Tách bạch machine ≠ reviewer ≠ operator.** Machine verdict
  không tạo reviewer PASS; reviewer PASS không xóa machine
  blocker; operator checkpoint là kết quả riêng. Routing không cấp
  quyền Git, và receipt không manufactures records hay cấp quyền.
- **Đọc approved inputs tại ref đã duyệt.** Scope manifest/seam
  đọc tại approved OID, protected inputs đọc bindings/pins tại
  base B — candidate không tự nới gate của chính nó.

## Phần của 85 bị thay thế

- Workflow entry point và pack `plugins/agent-workflow/` chuyển
  hẳn sang CAS; aw-swe không còn chứa bản sao, không còn gate
  `workflow`/`workflow-bundle` trong xtask.
- Các pack thuộc `plugins/coding-agent-stacks/` (skills-omp, roles,
  skills-pilot, drawio) rời aw-swe sau transfer; ca drawio khỏi
  gate `plugin-v1` (plugin mẫu `plugins/acme-tools/` vẫn ở lại).
- Sáu file rule phẳng (`DEP-006`, `DEP-007`, `DOC-002`, `DOC-004`,
  `TST-003`, `TST-005`) và guide phẳng `aw-swe-cli.md` rời khỏi
  payload mặc định, thay bằng bảy folder skills ở trên. Home đã
  cài payload cũ không tự bị dọn: file legacy ngoài marker mới chỉ
  ngừng được status phán xét, muốn xóa phải xóa tay sau khi đối
  chiếu marker mới.

## Lựa chọn đã bác và lý do

- **Giữ workflow trong aw-swe như `85` gốc:** hai nơi cùng chứa
  entry workflow gây lệch bản và gate trùng; CAS đã có và giữ
  pack từ PR #1.
- **Một skill CLI khổng lồ thay bảy folder:** router + domain chia
  theo lane giữ mỗi skill ngắn, đúng trigger, và không bắt buộc
  bước nào khi lane đã rõ.
- **Sao bảng `--help` vào skills:** help và `docs/cli.md` là nguồn
  duy nhất của cú pháp; skills chỉ dạy chọn lane/thứ tự và biên
  hay nhầm lẫn (metrics không gate, plugin test không phải
  sandbox, install không viết roles/config).

Triển khai trong aw-swe theo [R7.S1](../plan/R7.S1.md) (ghi chú
trạng thái ở đầu file). Quyết định này không cấp quyền cài live,
push upstream hay thực thi Git.
